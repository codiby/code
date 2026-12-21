/**
 * Streaming file transfer and incremental sync over WebSocket (`/xfer/ws`,
 * proxied through the hub as `GET /hosts/:id/xfer`).
 *
 * Powers `codiby cp` (scp equivalent) and `codiby sync` (rsync equivalent)
 * across the hub without `sshd` and without hitting the 512 KB HTTP body cap:
 * files stream as binary WS frames paced by the link's `CreditSender`.
 *
 * Protocol (one request in flight at a time per socket):
 *   Text JSON -> `{ op: 'stat' | 'manifest' | 'get' | 'put' | 'mkdir' | 'delete' | 'end', ... }`
 *   Binary    -> raw file byte chunks during `get` (host -> client) or `put` (client -> host).
 */

import { randomUUID } from 'crypto';
import { chmodSync, existsSync, lstatSync, mkdirSync, readdirSync, readFileSync, renameSync, rmSync, unlinkSync, utimesSync } from 'fs';
import { homedir } from 'os';
import { dirname, join, resolve } from 'path';

export interface ManifestEntry {
  /** Forward-slash relative path from root. */
  rel: string;
  kind: 'file' | 'dir';
  size: number;
  mtimeMs: number;
  mode: number;
  sha256?: string;
}

/** Expands `~` and resolves relative paths against `base` (defaults to `homedir()`). */
export function expandPath(raw: string, base = homedir()): string {
  const trimmed = raw.trim();
  if (!trimmed || trimmed === '~') return homedir();
  if (trimmed.startsWith('~/') || trimmed.startsWith('~\\')) return resolve(homedir(), trimmed.slice(2));
  return resolve(base, trimmed);
}

/** Simple rsync-like exclude matcher: exact segment, glob `*`/`?`, or path pattern with `/`. */
export function matchExclude(rel: string, patterns: string[]): boolean {
  if (!patterns.length) return false;
  const norm = rel.replaceAll('\\', '/').replace(/^\/+|\/+$/g, '');
  const segments = norm.split('/');
  for (const raw of patterns) {
    const p = raw.replaceAll('\\', '/').replace(/^\/+|\/+$/g, '');
    if (!p) continue;
    const re = globToRegex(p);
    if (p.includes('/')) {
      if (re.test(norm)) return true;
    } else {
      if (segments.some((seg) => re.test(seg))) return true;
    }
  }
  return false;
}

function globToRegex(glob: string): RegExp {
  let out = '^';
  for (let i = 0; i < glob.length; i++) {
    const ch = glob[i]!;
    if (ch === '*' && glob[i + 1] === '*') {
      out += '.*';
      i++;
      if (glob[i + 1] === '/') i++;
    } else if (ch === '*') {
      out += '[^/]*';
    } else if (ch === '?') {
      out += '[^/]';
    } else if ('\\^$.|+()[]{}'.includes(ch)) {
      out += '\\' + ch;
    } else {
      out += ch;
    }
  }
  return new RegExp(out + '$');
}

export function sha256File(filePath: string): string {
  const hasher = new Bun.CryptoHasher('sha256');
  const bytes = readFileSync(filePath);
  hasher.update(bytes);
  return hasher.digest('hex');
}

/** Walks `root` recursively into a sorted manifest for `cp -r` / `sync`. */
export function buildManifest(root: string, excludes: string[] = [], hash = true): ManifestEntry[] {
  const entries: ManifestEntry[] = [];
  const walk = (absDir: string, prefix: string) => {
    const names = readdirSync(absDir).sort();
    for (const name of names) {
      const rel = prefix ? `${prefix}/${name}` : name;
      if (matchExclude(rel, excludes)) continue;
      const full = join(absDir, name);
      let st;
      try { st = lstatSync(full); } catch { continue; }
      if (st.isSymbolicLink()) continue;
      if (st.isDirectory()) {
        entries.push({ rel, kind: 'dir', size: 0, mtimeMs: st.mtimeMs, mode: st.mode & 0o777 });
        walk(full, rel);
      } else if (st.isFile()) {
        entries.push({
          rel,
          kind: 'file',
          size: st.size,
          mtimeMs: st.mtimeMs,
          mode: st.mode & 0o777,
          ...(hash ? { sha256: sha256File(full) } : {}),
        });
      }
    }
  };
  walk(root, '');
  return entries;
}

interface XferSocket {
  send(data: string | Uint8Array): unknown;
  close(code?: number, reason?: string): void;
}

interface ActiveUpload {
  dest: string;
  tmp: string;
  sink: ReturnType<ReturnType<typeof Bun.file>['writer']>;
  mode?: number;
  mtimeMs?: number;
  bytes: number;
}

interface XferState {
  canWrite: () => boolean;
  upload: ActiveUpload | null;
  closed: boolean;
}

const states = new WeakMap<object, XferState>();

function reply(ws: XferSocket, body: object): void {
  try { ws.send(JSON.stringify(body)); } catch {}
}

function abortUpload(state: XferState): void {
  const up = state.upload;
  if (!up) return;
  state.upload = null;
  try { void up.sink.end(); } catch {}
  try { unlinkSync(up.tmp); } catch {}
}

export function openRemoteXfer(ws: XferSocket, opts: { canWrite: () => boolean }): void {
  states.set(ws as object, { canWrite: opts.canWrite, upload: null, closed: false });
}

export function remoteXferMessage(ws: XferSocket, message: string | Uint8Array | ArrayBuffer): void {
  const state = states.get(ws as object);
  if (!state || state.closed) return;

  if (typeof message !== 'string') {
    const up = state.upload;
    if (!up) return;
    const bytes = message instanceof Uint8Array ? message : new Uint8Array(message);
    try {
      up.sink.write(bytes);
      up.bytes += bytes.byteLength;
    } catch (err) {
      abortUpload(state);
      reply(ws, { ok: false, error: err instanceof Error ? err.message : String(err) });
    }
    return;
  }

  let msg: any;
  try { msg = JSON.parse(message); } catch {
    reply(ws, { ok: false, error: 'Invalid JSON frame' });
    return;
  }

  switch (msg.op) {
    case 'stat': {
      const target = expandPath(String(msg.path ?? ''));
      if (!existsSync(target)) {
        reply(ws, { ok: true, exists: false, path: target });
        return;
      }
      try {
        const st = lstatSync(target);
        const kind = st.isDirectory() ? 'dir' : st.isFile() ? 'file' : 'other';
        reply(ws, { ok: true, exists: true, path: target, kind, size: st.size, mtimeMs: st.mtimeMs, mode: st.mode & 0o777 });
      } catch (err) {
        reply(ws, { ok: false, error: err instanceof Error ? err.message : String(err) });
      }
      return;
    }

    case 'manifest': {
      const target = expandPath(String(msg.path ?? ''));
      if (!existsSync(target)) {
        reply(ws, { ok: true, exists: false, root: target, entries: [] });
        return;
      }
      try {
        const st = lstatSync(target);
        if (!st.isDirectory()) {
          reply(ws, { ok: false, error: `Not a directory: ${target}` });
          return;
        }
        const excludes = Array.isArray(msg.excludes) ? msg.excludes.map(String) : [];
        const hash = msg.hash !== false;
        const entries = buildManifest(target, excludes, hash);
        reply(ws, { ok: true, exists: true, root: target, entries });
      } catch (err) {
        reply(ws, { ok: false, error: err instanceof Error ? err.message : String(err) });
      }
      return;
    }

    case 'get': {
      const target = expandPath(String(msg.path ?? ''));
      try {
        const st = lstatSync(target);
        if (!st.isFile()) {
          reply(ws, { ok: false, error: `Not a regular file: ${target}` });
          return;
        }
        reply(ws, { ok: true, path: target, size: st.size, mtimeMs: st.mtimeMs, mode: st.mode & 0o777 });
        void streamFile(ws, state, target);
      } catch (err) {
        reply(ws, { ok: false, error: err instanceof Error ? err.message : String(err) });
      }
      return;
    }

    case 'put': {
      if (!state.canWrite()) {
        reply(ws, { ok: false, error: 'This host does not allow write access over the hub' });
        return;
      }
      abortUpload(state);
      const dest = expandPath(String(msg.path ?? ''));
      try {
        mkdirSync(dirname(dest), { recursive: true });
        const tmp = join(dirname(dest), `.codiby-tmp-${randomUUID()}`);
        const sink = Bun.file(tmp).writer({ highWaterMark: 256 * 1024 });
        state.upload = {
          dest,
          tmp,
          sink,
          mode: typeof msg.mode === 'number' ? msg.mode : undefined,
          mtimeMs: typeof msg.mtimeMs === 'number' ? msg.mtimeMs : undefined,
          bytes: 0,
        };
        reply(ws, { ok: true, ready: true, path: dest });
      } catch (err) {
        reply(ws, { ok: false, error: err instanceof Error ? err.message : String(err) });
      }
      return;
    }

    case 'end': {
      const up = state.upload;
      if (!up) {
        reply(ws, { ok: false, error: 'No active upload' });
        return;
      }
      state.upload = null;
      void (async () => {
        try {
          await up.sink.end();
          if (typeof up.mode === 'number' && process.platform !== 'win32') {
            try { chmodSync(up.tmp, up.mode & 0o777); } catch {}
          }
          if (typeof up.mtimeMs === 'number' && Number.isFinite(up.mtimeMs)) {
            const t = new Date(up.mtimeMs);
            try { utimesSync(up.tmp, t, t); } catch {}
          }
          renameSync(up.tmp, up.dest);
          reply(ws, { ok: true, path: up.dest, bytes: up.bytes });
        } catch (err) {
          try { unlinkSync(up.tmp); } catch {}
          reply(ws, { ok: false, error: err instanceof Error ? err.message : String(err) });
        }
      })();
      return;
    }

    case 'mkdir': {
      if (!state.canWrite()) {
        reply(ws, { ok: false, error: 'This host does not allow write access over the hub' });
        return;
      }
      try {
        const target = expandPath(String(msg.path ?? ''));
        mkdirSync(target, { recursive: true });
        reply(ws, { ok: true, path: target });
      } catch (err) {
        reply(ws, { ok: false, error: err instanceof Error ? err.message : String(err) });
      }
      return;
    }

    case 'delete': {
      if (!state.canWrite()) {
        reply(ws, { ok: false, error: 'This host does not allow write access over the hub' });
        return;
      }
      try {
        const target = expandPath(String(msg.path ?? ''));
        rmSync(target, { recursive: true, force: true });
        reply(ws, { ok: true, path: target });
      } catch (err) {
        reply(ws, { ok: false, error: err instanceof Error ? err.message : String(err) });
      }
      return;
    }

    default:
      reply(ws, { ok: false, error: `Unknown op: ${String(msg.op)}` });
  }
}

async function streamFile(ws: XferSocket, state: XferState, filePath: string): Promise<void> {
  const CHUNK = 128 * 1024;
  const reader = Bun.file(filePath).stream().getReader();
  try {
    for (;;) {
      const { done, value } = await reader.read();
      if (done || state.closed) break;
      if (!value || value.byteLength === 0) continue;
      for (let off = 0; off < value.byteLength; off += CHUNK) {
        if (state.closed) return;
        ws.send(new Uint8Array(value.subarray(off, Math.min(off + CHUNK, value.byteLength))));
      }
    }
    if (!state.closed) reply(ws, { op: 'end' });
  } catch (err) {
    if (!state.closed) reply(ws, { op: 'error', error: err instanceof Error ? err.message : String(err) });
  } finally {
    try { reader.releaseLock(); } catch {}
  }
}

export function closeRemoteXfer(ws: XferSocket): void {
  const state = states.get(ws as object);
  if (!state) return;
  state.closed = true;
  abortUpload(state);
  states.delete(ws as object);
}
