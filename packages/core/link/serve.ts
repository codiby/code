/**
 * Serving a host's API over link frames (docs/hub.md, "Host ↔ hub link"):
 * each `http.request` runs in-process through the bridge's own `app.fetch`,
 * and each `ws.open` attaches a socket adapter to the bridge's WebSocket
 * handlers. Every request and `/ws` message is checked against the
 * permissions this host grants (api/scope.ts, link/ws-scope.ts).
 *
 * The same server runs over the hub link (link/client.ts) and over a direct
 * WebRTC data channel (link/p2p.ts): only the way frames travel changes.
 */

import type { WebSocketHandler } from 'bun';
import type { HostScope } from '../api/openapi';
import { hostAllows, type HostPermissions, type ScopeLookup } from '../api/scope';
import { describeClientOrigin } from '../network/client-origin';
import { parseSampleRate } from '../integrations/dictation';
import {
  CHUNK_BYTES, CreditSender, WsReassembler, responseHeaders, wsDataFrames, type Frame, type FrameOf,
} from './protocol';
import { frontendMessageScope } from './ws-scope';
import { commandAnswer, recordCommand } from './commands';

const COMMAND_HEADER = 'x-codiby-command-id';

/** What the link needs from the bridge it serves (index.ts). */
export interface LinkedBridge {
  /** The bridge's Hono `app.fetch`; `viaHub` marks the request as the hub's. */
  fetch(req: Request, env: { viaHub: true }): Response | Promise<Response>;
  websocket: WebSocketHandler<any>;
  scopeOf: ScopeLookup;
  hello(): { version: string; name: string; providers: string[]; agent?: boolean; sessionsSummary?: { total: number; running: number } };
}

/** `ServerWebSocket` look-alike handed to the bridge's handlers for one channel. */
export class LinkedSocket {
  readyState = 1;
  constructor(readonly data: Record<string, unknown>, private readonly out: (m: string | Uint8Array) => void, private readonly end: (code?: number, reason?: string) => void) {}
  send(message: string | Uint8Array | ArrayBuffer): number {
    if (this.readyState !== 1) return 0;
    this.out(message instanceof ArrayBuffer ? new Uint8Array(message) : message);
    return 1;
  }
  close(code?: number, reason?: string): void {
    if (this.readyState !== 1) return;
    this.readyState = 3;
    this.end(code, reason);
  }
  // Bun socket methods the handlers might reach for; pub/sub is not used across the link.
  subscribe(): void {}
  unsubscribe(): void {}
  isSubscribed(): boolean { return false; }
  getBufferedAmount(): number { return 0; }
}

interface Channel {
  socket: LinkedSocket;
  toHub: CreditSender<Frame>;
}

export interface FrameServerOptions {
  /** Sends one frame to the other end. */
  send(frame: Frame): void;
  /** The permissions in force right now. */
  permissions(): HostPermissions;
  /** False once the transport is gone: streams stop early. */
  isOpen(): boolean;
  /** `hub` or `p2p`, for the socket's origin. */
  via: 'hub' | 'p2p';
}

export class FrameServer {
  private channels = new Map<string, Channel>();
  private reassembler = new WsReassembler();
  /** Responses still streaming, by request id: `http.cancel` stops them. */
  private streams = new Map<string, ReadableStreamDefaultReader<Uint8Array>>();

  constructor(private readonly bridge: LinkedBridge, private readonly opts: FrameServerOptions) {}

  private send(frame: Frame): void {
    this.opts.send(frame);
  }

  /** Handles a serving frame; false when the frame is not one of them. */
  async handle(frame: Frame): Promise<boolean> {
    switch (frame.t) {
      case 'http.request':
        await this.runRequest(frame);
        return true;
      case 'http.cancel':
        await this.streams.get(frame.id)?.cancel().catch(() => {});
        this.streams.delete(frame.id);
        return true;
      case 'ws.open':
        this.openChannel(frame);
        return true;
      case 'ws.data':
        this.channelData(frame);
        return true;
      case 'ws.close': {
        const channel = this.channels.get(frame.ch);
        if (!channel) return true;
        this.channels.delete(frame.ch);
        this.reassembler.forget(frame.ch);
        channel.socket.readyState = 3;
        this.bridge.websocket.close?.(channel.socket as any, frame.code ?? 1000, frame.reason ?? '');
        return true;
      }
      case 'credit':
        this.channels.get(frame.ch)?.toHub.grant(frame.bytes);
        return true;
      default:
        return false;
    }
  }

  /** The transport is gone: streams stop and sockets close. */
  close(reason = 'link closed'): void {
    this.dropChannels(reason);
  }

  private refusal(scope: HostScope): string {
    return scope === 'local'
      ? 'This route is only available on the host itself'
      : `This host does not allow ${this.opts.via === 'hub' ? 'the hub' : 'direct'} ${scope} access`;
  }

  private respond(id: string, status: number, body: unknown): void {
    this.send({ t: 'http.response', id, status, headers: { 'content-type': 'application/json' } });
    this.send({ t: 'http.chunk', id, data: Buffer.from(JSON.stringify(body)).toString('base64'), end: true });
  }

  private async runRequest(f: FrameOf<'http.request'>): Promise<void> {
    if (!f.path.startsWith('/')) return this.respond(f.id, 400, { error: 'Bad path' });
    const scope = this.bridge.scopeOf(f.method, f.path);
    if (!scope) return this.respond(f.id, 404, { error: 'Not found' });
    if (!hostAllows(this.opts.permissions(), scope)) return this.respond(f.id, 403, { error: this.refusal(scope), scope });

    // An order from the hub's queue runs once: a retry gets the first answer.
    const commandId = f.headers[COMMAND_HEADER];
    if (commandId) {
      const done = commandAnswer(commandId);
      if (done) {
        this.send({ t: 'http.response', id: f.id, status: done.status, headers: done.headers });
        this.send({ t: 'http.chunk', id: f.id, data: Buffer.from(done.body).toString('base64'), end: true });
        return;
      }
    }

    const req = new Request(`http://hub.link${f.path}${f.query}`, {
      method: f.method,
      headers: f.headers,
      ...(f.body ? { body: Buffer.from(f.body, 'base64') } : {}),
    });
    let res: Response;
    try { res = await this.bridge.fetch(req, { viaHub: true }); } catch (err) {
      return this.respond(f.id, 500, { error: err instanceof Error ? err.message : String(err) });
    }
    if (commandId) {
      // Orders answer small JSON: kept whole, so a retry can be answered from the record.
      const body = await res.text().catch(() => '');
      const answer = { status: res.status, headers: responseHeaders(res.headers), body };
      recordCommand(commandId, answer);
      this.send({ t: 'http.response', id: f.id, status: answer.status, headers: answer.headers });
      this.send({ t: 'http.chunk', id: f.id, data: Buffer.from(body).toString('base64'), end: true });
      return;
    }
    this.send({ t: 'http.response', id: f.id, status: res.status, headers: responseHeaders(res.headers) });
    if (!res.body) return this.send({ t: 'http.chunk', id: f.id, data: '', end: true });

    // Re-cut the body so each piece fits a frame; stream it as it comes (SSE).
    const reader = res.body.getReader();
    this.streams.set(f.id, reader);
    try {
      for (;;) {
        const { done, value } = await reader.read();
        if (done) break;
        if (!this.streams.has(f.id)) return; // cancelled by the hub
        for (let i = 0; i < value.length; i += CHUNK_BYTES) {
          this.send({ t: 'http.chunk', id: f.id, data: Buffer.from(value.subarray(i, i + CHUNK_BYTES)).toString('base64'), end: false });
        }
        if (!this.opts.isOpen()) { await reader.cancel().catch(() => {}); return; }
      }
      if (this.streams.has(f.id)) this.send({ t: 'http.chunk', id: f.id, data: '', end: true });
    } catch {
      // Cancelled mid-read.
    } finally {
      this.streams.delete(f.id);
    }
  }

  /**
   * The WebSockets a device may open on this host through the hub or a
   * direct channel: the app's `/ws`, and composer dictation (PCM16 in, live
   * transcript out, integrations/dictation.ts), and Phone access, where the
   * phone dials in so agents can read and drive it (integrations/phone.ts).
   */
  private socketData(path: string, query: string): Record<string, unknown> | null {
    const params = new URLSearchParams(query.replace(/^\?/, ''));
    if (path === '/ws') return { type: 'frontend', origin: describeClientOrigin(null, this.opts.via, null), openSessionsOnly: params.get('sessions') === 'open', viaHub: true };
    if (path === '/dictation/ws') return { type: 'dictation', sampleRate: parseSampleRate(params.get('sample_rate')), viaHub: true };
    if (path === '/phone/ws') return { type: 'phone', viaHub: true };
    if (path === '/tcp/ws') {
      const port = Number(params.get('port'));
      if (!Number.isInteger(port) || port < 1 || port > 65535) return null;
      return { type: 'tcp-tunnel', port, viaHub: true };
    }
    if (path === '/shell/ws') {
      return {
        type: 'remote-shell',
        cwd: params.get('cwd'),
        cols: Number(params.get('cols')) || undefined,
        rows: Number(params.get('rows')) || undefined,
        cmd: params.get('cmd'),
        tty: params.get('tty') === '1',
        viaHub: true,
      };
    }
    if (path === '/xfer/ws') {
      return { type: 'remote-xfer', canWrite: () => hostAllows(this.opts.permissions(), 'write'), viaHub: true };
    }
    return null;
  }

  private openChannel(f: FrameOf<'ws.open'>): void {
    const data = this.socketData(f.path, f.query);
    const scope = data ? this.bridge.scopeOf('GET', f.path) : null;
    if (!data || !scope || !hostAllows(this.opts.permissions(), scope)) {
      this.send({ t: 'ws.close', ch: f.ch, code: 4403, reason: scope ? this.refusal(scope) : 'Not found' });
      return;
    }
    const ch = f.ch;
    let closing = false;
    const toHub = new CreditSender<Frame>((frame) => {
      this.send(frame);
      if (frame.t === 'ws.close') {
        this.channels.delete(ch);
        this.reassembler.forget(ch);
      }
    });
    const socket = new LinkedSocket(
      data,
      (message) => { for (const { frame, bytes } of wsDataFrames(ch, message)) toHub.send(frame, bytes); },
      (code, reason) => {
        if (closing || !this.channels.has(ch)) return;
        closing = true;
        // Queue `ws.close` behind any credit-paced `ws.data` frames so large
        // payloads finish delivering before the channel closes.
        toHub.send({ t: 'ws.close', ch, ...(code ? { code } : {}), ...(reason ? { reason } : {}) }, 0);
        this.bridge.websocket.close?.(socket as any, code ?? 1000, reason ?? '');
      },
    );
    this.channels.set(ch, { socket, toHub });
    this.bridge.websocket.open?.(socket as any);
  }

  private channelData(f: FrameOf<'ws.data'>): void {
    const channel = this.channels.get(f.ch);
    if (!channel) return;
    const raw = f.b64 ? Buffer.byteLength(f.data, 'base64') : Buffer.byteLength(f.data);
    if (raw) this.send({ t: 'credit', ch: f.ch, bytes: raw });
    const message = this.reassembler.push(f);
    if (message === null) return;
    if (typeof message === 'string') {
      const scoped = frontendMessageScope(message);
      if (scoped && !hostAllows(this.opts.permissions(), scoped.scope)) {
        channel.socket.send(JSON.stringify({ type: 'hub_refused', messageType: scoped.type, scope: scoped.scope, error: this.refusal(scoped.scope) }));
        return;
      }
    }
    this.bridge.websocket.message(channel.socket as any, message as any);
  }

  private dropChannels(reason: string): void {
    for (const reader of this.streams.values()) reader.cancel().catch(() => {});
    this.streams.clear();
    for (const [ch, channel] of this.channels) {
      this.channels.delete(ch);
      this.reassembler.forget(ch);
      channel.socket.readyState = 3;
      try { this.bridge.websocket.close?.(channel.socket as any, 1001, reason); } catch {}
    }
  }
}
