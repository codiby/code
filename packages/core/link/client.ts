/**
 * The host's side of the hub link (docs/hub.md, "Host ↔ hub link").
 *
 * Dials `WS <hub>/hub/link`, signs the hub's challenge with the host key,
 * says hello, and then serves the hub: each `http.request` runs in-process
 * through the bridge's own `app.fetch` (no network hop), and each `ws.open`
 * attaches a socket adapter to the bridge's WebSocket handlers, as if the
 * device had opened `/ws` here. Every request and every `/ws` message is
 * checked against the permissions this host grants (api/scope.ts,
 * link/ws-scope.ts). Reconnects with exponential backoff.
 */

import type { WebSocketHandler } from 'bun';
import type { HostScope } from '../api/openapi';
import { hostAllows, type HostPermissions, type ScopeLookup } from '../api/scope';
import { describeClientOrigin } from '../network/client-origin';
import { log, logError } from '../lib/logger';
import {
  CHUNK_BYTES, CreditReceiver, CreditSender, OFFLINE_AFTER_MS, PROTOCOL_VERSION, WsReassembler, decodeFrame,
  encodeFrame, responseHeaders, signAuth, wsDataFrames, type Frame, type FrameOf,
} from './protocol';
import { frontendMessageScope } from './ws-scope';
import { commandAnswer, recordCommand } from './commands';
import { currentSessions, onHostEvent } from './events';

const COMMAND_HEADER = 'x-codiby-command-id';

/** What the link needs from the bridge it serves (index.ts). */
export interface LinkedBridge {
  /** The bridge's Hono `app.fetch`; `viaHub` marks the request as the hub's. */
  fetch(req: Request, env: { viaHub: true }): Response | Promise<Response>;
  websocket: WebSocketHandler<any>;
  scopeOf: ScopeLookup;
  hello(): { version: string; name: string; providers: string[]; sessionsSummary?: { total: number; running: number } };
}

export interface LinkOptions {
  hubUrl: string;
  hostId: string;
  privateKeyPem: string;
  permissions: HostPermissions;
}

export interface LinkStatus {
  connected: boolean;
  lastError: string | null;
  connectedAt: number | null;
}

const MIN_BACKOFF_MS = 1_000;
const MAX_BACKOFF_MS = 60_000;

/** `ServerWebSocket` look-alike handed to the bridge's handlers for one channel. */
class LinkedSocket {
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
  toHub: CreditSender<FrameOf<'ws.data'>>;
  fromHub: CreditReceiver;
}

export class HubLinkClient {
  private ws: WebSocket | null = null;
  private stopped = false;
  private attempt = 0;
  private retryTimer: ReturnType<typeof setTimeout> | null = null;
  private watchdog: ReturnType<typeof setInterval> | null = null;
  private lastFromHub = 0;
  private channels = new Map<string, Channel>();
  private reassembler = new WsReassembler();
  /** Responses still streaming to the hub, by request id: `http.cancel` stops them. */
  private streams = new Map<string, ReadableStreamDefaultReader<Uint8Array>>();
  private offEvents: (() => void) | null = null;
  readonly status: LinkStatus = { connected: false, lastError: null, connectedAt: null };

  constructor(private readonly bridge: LinkedBridge, private options: LinkOptions) {}

  get permissions(): HostPermissions {
    return this.options.permissions;
  }

  start(): void {
    this.stopped = false;
    this.offEvents ??= onHostEvent((e) => {
      if (this.status.connected) this.send({ t: 'event', event: e.event, ...(e.data === undefined ? {} : { data: e.data }) });
    });
    this.connect();
    this.watchdog ??= setInterval(() => {
      // The hub pings every 20 s; silence for a minute means the link is dead.
      if (this.status.connected && Date.now() - this.lastFromHub > OFFLINE_AFTER_MS) this.ws?.close(4408, 'no ping');
    }, 10_000);
  }

  stop(): void {
    this.stopped = true;
    this.offEvents?.();
    this.offEvents = null;
    if (this.retryTimer) clearTimeout(this.retryTimer);
    if (this.watchdog) clearInterval(this.watchdog);
    this.watchdog = null;
    this.ws?.close(1000, 'unlinked');
    this.ws = null;
    this.dropChannels();
    this.status.connected = false;
  }

  /** New permissions take effect at once and are reported to the hub. */
  setPermissions(permissions: HostPermissions): void {
    this.options = { ...this.options, permissions };
    this.send({ t: 'permissions', permissions });
  }

  private send(frame: Frame): void {
    if (this.ws?.readyState === WebSocket.OPEN) this.ws.send(encodeFrame(frame));
  }

  private connect(): void {
    if (this.stopped) return;
    const url = `${this.options.hubUrl.replace(/^http/, 'ws').replace(/\/+$/, '')}/hub/link`;
    let ws: WebSocket;
    try { ws = new WebSocket(url); } catch (err) { return this.retry((err as Error).message); }
    this.ws = ws;
    ws.onmessage = (e) => {
      this.lastFromHub = Date.now();
      let frame: Frame;
      try { frame = decodeFrame(typeof e.data === 'string' ? e.data : new Uint8Array(e.data as ArrayBuffer)); } catch (err) {
        logError(`[hub-link] bad frame from hub: ${(err as Error).message}`);
        return;
      }
      void this.handle(frame).catch((err) => logError(`[hub-link] ${frame.t} failed: ${err instanceof Error ? err.stack || err.message : err}`));
    };
    ws.onclose = (e) => {
      if (this.ws !== ws) return;
      this.ws = null;
      const wasConnected = this.status.connected;
      this.status.connected = false;
      this.dropChannels();
      if (wasConnected) log(`[hub-link] link closed (${e.code}${e.reason ? ` ${e.reason}` : ''})`);
      this.retry(e.reason || `closed (${e.code})`);
    };
    ws.onerror = () => { this.status.lastError = `cannot reach ${this.options.hubUrl}`; };
  }

  private retry(reason: string): void {
    if (this.stopped) return;
    this.status.lastError = reason;
    const base = Math.min(MAX_BACKOFF_MS, MIN_BACKOFF_MS * 2 ** this.attempt++);
    const delay = base / 2 + Math.random() * base / 2;
    this.retryTimer = setTimeout(() => this.connect(), delay);
  }

  private async handle(frame: Frame): Promise<void> {
    switch (frame.t) {
      case 'challenge': {
        this.send(signAuth(this.options.privateKeyPem, frame.nonce, this.options.hostId));
        const hello = this.bridge.hello();
        this.send({ t: 'hello', ...hello, protocolVersion: PROTOCOL_VERSION, permissions: this.options.permissions });
        return;
      }
      case 'welcome':
        this.attempt = 0;
        this.status.connected = true;
        this.status.lastError = frame.needsUpdate ? 'The hub says this bridge needs an update' : null;
        this.status.connectedAt = Date.now();
        log(`[hub-link] linked to ${this.options.hubUrl} as ${this.options.hostId}`);
        // The hub's copy of the session list starts fresh on every link.
        this.send({ t: 'event', event: 'sessions', data: currentSessions() });
        return;
      case 'error':
        this.status.lastError = frame.error;
        logError(`[hub-link] hub refused the link: ${frame.error}`);
        return;
      case 'ping':
        this.send({ t: 'pong', at: frame.at });
        return;
      case 'http.request':
        return this.runRequest(frame);
      case 'http.cancel':
        await this.streams.get(frame.id)?.cancel().catch(() => {});
        this.streams.delete(frame.id);
        return;
      case 'ws.open':
        return this.openChannel(frame);
      case 'ws.data':
        return this.channelData(frame);
      case 'ws.close': {
        const channel = this.channels.get(frame.ch);
        if (!channel) return;
        this.channels.delete(frame.ch);
        this.reassembler.forget(frame.ch);
        channel.socket.readyState = 3;
        this.bridge.websocket.close?.(channel.socket as any, frame.code ?? 1000, frame.reason ?? '');
        return;
      }
      case 'credit':
        this.channels.get(frame.ch)?.toHub.grant(frame.bytes);
        return;
      default:
        return;
    }
  }

  private refusal(scope: HostScope): string {
    return scope === 'local'
      ? 'This route is only available on the host itself'
      : `This host does not allow the hub ${scope} access`;
  }

  private respond(id: string, status: number, body: unknown): void {
    this.send({ t: 'http.response', id, status, headers: { 'content-type': 'application/json' } });
    this.send({ t: 'http.chunk', id, data: Buffer.from(JSON.stringify(body)).toString('base64'), end: true });
  }

  private async runRequest(f: FrameOf<'http.request'>): Promise<void> {
    if (!f.path.startsWith('/')) return this.respond(f.id, 400, { error: 'Bad path' });
    const scope = this.bridge.scopeOf(f.method, f.path);
    if (!scope) return this.respond(f.id, 404, { error: 'Not found' });
    if (!hostAllows(this.options.permissions, scope)) return this.respond(f.id, 403, { error: this.refusal(scope), scope });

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
        if (!this.status.connected) { await reader.cancel().catch(() => {}); return; }
      }
      if (this.streams.has(f.id)) this.send({ t: 'http.chunk', id: f.id, data: '', end: true });
    } catch {
      // Cancelled mid-read.
    } finally {
      this.streams.delete(f.id);
    }
  }

  private openChannel(f: FrameOf<'ws.open'>): void {
    const scope = f.path === '/ws' ? this.bridge.scopeOf('GET', '/ws') : null;
    if (!scope || !hostAllows(this.options.permissions, scope)) {
      this.send({ t: 'ws.close', ch: f.ch, code: 4403, reason: scope ? this.refusal(scope) : 'Not found' });
      return;
    }
    const ch = f.ch;
    const toHub = new CreditSender<FrameOf<'ws.data'>>((frame) => this.send(frame));
    const socket = new LinkedSocket(
      // The device is somewhere on the internet, as far as this host knows.
      { type: 'frontend', origin: describeClientOrigin(null, 'hub', null), viaHub: true },
      (message) => { for (const { frame, bytes } of wsDataFrames(ch, message)) toHub.send(frame, bytes); },
      (code, reason) => {
        if (!this.channels.delete(ch)) return;
        this.send({ t: 'ws.close', ch, ...(code ? { code } : {}), ...(reason ? { reason } : {}) });
        this.bridge.websocket.close?.(socket as any, code ?? 1000, reason ?? '');
      },
    );
    this.channels.set(ch, { socket, toHub, fromHub: new CreditReceiver() });
    this.bridge.websocket.open?.(socket as any);
  }

  private channelData(f: FrameOf<'ws.data'>): void {
    const channel = this.channels.get(f.ch);
    if (!channel) return;
    const raw = f.b64 ? Buffer.byteLength(f.data, 'base64') : Buffer.byteLength(f.data);
    const grant = channel.fromHub.consume(raw);
    if (grant) this.send({ t: 'credit', ch: f.ch, bytes: grant });
    const message = this.reassembler.push(f);
    if (message === null) return;
    if (typeof message === 'string') {
      const scoped = frontendMessageScope(message);
      if (scoped && !hostAllows(this.options.permissions, scoped.scope)) {
        channel.socket.send(JSON.stringify({ type: 'hub_refused', messageType: scoped.type, scope: scoped.scope, error: this.refusal(scoped.scope) }));
        return;
      }
    }
    this.bridge.websocket.message(channel.socket as any, message as any);
  }

  private dropChannels(): void {
    for (const reader of this.streams.values()) reader.cancel().catch(() => {});
    this.streams.clear();
    for (const [ch, channel] of this.channels) {
      this.channels.delete(ch);
      this.reassembler.forget(ch);
      channel.socket.readyState = 3;
      try { this.bridge.websocket.close?.(channel.socket as any, 1001, 'hub link closed'); } catch {}
    }
  }
}
