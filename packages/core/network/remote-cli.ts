/**
 * Hub-backed remote shell, command execution, file copy (`cp`/`scp`) and
 * incremental directory sync (`sync`/`rsync`) client.
 *
 * Talks to the hub using the desktop device token (`~/.codiby/hub-desktop.json`,
 * or `CODIBY_HUB_URL` + `CODIBY_HUB_TOKEN`), so it works across NATs/firewalls
 * with no `sshd` and no open ports on any host.
 */

import { randomUUID } from 'crypto';
import { chmodSync, existsSync, lstatSync, mkdirSync, mkdtempSync, renameSync, rmSync, unlinkSync, utimesSync } from 'fs';
import { homedir, tmpdir } from 'os';
import { basename, dirname, join, resolve } from 'path';
import { DirectConnection, type DirectSocket } from '../link/p2p-client';
import { buildManifest, expandPath, type ManifestEntry } from './remote-xfer';

export type RemoteTransport = 'p2p' | 'hub';

export interface HubAccess {
  hubUrl: string;
  token: string;
  deviceId?: string;
  publicKey?: string;
  privateKeyPem?: string;
}

export interface HubHostSummary {
  id: string;
  name: string;
  status: string;
  version?: string | null;
  publicKey?: string;
}

export function loadHubAccess(codibyDir = process.env.CODIBY_DIR || join(homedir(), '.codiby')): HubAccess {
  const envUrl = process.env.CODIBY_HUB_URL?.trim();
  const envToken = process.env.CODIBY_HUB_TOKEN?.trim();
  if (envUrl && envToken) {
    return { hubUrl: envUrl.replace(/\/+$/, ''), token: envToken };
  }
  const file = join(codibyDir, 'hub-desktop.json');
  if (!existsSync(file)) {
    throw new Error(`No hub credentials found at ${file}. Link this machine with \`codiby --setup\` or set CODIBY_HUB_URL and CODIBY_HUB_TOKEN.`);
  }
  const data = JSON.parse(require('fs').readFileSync(file, 'utf8')) as {
    hubUrl?: string;
    token?: string;
    deviceId?: string;
    publicKey?: string;
    privateKeyPem?: string;
  };
  if (!data.hubUrl || !data.token) {
    throw new Error(`Invalid hub credentials in ${file}`);
  }
  return {
    hubUrl: data.hubUrl.replace(/\/+$/, ''),
    token: data.token,
    ...(data.deviceId ? { deviceId: data.deviceId } : {}),
    ...(data.publicKey ? { publicKey: data.publicKey } : {}),
    ...(data.privateKeyPem ? { privateKeyPem: data.privateKeyPem } : {}),
  };
}

export async function listHubHosts(access: HubAccess): Promise<HubHostSummary[]> {
  const res = await fetch(`${access.hubUrl}/hosts`, {
    headers: { authorization: `Bearer ${access.token}` },
    signal: AbortSignal.timeout(15_000),
  });
  if (!res.ok) throw new Error(`Hub returned HTTP ${res.status} listing hosts`);
  const body = (await res.json()) as { hosts: HubHostSummary[] };
  return body.hosts ?? [];
}

/** Resolves a host by ID, exact name (case-insensitive), or unique name prefix. */
export async function resolveHost(access: HubAccess, query: string): Promise<HubHostSummary> {
  const hosts = await listHubHosts(access);
  const q = query.trim();
  const lower = q.toLowerCase();
  const exact = hosts.find((h) => h.id === q || h.name.toLowerCase() === lower);
  if (exact) return exact;
  const prefixed = hosts.filter((h) => h.name.toLowerCase().startsWith(lower));
  if (prefixed.length === 1) return prefixed[0]!;
  if (prefixed.length > 1) {
    throw new Error(`Ambiguous host "${query}". Matches: ${prefixed.map((h) => h.name).join(', ')}`);
  }
  const available = hosts.map((h) => `${h.name} (${h.status})`).join(', ') || 'none';
  throw new Error(`Host "${query}" not found on hub. Available: ${available}`);
}

export function wsBaseUrl(hubUrl: string): string {
  return hubUrl.replace(/^http(s?):\/\//i, 'ws$1://').replace(/\/+$/, '');
}

type CliSocket = WebSocket | DirectSocket;

async function fetchHostPublicKey(access: HubAccess, hostId: string): Promise<string | null> {
  try {
    const res = await fetch(`${access.hubUrl}/hosts/${encodeURIComponent(hostId)}`, {
      headers: { authorization: `Bearer ${access.token}` },
      signal: AbortSignal.timeout(5_000),
    });
    if (!res.ok) return null;
    const host = (await res.json()) as { publicKey?: string };
    return host.publicKey ?? null;
  } catch {
    return null;
  }
}

/**
 * Opens a remote channel (`/shell/ws` or `/xfer/ws`), attempting a direct P2P
 * WebRTC DataChannel first when desktop Ed25519 keys are available and falling
 * back transparently to the hub WebSocket proxy on any refusal or timeout.
 */
async function openCliSocket(
  access: HubAccess,
  hostId: string,
  hubPath: string,
  hostPath: string,
  queryParams: URLSearchParams,
  opts: { hostPublicKey?: string; preferP2P?: boolean; p2pTimeoutMs?: number } = {},
): Promise<{ ws: CliSocket; via: RemoteTransport; cleanup: () => void }> {
  if (opts.preferP2P !== false && process.env.CODIBY_P2P !== '0' && access.privateKeyPem) {
    const hostPublicKey = opts.hostPublicKey ?? (await fetchHostPublicKey(access, hostId));
    if (hostPublicKey) {
      const conn = new DirectConnection({
        hubUrl: access.hubUrl,
        token: access.token,
        hostId,
        hostPublicKey,
        privateKeyPem: access.privateKeyPem,
        connectTimeoutMs: opts.p2pTimeoutMs ?? 2_000,
        keepaliveMs: 0,
      });
      try {
        const channel = await conn.connect();
        const q = queryParams.toString();
        const ws = channel.openSocket(hostPath, q ? `?${q}` : '');
        return { ws, via: 'p2p', cleanup: () => conn.close() };
      } catch {
        conn.close();
      }
    }
  }
  const hubParams = new URLSearchParams(queryParams);
  hubParams.set('t', access.token);
  const url = `${wsBaseUrl(access.hubUrl)}/hosts/${encodeURIComponent(hostId)}${hubPath}?${hubParams}`;
  const ws = new WebSocket(url);
  ws.binaryType = 'arraybuffer';
  return { ws, via: 'hub', cleanup: () => {} };
}

// ---------------------------------------------------------------------------
// Endpoint parsing (`host:path` vs local path)
// ---------------------------------------------------------------------------

export type Endpoint =
  | { kind: 'local'; path: string }
  | { kind: 'remote'; host: string; path: string };

/**
 * Parses `scp`/`rsync`-style arguments: `<host>:<path>` is remote, anything
 * else (including Windows drive letters like `C:\foo` or absolute paths) is local.
 */
export function parseEndpoint(spec: string): Endpoint {
  const idx = spec.indexOf(':');
  // Single-letter prefix like `C:\...` or paths starting with `/`, `.`, `~` are local.
  if (idx <= 1 || spec.startsWith('/') || spec.startsWith('./') || spec.startsWith('../') || spec.startsWith('~')) {
    return { kind: 'local', path: spec };
  }
  const host = spec.slice(0, idx);
  if (host.includes('/') || host.includes('\\')) {
    return { kind: 'local', path: spec };
  }
  const path = spec.slice(idx + 1) || '~';
  return { kind: 'remote', host, path };
}

function joinRemotePath(dir: string, rel: string): string {
  const cleanDir = dir.replace(/\/+$/, '');
  const cleanRel = rel.replace(/^\/+/, '');
  if (!cleanDir) return `/${cleanRel}`;
  return `${cleanDir}/${cleanRel}`;
}

// ---------------------------------------------------------------------------
// Remote shell / exec
// ---------------------------------------------------------------------------

export interface ExecResult {
  exitCode: number;
  stdout: string;
  stderr: string;
  via?: RemoteTransport;
}

/** Runs a non-interactive command on `hostId` over P2P (with hub fallback) and returns its output + exit code. */
export async function runRemoteExec(
  access: HubAccess,
  hostId: string,
  cmd: string,
  opts: {
    cwd?: string;
    stdin?: Uint8Array | string | null;
    onStdout?: (chunk: Uint8Array) => void;
    onStderr?: (chunk: Uint8Array) => void;
    pipeStdin?: boolean;
    hostPublicKey?: string;
    preferP2P?: boolean;
  } = {},
): Promise<ExecResult> {
  const params = new URLSearchParams({ cmd });
  if (opts.cwd) params.set('cwd', opts.cwd);
  const { ws, via, cleanup } = await openCliSocket(access, hostId, '/shell', '/shell/ws', params, {
    hostPublicKey: opts.hostPublicKey,
    preferP2P: opts.preferP2P,
  });

  const outChunks: Uint8Array[] = [];
  const errChunks: Uint8Array[] = [];

  return await new Promise<ExecResult>((resolvePromise, reject) => {
    let settled = false;
    let exitCode = 0;

    const cleanupAll = () => {
      if (opts.pipeStdin) {
        process.stdin.off('data', onStdinData);
        process.stdin.off('end', onStdinEnd);
        process.off('SIGINT', onSigInt);
        process.stdin.pause();
      }
      try { ws.close(1000); } catch {}
      cleanup();
    };

    const finish = (code: number) => {
      if (settled) return;
      settled = true;
      cleanupAll();
      const dec = new TextDecoder();
      resolvePromise({
        exitCode: code,
        stdout: dec.decode(Buffer.concat(outChunks)),
        stderr: dec.decode(Buffer.concat(errChunks)),
        via,
      });
    };

    const fail = (err: Error) => {
      if (settled) return;
      settled = true;
      cleanupAll();
      reject(err);
    };

    const onStdinData = (chunk: Buffer) => {
      if (ws.readyState === 1) ws.send(new Uint8Array(chunk));
    };
    const onStdinEnd = () => {
      if (ws.readyState === 1) ws.send(JSON.stringify({ type: 'eof' }));
    };
    const onSigInt = () => {
      if (ws.readyState === 1) ws.send(JSON.stringify({ type: 'signal', signal: 'SIGINT' }));
    };

    const handleOpen = () => {
      if (opts.stdin != null) {
        const bytes = typeof opts.stdin === 'string' ? new TextEncoder().encode(opts.stdin) : opts.stdin;
        if (bytes.byteLength > 0) ws.send(bytes);
        ws.send(JSON.stringify({ type: 'eof' }));
      } else if (opts.pipeStdin) {
        process.on('SIGINT', onSigInt);
        if (process.stdin.isTTY) {
          ws.send(JSON.stringify({ type: 'eof' }));
        } else {
          process.stdin.on('data', onStdinData);
          process.stdin.on('end', onStdinEnd);
          process.stdin.resume();
        }
      } else {
        ws.send(JSON.stringify({ type: 'eof' }));
      }
    };

    ws.onmessage = (e: { data: unknown }) => {
      if (typeof e.data === 'string') {
        let msg: { type?: string; code?: number; error?: string };
        try { msg = JSON.parse(e.data); } catch { return; }
        if (msg.type === 'exit') {
          exitCode = typeof msg.code === 'number' ? msg.code : 0;
          finish(exitCode);
        } else if (msg.type === 'error') {
          fail(new Error(msg.error || 'Remote shell error'));
        }
        return;
      }
      const raw = e.data instanceof ArrayBuffer ? new Uint8Array(e.data) : new Uint8Array(e.data as Uint8Array);
      if (raw.byteLength < 2) return;
      const tag = raw[0];
      const payload = raw.subarray(1);
      if (tag === 1) {
        if (opts.onStdout) opts.onStdout(payload);
        else outChunks.push(new Uint8Array(payload));
      } else if (tag === 2) {
        if (opts.onStderr) opts.onStderr(payload);
        else errChunks.push(new Uint8Array(payload));
      }
    };

    ws.onerror = () => fail(new Error('WebSocket connection to remote shell failed'));
    ws.onclose = (ev: { code: number; reason: string }) => {
      if (!settled) {
        if (ev.code === 4403) fail(new Error(ev.reason || 'Host refused terminal access (check terminals permission)'));
        else if (ev.code === 4503) fail(new Error('Host is offline'));
        else finish(exitCode);
      }
    };
    if (ws.readyState === 1) handleOpen();
    else ws.onopen = handleOpen;
  });
}

/** Attaches the current terminal interactively (raw TTY + resize) to a remote PTY over P2P (with hub fallback). */
export async function runInteractiveShell(
  access: HubAccess,
  hostId: string,
  opts: { cwd?: string; cmd?: string; hostPublicKey?: string; preferP2P?: boolean } = {},
): Promise<number> {
  const cols = process.stdout.columns || 80;
  const rows = process.stdout.rows || 24;
  const params = new URLSearchParams({ cols: String(cols), rows: String(rows) });
  if (opts.cwd) params.set('cwd', opts.cwd);
  if (opts.cmd) {
    params.set('cmd', opts.cmd);
    params.set('tty', '1');
  }
  const { ws, cleanup } = await openCliSocket(access, hostId, '/shell', '/shell/ws', params, {
    hostPublicKey: opts.hostPublicKey,
    preferP2P: opts.preferP2P,
  });

  return await new Promise<number>((resolvePromise, reject) => {
    let settled = false;
    let exitCode = 0;
    const isTty = Boolean(process.stdin.isTTY);

    const onData = (chunk: Buffer) => {
      if (ws.readyState === 1) ws.send(new Uint8Array(chunk));
    };
    const onResize = () => {
      if (ws.readyState === 1) {
        ws.send(JSON.stringify({ type: 'resize', cols: process.stdout.columns || 80, rows: process.stdout.rows || 24 }));
      }
    };

    const cleanupAll = () => {
      process.stdin.off('data', onData);
      process.stdout.off('resize', onResize);
      if (isTty) {
        try { process.stdin.setRawMode(false); } catch {}
      }
      process.stdin.pause();
      try { ws.close(1000); } catch {}
      cleanup();
    };

    const done = (code: number) => {
      if (settled) return;
      settled = true;
      cleanupAll();
      resolvePromise(code);
    };

    const fail = (err: Error) => {
      if (settled) return;
      settled = true;
      cleanupAll();
      reject(err);
    };

    const handleOpen = () => {
      if (isTty) {
        try { process.stdin.setRawMode(true); } catch {}
      }
      process.stdin.resume();
      process.stdin.on('data', onData);
      process.stdout.on('resize', onResize);
    };

    ws.onmessage = (e: { data: unknown }) => {
      if (typeof e.data === 'string') {
        let msg: { type?: string; code?: number; error?: string };
        try { msg = JSON.parse(e.data); } catch { return; }
        if (msg.type === 'exit') {
          exitCode = typeof msg.code === 'number' ? msg.code : 0;
          done(exitCode);
        } else if (msg.type === 'error') {
          fail(new Error(msg.error || 'Remote shell error'));
        }
        return;
      }
      const bytes = e.data instanceof ArrayBuffer ? new Uint8Array(e.data) : new Uint8Array(e.data as Uint8Array);
      process.stdout.write(bytes);
    };

    ws.onerror = () => fail(new Error('WebSocket connection to remote shell failed'));
    ws.onclose = (ev: { code: number; reason: string }) => {
      if (!settled) {
        if (ev.code === 4403) fail(new Error(ev.reason || 'Host refused terminal access (check terminals permission)'));
        else if (ev.code === 4503) fail(new Error('Host is offline'));
        else done(exitCode);
      }
    };
    if (ws.readyState === 1) handleOpen();
    else ws.onopen = handleOpen;
  });
}

// ---------------------------------------------------------------------------
// File transfer & sync client (`/hosts/:id/xfer`)
// ---------------------------------------------------------------------------

export interface RemoteStat {
  exists: boolean;
  path: string;
  kind?: 'file' | 'dir' | 'other';
  size?: number;
  mtimeMs?: number;
  mode?: number;
}

export class XferClient {
  private ws: CliSocket;
  readonly via: RemoteTransport;
  private readonly cleanup: () => void;
  private textQueue: string[] = [];
  private textWaiters: ((raw: string) => void)[] = [];
  private binaryHandler: ((bytes: Uint8Array) => void) | null = null;
  private closedErr: Error | null = null;
  private failWaiters: ((err: Error) => void)[] = [];

  private constructor(ws: CliSocket, via: RemoteTransport, cleanup: () => void) {
    this.ws = ws;
    this.via = via;
    this.cleanup = cleanup;
    ws.onmessage = (e: { data: unknown }) => {
      if (typeof e.data === 'string') {
        const waiter = this.textWaiters.shift();
        if (waiter) {
          this.failWaiters.shift();
          waiter(e.data);
        } else {
          this.textQueue.push(e.data);
        }
        return;
      }
      const bytes = e.data instanceof ArrayBuffer ? new Uint8Array(e.data) : new Uint8Array(e.data as Uint8Array);
      this.binaryHandler?.(bytes);
    };
    ws.onclose = (ev: { code: number; reason: string }) => {
      const msg = ev.code === 4403
        ? (ev.reason || 'Host refused file transfer access')
        : ev.code === 4503
        ? 'Host is offline'
        : `File transfer connection closed (${ev.code})`;
      this.closedErr = new Error(msg);
      for (const reject of this.failWaiters.splice(0)) reject(this.closedErr);
      this.textWaiters.length = 0;
    };
  }

  static async connect(
    access: HubAccess,
    hostId: string,
    opts: { hostPublicKey?: string; preferP2P?: boolean } = {},
  ): Promise<XferClient> {
    const { ws, via, cleanup } = await openCliSocket(access, hostId, '/xfer', '/xfer/ws', new URLSearchParams(), opts);
    if (ws.readyState !== 1) {
      await new Promise<void>((res, rej) => {
        ws.onopen = () => res();
        ws.onerror = () => {
          cleanup();
          rej(new Error('Failed to connect to remote file transfer'));
        };
        ws.onclose = (ev: { code: number; reason: string }) => {
          cleanup();
          rej(new Error(ev.reason || `Transfer socket closed (${ev.code})`));
        };
      });
    }
    return new XferClient(ws, via, cleanup);
  }

  private nextJson<T = any>(): Promise<T> {
    if (this.textQueue.length > 0) return Promise.resolve(JSON.parse(this.textQueue.shift()!));
    if (this.closedErr) return Promise.reject(this.closedErr);
    return new Promise<T>((res, rej) => {
      this.textWaiters.push((raw) => res(JSON.parse(raw)));
      this.failWaiters.push(rej);
    });
  }

  private async rpc<T = any>(payload: object): Promise<T> {
    this.ws.send(JSON.stringify(payload));
    const ans = await this.nextJson<T & { ok?: boolean; error?: string }>();
    if (ans.ok === false) throw new Error(ans.error || 'Transfer operation failed');
    return ans;
  }

  async stat(path: string): Promise<RemoteStat> {
    return await this.rpc<RemoteStat>({ op: 'stat', path });
  }

  async manifest(path: string, excludes: string[] = [], hash = true): Promise<{ exists: boolean; root: string; entries: ManifestEntry[] }> {
    return await this.rpc({ op: 'manifest', path, excludes, hash });
  }

  async mkdir(path: string): Promise<void> {
    await this.rpc({ op: 'mkdir', path });
  }

  async delete(path: string): Promise<void> {
    await this.rpc({ op: 'delete', path });
  }

  async putFile(localPath: string, remotePath: string): Promise<number> {
    const st = lstatSync(localPath);
    await this.rpc({ op: 'put', path: remotePath, size: st.size, mtimeMs: st.mtimeMs, mode: st.mode & 0o777 });
    const CHUNK = 128 * 1024;
    const reader = Bun.file(localPath).stream().getReader();
    let total = 0;
    try {
      for (;;) {
        const { done, value } = await reader.read();
        if (done) break;
        if (!value || value.byteLength === 0) continue;
        for (let off = 0; off < value.byteLength; off += CHUNK) {
          const slice = new Uint8Array(value.subarray(off, Math.min(off + CHUNK, value.byteLength)));
          this.ws.send(slice);
          total += slice.byteLength;
        }
      }
    } finally {
      try { reader.releaseLock(); } catch {}
    }
    await this.rpc({ op: 'end' });
    return total;
  }

  async getFile(remotePath: string, localPath: string): Promise<number> {
    const dest = resolve(localPath);
    mkdirSync(dirname(dest), { recursive: true });
    const tmp = join(dirname(dest), `.codiby-tmp-${randomUUID()}`);
    const sink = Bun.file(tmp).writer({ highWaterMark: 256 * 1024 });
    let bytes = 0;
    this.binaryHandler = (chunk) => {
      sink.write(chunk);
      bytes += chunk.byteLength;
    };
    try {
      const meta = await this.rpc<{ size: number; mtimeMs?: number; mode?: number }>({ op: 'get', path: remotePath });
      const tail = await this.nextJson<{ op?: string; error?: string }>();
      if (tail.op === 'error') throw new Error(tail.error || 'Download failed');
      await sink.end();
      if (typeof meta.mode === 'number' && process.platform !== 'win32') {
        try { chmodSync(tmp, meta.mode & 0o777); } catch {}
      }
      if (typeof meta.mtimeMs === 'number' && Number.isFinite(meta.mtimeMs)) {
        const t = new Date(meta.mtimeMs);
        try { utimesSync(tmp, t, t); } catch {}
      }
      renameSync(tmp, dest);
      return bytes;
    } catch (err) {
      try { void sink.end(); } catch {}
      try { unlinkSync(tmp); } catch {}
      throw err;
    } finally {
      this.binaryHandler = null;
    }
  }

  close(): void {
    try { this.ws.close(1000); } catch {}
    this.cleanup();
  }
}

// ---------------------------------------------------------------------------
// `codiby cp` (scp equivalent)
// ---------------------------------------------------------------------------

export interface CopyStats {
  files: number;
  bytes: number;
  via?: RemoteTransport;
}

export async function remoteCopy(
  access: HubAccess,
  srcSpec: string,
  dstSpec: string,
  opts: { recursive?: boolean; preferP2P?: boolean; onFile?: (msg: string) => void } = {},
): Promise<CopyStats> {
  const src = parseEndpoint(srcSpec);
  const dst = parseEndpoint(dstSpec);
  if (src.kind === 'local' && dst.kind === 'local') {
    throw new Error('At least one side of `codiby cp` must be remote (<host>:<path>).');
  }

  // Host-to-host: stage locally in a temporary directory.
  if (src.kind === 'remote' && dst.kind === 'remote') {
    const stage = mkdtempSync(join(tmpdir(), 'codiby-cp-'));
    try {
      const pulled = await remoteCopy(access, srcSpec, stage, opts);
      const item = join(stage, basename(src.path.replace(/\/+$/, '')));
      await remoteCopy(access, existsSync(item) ? item : stage, dstSpec, opts);
      return pulled;
    } finally {
      rmSync(stage, { recursive: true, force: true });
    }
  }

  if (src.kind === 'local' && dst.kind === 'remote') {
    const host = await resolveHost(access, dst.host);
    const localSrc = expandPath(src.path, process.cwd());
    if (!existsSync(localSrc)) throw new Error(`Local path not found: ${localSrc}`);
    const st = lstatSync(localSrc);
    const xfer = await XferClient.connect(access, host.id, { hostPublicKey: host.publicKey, preferP2P: opts.preferP2P });
    try {
      const dstStat = await xfer.stat(dst.path);
      const intoDir = dst.path.endsWith('/') || (dstStat.exists && dstStat.kind === 'dir');
      const targetRoot = intoDir ? joinRemotePath(dstStat.path, basename(localSrc)) : dstStat.path;

      if (st.isFile()) {
        const bytes = await xfer.putFile(localSrc, targetRoot);
        opts.onFile?.(`${basename(localSrc)} -> ${host.name}:${targetRoot}`);
        return { files: 1, bytes, via: xfer.via };
      }
      if (st.isDirectory()) {
        if (!opts.recursive) throw new Error(`${src.path} is a directory (pass -r to copy recursively)`);
        const entries = buildManifest(localSrc, [], false);
        await xfer.mkdir(targetRoot);
        let files = 0;
        let bytes = 0;
        for (const entry of entries) {
          const remoteTarget = joinRemotePath(targetRoot, entry.rel);
          if (entry.kind === 'dir') {
            await xfer.mkdir(remoteTarget);
          } else {
            bytes += await xfer.putFile(join(localSrc, entry.rel), remoteTarget);
            files++;
            opts.onFile?.(`${entry.rel} -> ${host.name}:${remoteTarget}`);
          }
        }
        return { files, bytes, via: xfer.via };
      }
      throw new Error(`Unsupported source type: ${localSrc}`);
    } finally {
      xfer.close();
    }
  }

  // Remote -> Local
  const rSrc = src as { kind: 'remote'; host: string; path: string };
  const lDst = dst as { kind: 'local'; path: string };
  const host = await resolveHost(access, rSrc.host);
  const localDst = expandPath(lDst.path, process.cwd());
  const xfer = await XferClient.connect(access, host.id, { hostPublicKey: host.publicKey, preferP2P: opts.preferP2P });
  try {
    const srcStat = await xfer.stat(rSrc.path);
    if (!srcStat.exists) throw new Error(`Remote path not found: ${host.name}:${rSrc.path}`);
    const intoDir = lDst.path.endsWith('/') || (existsSync(localDst) && lstatSync(localDst).isDirectory());
    const targetRoot = intoDir ? join(localDst, basename(srcStat.path)) : localDst;

    if (srcStat.kind === 'file') {
      const bytes = await xfer.getFile(srcStat.path, targetRoot);
      opts.onFile?.(`${host.name}:${srcStat.path} -> ${targetRoot}`);
      return { files: 1, bytes, via: xfer.via };
    }
    if (srcStat.kind === 'dir') {
      if (!opts.recursive) throw new Error(`${rSrc.host}:${rSrc.path} is a directory (pass -r to copy recursively)`);
      const { entries } = await xfer.manifest(srcStat.path, [], false);
      mkdirSync(targetRoot, { recursive: true });
      let files = 0;
      let bytes = 0;
      for (const entry of entries) {
        const localTarget = join(targetRoot, entry.rel);
        if (entry.kind === 'dir') {
          mkdirSync(localTarget, { recursive: true });
        } else {
          bytes += await xfer.getFile(joinRemotePath(srcStat.path, entry.rel), localTarget);
          files++;
          opts.onFile?.(`${host.name}:${entry.rel} -> ${localTarget}`);
        }
      }
      return { files, bytes, via: xfer.via };
    }
    throw new Error(`Unsupported remote file type: ${host.name}:${srcStat.path}`);
  } finally {
    xfer.close();
  }
}

// ---------------------------------------------------------------------------
// `codiby sync` (rsync equivalent)
// ---------------------------------------------------------------------------

export interface SyncOptions {
  excludes?: string[];
  deleteExtra?: boolean;
  dryRun?: boolean;
  preferP2P?: boolean;
  onAction?: (op: '+' | '~' | '-', rel: string) => void;
}

export interface SyncStats {
  created: number;
  updated: number;
  deleted: number;
  unchanged: number;
  bytes: number;
  via?: RemoteTransport;
}

function diffManifests(src: ManifestEntry[], dst: ManifestEntry[]) {
  const srcByRel = new Map(src.map((e) => [e.rel, e]));
  const dstByRel = new Map(dst.map((e) => [e.rel, e]));

  const dirsToCreate: string[] = [];
  const filesToCopy: { entry: ManifestEntry; op: '+' | '~' }[] = [];
  let unchanged = 0;

  for (const entry of src) {
    const existing = dstByRel.get(entry.rel);
    if (entry.kind === 'dir') {
      if (!existing || existing.kind !== 'dir') dirsToCreate.push(entry.rel);
    } else {
      if (!existing || existing.kind !== 'file') {
        filesToCopy.push({ entry, op: '+' });
      } else if (existing.size !== entry.size || existing.sha256 !== entry.sha256) {
        filesToCopy.push({ entry, op: '~' });
      } else {
        unchanged++;
      }
    }
  }

  // Delete deepest entries first so files are removed before parent directories.
  const toDelete = dst
    .filter((e) => !srcByRel.has(e.rel))
    .sort((a, b) => b.rel.split('/').length - a.rel.split('/').length || b.rel.localeCompare(a.rel));

  return { dirsToCreate, filesToCopy, toDelete, unchanged };
}

export async function remoteSync(
  access: HubAccess,
  srcSpec: string,
  dstSpec: string,
  opts: SyncOptions = {},
): Promise<SyncStats> {
  const src = parseEndpoint(srcSpec);
  const dst = parseEndpoint(dstSpec);
  if (src.kind === dst.kind) {
    throw new Error('`codiby sync` requires one local path and one remote <host>:<path>.');
  }
  const excludes = opts.excludes ?? [];

  if (src.kind === 'local' && dst.kind === 'remote') {
    const host = await resolveHost(access, dst.host);
    const localRoot = expandPath(src.path, process.cwd());
    if (!existsSync(localRoot) || !lstatSync(localRoot).isDirectory()) {
      throw new Error(`Local source directory not found: ${localRoot}`);
    }
    const srcEntries = buildManifest(localRoot, excludes, true);
    const xfer = await XferClient.connect(access, host.id, { hostPublicKey: host.publicKey, preferP2P: opts.preferP2P });
    try {
      const dstManifest = await xfer.manifest(dst.path, excludes, true);
      const { dirsToCreate, filesToCopy, toDelete, unchanged } = diffManifests(srcEntries, dstManifest.entries);

      let created = 0;
      let updated = 0;
      let deleted = 0;
      let bytes = 0;

      if (!opts.dryRun) {
        await xfer.mkdir(dstManifest.root);
        for (const rel of dirsToCreate) await xfer.mkdir(joinRemotePath(dstManifest.root, rel));
      }
      for (const { entry, op } of filesToCopy) {
        opts.onAction?.(op, entry.rel);
        if (!opts.dryRun) {
          bytes += await xfer.putFile(join(localRoot, entry.rel), joinRemotePath(dstManifest.root, entry.rel));
        } else {
          bytes += entry.size;
        }
        if (op === '+') created++; else updated++;
      }
      if (opts.deleteExtra) {
        for (const extra of toDelete) {
          opts.onAction?.('-', extra.rel);
          if (!opts.dryRun) await xfer.delete(joinRemotePath(dstManifest.root, extra.rel));
          deleted++;
        }
      }
      return { created, updated, deleted, unchanged, bytes, via: xfer.via };
    } finally {
      xfer.close();
    }
  }

  // Remote -> Local
  const rSrc = src as { kind: 'remote'; host: string; path: string };
  const lDst = dst as { kind: 'local'; path: string };
  const host = await resolveHost(access, rSrc.host);
  const localRoot = expandPath(lDst.path, process.cwd());
  const xfer = await XferClient.connect(access, host.id, { hostPublicKey: host.publicKey, preferP2P: opts.preferP2P });
  try {
    const srcManifest = await xfer.manifest(rSrc.path, excludes, true);
    if (!srcManifest.exists) throw new Error(`Remote source directory not found: ${host.name}:${rSrc.path}`);
    const dstEntries = existsSync(localRoot) && lstatSync(localRoot).isDirectory()
      ? buildManifest(localRoot, excludes, true)
      : [];
    const { dirsToCreate, filesToCopy, toDelete, unchanged } = diffManifests(srcManifest.entries, dstEntries);

    let created = 0;
    let updated = 0;
    let deleted = 0;
    let bytes = 0;

    if (!opts.dryRun) {
      mkdirSync(localRoot, { recursive: true });
      for (const rel of dirsToCreate) mkdirSync(join(localRoot, rel), { recursive: true });
    }
    for (const { entry, op } of filesToCopy) {
      opts.onAction?.(op, entry.rel);
      if (!opts.dryRun) {
        bytes += await xfer.getFile(joinRemotePath(srcManifest.root, entry.rel), join(localRoot, entry.rel));
      } else {
        bytes += entry.size;
      }
      if (op === '+') created++; else updated++;
    }
    if (opts.deleteExtra) {
      for (const extra of toDelete) {
        opts.onAction?.('-', extra.rel);
        if (!opts.dryRun) rmSync(join(localRoot, extra.rel), { recursive: true, force: true });
        deleted++;
      }
    }
    return { created, updated, deleted, unchanged, bytes, via: xfer.via };
  } finally {
    xfer.close();
  }
}
