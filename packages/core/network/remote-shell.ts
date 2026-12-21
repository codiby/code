/**
 * Ephemeral remote shell & command execution over WebSocket (`/shell/ws`,
 * proxied through the hub as `GET /hosts/:id/shell`).
 *
 * Two modes, driven by query parameters:
 *   - Interactive PTY (no `cmd`, or `tty=1`): spawns a login shell (or `cmd` in
 *     a controlling TTY). Binary WS frames carry raw terminal I/O; text JSON
 *     frames carry `{ type: 'resize', cols, rows }`, `{ type: 'signal', signal }`,
 *     `{ type: 'ready', pid, cwd }`, and `{ type: 'exit', code }`.
 *   - Pipe exec (`cmd` without `tty=1`): runs `cmd` with separate stdin/stdout/
 *     stderr pipes (binary-safe, identical to `ssh host cmd`). Binary WS frames
 *     from host are tagged with byte 1 (stdout) or 2 (stderr); binary frames
 *     from client go to stdin; text `{ type: 'eof' }` closes stdin.
 */

import { existsSync, statSync } from 'fs';
import { homedir } from 'os';
import { resolve } from 'path';
import { log } from '../lib/logger';
import { spawnPty, type PtyHandle } from '../process/pty';

export interface RemoteShellOptions {
  cwd?: string | null;
  cols?: number;
  rows?: number;
  cmd?: string | null;
  tty?: boolean;
}

interface ShellSocket {
  send(data: string | Uint8Array): unknown;
  close(code?: number, reason?: string): void;
}

type Session =
  | { kind: 'pty'; pty: PtyHandle; closed: boolean }
  | { kind: 'pipe'; proc: ReturnType<typeof Bun.spawn>; closed: boolean };

const sessions = new WeakMap<object, Session>();
const encoder = new TextEncoder();
const decoder = new TextDecoder();

function resolveCwd(raw?: string | null): string {
  const home = homedir();
  if (!raw || !raw.trim()) return home;
  let target = raw.trim();
  if (target === '~') target = home;
  else if (target.startsWith('~/') || target.startsWith('~\\')) target = resolve(home, target.slice(2));
  else target = resolve(home, target);
  try {
    if (existsSync(target) && statSync(target).isDirectory()) return target;
  } catch {}
  return home;
}

function sendJson(ws: ShellSocket, msg: object): void {
  try { ws.send(JSON.stringify(msg)); } catch {}
}

function sendTagged(ws: ShellSocket, tag: 1 | 2, chunk: Uint8Array): void {
  const CHUNK = 64 * 1024;
  for (let off = 0; off < chunk.byteLength; off += CHUNK) {
    const slice = chunk.subarray(off, Math.min(off + CHUNK, chunk.byteLength));
    const framed = new Uint8Array(slice.byteLength + 1);
    framed[0] = tag;
    framed.set(slice, 1);
    try { ws.send(framed); } catch { return; }
  }
}

export function openRemoteShell(ws: ShellSocket, opts: RemoteShellOptions): void {
  const cwd = resolveCwd(opts.cwd);
  const cmd = opts.cmd?.trim() ? opts.cmd : null;
  const usePty = !cmd || Boolean(opts.tty);

  if (usePty) {
    const cols = Math.max(20, Math.min(400, Number(opts.cols) || 80));
    const rows = Math.max(5, Math.min(200, Number(opts.rows) || 24));
    const pty = spawnPty({ cwd, cols, rows, ...(cmd ? { command: cmd } : {}) });
    if (!pty) {
      sendJson(ws, { type: 'error', error: 'PTY unavailable on this host' });
      ws.close(1011, 'PTY unavailable');
      return;
    }
    const session: Session = { kind: 'pty', pty, closed: false };
    sessions.set(ws as object, session);
    sendJson(ws, { type: 'ready', pid: pty.pid, cwd, tty: true });
    pty.onData((text) => {
      if (session.closed) return;
      try { ws.send(encoder.encode(text)); } catch {}
    });
    pty.onExit((code) => {
      if (session.closed) return;
      session.closed = true;
      sendJson(ws, { type: 'exit', code });
      ws.close(1000);
    });
    return;
  }

  // Pipe mode: binary-safe stdout/stderr separation.
  const isWin = process.platform === 'win32';
  const argv = isWin
    ? ['powershell.exe', '-NoLogo', '-NonInteractive', '-Command', cmd!]
    : [process.env.SHELL || '/bin/bash', '-lc', cmd!];

  let proc: ReturnType<typeof Bun.spawn>;
  try {
    proc = Bun.spawn(argv, {
      cwd,
      stdin: 'pipe',
      stdout: 'pipe',
      stderr: 'pipe',
      env: { ...process.env, TERM: process.env.TERM || 'xterm-256color' },
    });
  } catch (err) {
    const msg = err instanceof Error ? err.message : String(err);
    log(`[remote-shell] spawn failed: ${msg}`);
    sendJson(ws, { type: 'error', error: msg });
    ws.close(1011, msg);
    return;
  }

  const session: Session = { kind: 'pipe', proc, closed: false };
  sessions.set(ws as object, session);
  sendJson(ws, { type: 'ready', pid: proc.pid, cwd, tty: false });

  const pump = async (stream: ReadableStream<Uint8Array> | null | number | undefined, tag: 1 | 2) => {
    if (!stream || typeof stream === 'number') return;
    const reader = stream.getReader();
    try {
      for (;;) {
        const { done, value } = await reader.read();
        if (done || session.closed) break;
        if (value && value.byteLength > 0) sendTagged(ws, tag, value);
      }
    } catch {
      // Stream cancelled on disconnect.
    } finally {
      try { reader.releaseLock(); } catch {}
    }
  };

  void Promise.all([
    pump(proc.stdout as ReadableStream<Uint8Array>, 1),
    pump(proc.stderr as ReadableStream<Uint8Array>, 2),
    proc.exited,
  ]).then(([, , code]) => {
    if (session.closed) return;
    session.closed = true;
    sendJson(ws, { type: 'exit', code: code ?? 0 });
    ws.close(1000);
  });
}

export function remoteShellMessage(ws: ShellSocket, message: string | Uint8Array | ArrayBuffer): void {
  const session = sessions.get(ws as object);
  if (!session || session.closed) return;

  if (typeof message === 'string') {
    let ctrl: { type?: string; cols?: number; rows?: number; signal?: string; data?: string };
    try { ctrl = JSON.parse(message); } catch { return; }
    if (session.kind === 'pty') {
      if (ctrl.type === 'resize' && typeof ctrl.cols === 'number' && typeof ctrl.rows === 'number') {
        session.pty.resize(Math.max(20, Math.min(400, ctrl.cols)), Math.max(5, Math.min(200, ctrl.rows)));
      } else if (ctrl.type === 'signal' && typeof ctrl.signal === 'string') {
        try { session.pty.kill(ctrl.signal as NodeJS.Signals); } catch {}
      } else if (ctrl.type === 'input' && typeof ctrl.data === 'string') {
        session.pty.write(ctrl.data);
      }
    } else {
      if (ctrl.type === 'eof') {
        try { (session.proc.stdin as any)?.end?.(); } catch {}
      } else if (ctrl.type === 'signal' && typeof ctrl.signal === 'string') {
        try { session.proc.kill(ctrl.signal as NodeJS.Signals); } catch {}
      }
    }
    return;
  }

  const bytes = message instanceof Uint8Array ? message : new Uint8Array(message);
  if (session.kind === 'pty') {
    session.pty.write(decoder.decode(bytes));
  } else {
    try { (session.proc.stdin as any)?.write?.(bytes); } catch {}
  }
}

export function closeRemoteShell(ws: ShellSocket): void {
  const session = sessions.get(ws as object);
  if (!session) return;
  session.closed = true;
  sessions.delete(ws as object);
  if (session.kind === 'pty') {
    try { session.pty.kill('SIGHUP'); } catch {}
  } else {
    try { (session.proc.stdin as any)?.end?.(); } catch {}
    try { session.proc.kill('SIGTERM'); } catch {}
  }
}
