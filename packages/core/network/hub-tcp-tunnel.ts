/**
 * Target-host side of TCP port forwarding over the hub link.
 *
 * Each `WS /tcp/ws?port=<N>` channel (opened via the hub's `GET /hosts/:id/tcp`)
 * dials `127.0.0.1:<N>` on this machine and pipes raw binary frames in both
 * directions — the hub equivalent of `ssh -L <local>:localhost:<N>`.
 *
 * Only loopback (`127.0.0.1`) is ever dialled so this cannot act as an open
 * proxy into other machines on the host's LAN.
 */

import type { Socket } from 'bun';
import { log } from '../lib/logger';

/** Writes bytes to a Bun TCP socket without dropping data on partial writes. */
export class TcpWriteQueue {
  private pending: Uint8Array[] = [];
  private wantEnd = false;

  constructor(private readonly socket: Socket<any>) {}

  write(chunk: Uint8Array): void {
    if (chunk.byteLength === 0) return;
    if (this.pending.length > 0) {
      this.pending.push(chunk);
      return;
    }
    const written = this.socket.write(chunk);
    if (written < chunk.byteLength) {
      this.pending.push(chunk.subarray(written));
    }
  }

  drain(): void {
    while (this.pending.length > 0) {
      const head = this.pending[0]!;
      const written = this.socket.write(head);
      if (written === 0) return;
      if (written < head.byteLength) {
        this.pending[0] = head.subarray(written);
        return;
      }
      this.pending.shift();
    }
    if (this.wantEnd) {
      try { this.socket.end(); } catch {}
    }
  }

  end(): void {
    this.wantEnd = true;
    if (this.pending.length === 0) {
      try { this.socket.end(); } catch {}
    }
  }
}

interface TunnelSocket {
  send(data: string | Uint8Array): unknown;
  close(code?: number, reason?: string): void;
}

interface TunnelState {
  tcp: Socket<TunnelState> | null;
  writer: TcpWriteQueue | null;
  pendingIn: Uint8Array[];
  closed: boolean;
}

const active = new WeakMap<object, TunnelState>();

function toBytes(message: string | Uint8Array | ArrayBuffer): Uint8Array {
  if (message instanceof Uint8Array) return message;
  if (message instanceof ArrayBuffer) return new Uint8Array(message);
  return new TextEncoder().encode(message);
}

export function openTcpTunnel(ws: TunnelSocket, port: number): void {
  if (!Number.isInteger(port) || port < 1 || port > 65535) {
    ws.close(4400, 'Invalid port');
    return;
  }
  const state: TunnelState = { tcp: null, writer: null, pendingIn: [], closed: false };
  active.set(ws as object, state);

  void Bun.connect<TunnelState>({
    hostname: '127.0.0.1',
    port,
    data: state,
    socket: {
      open(socket) {
        if (state.closed) {
          try { socket.end(); } catch {}
          return;
        }
        state.tcp = socket;
        state.writer = new TcpWriteQueue(socket);
        for (const chunk of state.pendingIn.splice(0)) {
          state.writer.write(chunk);
        }
      },
      data(_socket, data) {
        if (state.closed) return;
        // Copy out of Bun's reusable receive buffer before queueing async frames.
        ws.send(new Uint8Array(data));
      },
      drain() {
        state.writer?.drain();
      },
      end() {
        if (state.closed) return;
        state.closed = true;
        ws.close(1000);
      },
      close() {
        if (state.closed) return;
        state.closed = true;
        ws.close(1000);
      },
      error(_socket, err) {
        if (state.closed) return;
        state.closed = true;
        ws.close(1011, err.message);
      },
      connectError(_socket, err) {
        if (state.closed) return;
        state.closed = true;
        ws.close(1011, err.message);
      },
    },
  }).catch((err) => {
    if (state.closed) return;
    state.closed = true;
    const msg = err instanceof Error ? err.message : String(err);
    log(`[tcp-tunnel] connect 127.0.0.1:${port} failed: ${msg}`);
    ws.close(1011, msg);
  });
}

export function tcpTunnelMessage(ws: TunnelSocket, message: string | Uint8Array | ArrayBuffer): void {
  const state = active.get(ws as object);
  if (!state || state.closed) return;
  const bytes = toBytes(message);
  if (state.writer) {
    state.writer.write(bytes);
  } else {
    state.pendingIn.push(bytes);
  }
}

export function closeTcpTunnel(ws: TunnelSocket): void {
  const state = active.get(ws as object);
  if (!state) return;
  state.closed = true;
  state.pendingIn.length = 0;
  if (state.writer) {
    state.writer.end();
  } else if (state.tcp) {
    try { state.tcp.end(); } catch {}
  }
  active.delete(ws as object);
}
