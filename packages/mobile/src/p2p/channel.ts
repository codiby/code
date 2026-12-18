/**
 * The host's API over a direct channel: HTTP requests and `/ws` sockets as
 * link frames (packages/core/link/protocol.ts), whatever carries them. The
 * transport (a WebRTC data channel, manager.ts) only moves text.
 */

import { ChannelDecoder, encodeForChannel } from './codec';

type Frame = { t: string } & Record<string, unknown>;

const CREDIT_HALF = 128 * 1024;
let counter = 0;
const nextId = (prefix: string) => `${prefix}${Date.now().toString(36)}${(++counter).toString(36)}`;

/** Hermes has atob/btoa; the app's TS lib does not declare them. */
const b64 = globalThis as unknown as { btoa(s: string): string; atob(s: string): string };

function toBase64(text: string): string {
  return b64.btoa(unescape(encodeURIComponent(text)));
}
/** Bytes of one base64 piece, as a binary string (each piece decoded on its own). */
function binaryOf(data: string): string {
  return b64.atob(data);
}
/** UTF-8 text of a binary string. */
function utf8Text(binary: string): string {
  try {
    return decodeURIComponent(escape(binary));
  } catch {
    return binary;
  }
}

/**
 * UTF-8 size of a string: what the host counts for flow control
 * (Buffer.byteLength). Counting `length` (UTF-16 units) instead under-grants
 * for every accent or emoji, and the host's window shrinks until it stops.
 */
export function utf8Bytes(text: string): number {
  let bytes = 0;
  for (let i = 0; i < text.length; i++) {
    const c = text.charCodeAt(i);
    if (c < 0x80) {
      bytes += 1;
    } else if (c < 0x800) {
      bytes += 2;
    } else if (c >= 0xd800 && c <= 0xdbff) {
      // A surrogate pair is one 4-byte character.
      bytes += 4;
      i++;
    } else {
      bytes += 3;
    }
  }
  return bytes;
}

export interface DirectResponse {
  status: number;
  headers: Record<string, string>;
  text: string;
}

interface Pending {
  resolve(res: DirectResponse): void;
  reject(err: Error): void;
  status: number;
  headers: Record<string, string>;
  body: string;
}

/** `WebSocket` look-alike for the host's `/ws` over the channel (what SocketProvider uses). */
export class ChannelSocket {
  static readonly OPEN = 1;
  readyState = 0;
  onopen: (() => void) | null = null;
  onmessage: ((e: { data: string }) => void) | null = null;
  onclose: ((e: { code: number; reason: string }) => void) | null = null;
  onerror: (() => void) | null = null;
  private consumed = 0;

  constructor(private readonly channel: DirectChannel, readonly ch: string) {}

  send(data: string): void {
    if (this.readyState !== 1) {
      return;
    }
    this.channel.sendFrame({ t: 'ws.data', ch: this.ch, data, binary: false });
  }

  close(code = 1000, reason = ''): void {
    if (this.readyState === 3) {
      return;
    }
    this.channel.sendFrame({ t: 'ws.close', ch: this.ch, code, reason });
    this.closed(code, reason);
  }

  /** @internal */
  opened(): void {
    this.readyState = 1;
    this.onopen?.();
  }

  /**
   * Counts what arrived and hands the credit back, piece by piece: a message
   * larger than the host's window comes in several, and the host holds the
   * next one until the last is paid for.
   * @internal
   */
  consume(bytes: number): void {
    this.consumed += bytes;
    if (this.consumed >= CREDIT_HALF) {
      const grant = this.consumed;
      // Before sending: a synchronous transport delivers the next piece inside.
      this.consumed = 0;
      this.channel.sendFrame({ t: 'credit', ch: this.ch, bytes: grant });
    }
  }

  /** @internal */
  received(data: string): void {
    this.onmessage?.({ data });
  }

  /** @internal */
  closed(code: number, reason: string): void {
    if (this.readyState === 3) {
      return;
    }
    this.readyState = 3;
    this.channel.forgetSocket(this.ch);
    this.onclose?.({ code, reason });
  }
}

export class DirectChannel {
  private decoder = new ChannelDecoder();
  private pending = new Map<string, Pending>();
  private sockets = new Map<string, ChannelSocket>();
  private partials = new Map<string, string>();
  private isClosed = false;

  constructor(private readonly sendText: (text: string) => void) {}

  get closed(): boolean {
    return this.isClosed;
  }

  sendFrame(frame: Frame): void {
    if (this.isClosed) {
      return;
    }
    for (const part of encodeForChannel(JSON.stringify(frame))) {
      this.sendText(part);
    }
  }

  /** One HTTP request to the host; rejects if the channel closes first. */
  request(method: string, pathAndQuery: string, headers: Record<string, string>, body?: string): Promise<DirectResponse> {
    if (this.isClosed) {
      return Promise.reject(new Error('direct channel closed'));
    }
    const id = nextId('r');
    const q = pathAndQuery.indexOf('?');
    const path = q < 0 ? pathAndQuery : pathAndQuery.slice(0, q);
    const query = q < 0 ? '' : pathAndQuery.slice(q);
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject, status: 0, headers: {}, body: '' });
      this.sendFrame({
        t: 'http.request', id, method, path, query,
        headers: Object.fromEntries(Object.entries(headers).map(([k, v]) => [k.toLowerCase(), v])),
        ...(body !== undefined ? { body: toBase64(body) } : {}),
      });
    });
  }

  /** The host's `/ws` over the channel. */
  openSocket(path = '/ws', query = ''): ChannelSocket {
    const ch = nextId('c');
    const socket = new ChannelSocket(this, ch);
    this.sockets.set(ch, socket);
    this.sendFrame({ t: 'ws.open', ch, path, query });
    // The host attaches the socket on ws.open and answers with data, never with an ack.
    setTimeout(() => socket.readyState === 0 && socket.opened(), 0);
    return socket;
  }

  /** @internal */
  forgetSocket(ch: string): void {
    this.sockets.delete(ch);
    this.partials.delete(ch);
  }

  /** A message from the transport. */
  receive(text: string): void {
    const whole = this.decoder.push(text);
    if (whole === null) {
      return;
    }
    let f: Frame;
    try {
      f = JSON.parse(whole) as Frame;
    } catch {
      return;
    }
    switch (f.t) {
      case 'http.response': {
        const p = this.pending.get(String(f.id));
        if (p) {
          p.status = Number(f.status);
          p.headers = (f.headers as Record<string, string>) ?? {};
        }
        return;
      }
      case 'http.chunk': {
        const id = String(f.id);
        const p = this.pending.get(id);
        if (!p) {
          return;
        }
        if (f.data) {
          // Each chunk is base64 on its own (it may end in padding): decode, then join the bytes.
          p.body += binaryOf(String(f.data));
        }
        if (f.end) {
          this.pending.delete(id);
          p.resolve({ status: p.status, headers: p.headers, text: utf8Text(p.body) });
        }
        return;
      }
      case 'ws.data': {
        const ch = String(f.ch);
        const socket = this.sockets.get(ch);
        if (!socket) {
          return;
        }
        if (socket.readyState === 0) {
          socket.opened();
        }
        const data = String(f.data);
        if (f.b64 || f.binary) {
          const piece = binaryOf(data);
          const acc = (this.partials.get(ch) ?? '') + piece;
          if (f.more) {
            this.partials.set(ch, acc);
            socket.consume(piece.length);
            return;
          }
          this.partials.delete(ch);
          if (!f.binary) {
            socket.received(utf8Text(acc));
          }
          socket.consume(piece.length);
          return;
        }
        socket.received(data);
        socket.consume(utf8Bytes(data));
        return;
      }
      case 'ws.close': {
        this.sockets.get(String(f.ch))?.closed(Number(f.code) || 1000, String(f.reason ?? ''));
        return;
      }
      default:
        return;
    }
  }

  /** The transport went away: everything pending fails, sockets close. */
  close(): void {
    if (this.isClosed) {
      return;
    }
    this.isClosed = true;
    for (const p of this.pending.values()) {
      p.reject(new Error('direct channel closed'));
    }
    this.pending.clear();
    for (const socket of [...this.sockets.values()]) {
      socket.closed(1001, 'direct channel closed');
    }
  }
}

