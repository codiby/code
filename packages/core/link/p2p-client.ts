/**
 * Client side of direct device ↔ host channels over WebRTC (docs/hub.md, "P2P").
 *
 * Used by the desktop bridge (`network/hub-remotes.ts`) and the `codiby` CLI
 * (`network/remote-cli.ts`) to upgrade hub-proxied traffic to a direct
 * peer-to-peer WebRTC DataChannel. The hub only relays signalling
 * (`WS /hosts/:id/rtc`) and hands out ICE servers (`GET /hub/ice`); once the
 * DataChannel opens, HTTP requests, `/ws`, `/tcp/ws`, `/shell/ws` and `/xfer/ws`
 * run directly peer-to-peer using the exact same link frames as the hub link.
 *
 * Both sides verify each other's Ed25519-signed DTLS fingerprint, so the hub
 * cannot MITM the direct channel. If `node-datachannel` is absent, the host
 * does not trust this desktop key yet, or ICE fails, callers seamlessly stay on
 * (or fall back to) the hub relay.
 */

import { randomUUID } from 'crypto';
import { log } from '../lib/logger';
import { ChannelDecoder, encodeForChannel, rtcMessage, sdpFingerprint } from './dc-codec';
import { signMessage, verifyMessage } from './keys';
import { iceStrings, loadNdc, type Ndc } from './p2p';
import {
  CHUNK_BYTES, CreditSender, WsReassembler, decodeFrame, encodeFrame, wsDataFrames,
  type Frame, type FrameOf,
} from './protocol';

const DEFAULT_CONNECT_TIMEOUT_MS = 10_000;
const DEFAULT_KEEPALIVE_MS = 15_000;
const KEEPALIVE_TIMEOUT_MS = 5_000;
const SIGNAL_PING_MS = 30_000;
const RESPONSE_HEADERS_TIMEOUT_MS = 120_000;

export interface IceServerConfig {
  urls: string | string[];
  username?: string;
  credential?: string;
}

/** WebSocket-compatible socket multiplexed over a direct WebRTC DataChannel. */
export interface DirectSocket {
  readonly readyState: number;
  readonly transport: 'p2p';
  onopen: (() => void) | null;
  onmessage: ((event: { data: string | Uint8Array }) => void) | null;
  onclose: ((event: { code: number; reason: string }) => void) | null;
  onerror: ((event?: unknown) => void) | null;
  send(data: string | Uint8Array): void;
  close(code?: number, reason?: string): void;
}

class DirectSocketImpl implements DirectSocket {
  readyState = 0;
  readonly transport = 'p2p' as const;
  onopen: (() => void) | null = null;
  onmessage: ((event: { data: string | Uint8Array }) => void) | null = null;
  onclose: ((event: { code: number; reason: string }) => void) | null = null;
  onerror: ((event?: unknown) => void) | null = null;

  constructor(
    private readonly channel: DirectChannel,
    readonly ch: string,
  ) {}

  send(data: string | Uint8Array): void {
    if (this.readyState === 3 || this.channel.closed) return;
    this.channel._sendSocketData(this.ch, data);
  }

  close(code = 1000, reason = ''): void {
    if (this.readyState === 3) return;
    this.readyState = 3;
    this.channel._closeSocketFromClient(this.ch, code, reason);
  }

  /** @internal */
  _markOpen(): void {
    if (this.readyState !== 0) return;
    this.readyState = 1;
    try { this.onopen?.(); } catch {}
  }

  /** @internal */
  _deliver(data: string | Uint8Array): void {
    if (this.readyState === 3) return;
    if (this.readyState === 0) this._markOpen();
    try { this.onmessage?.({ data }); } catch {}
  }

  /** @internal */
  _markClosed(code: number, reason: string): void {
    if (this.readyState === 3) return;
    this.readyState = 3;
    try { this.onclose?.({ code, reason }); } catch {}
  }
}

interface PendingRequest {
  resolve(res: Response): void;
  reject(err: Error): void;
  controller?: ReadableStreamDefaultController<Uint8Array>;
  timer: ReturnType<typeof setTimeout>;
  onAbort?: () => void;
  signal?: AbortSignal;
}

interface ChannelEntry {
  socket: DirectSocketImpl;
  toHost: CreditSender<Frame>;
  closing: boolean;
}

/**
 * Multiplexes HTTP requests and WebSocket-style channels (`/ws`, `/tcp/ws`,
 * `/shell/ws`, `/xfer/ws`) over one open WebRTC DataChannel using the hub link
 * frame protocol (`link/protocol.ts`).
 */
export class DirectChannel {
  private decoder = new ChannelDecoder();
  private reassembler = new WsReassembler();
  private pending = new Map<string, PendingRequest>();
  private channels = new Map<string, ChannelEntry>();
  private isClosed = false;

  constructor(private readonly sendText: (text: string) => void) {}

  get closed(): boolean {
    return this.isClosed;
  }

  sendFrame(frame: Frame): void {
    if (this.isClosed) return;
    try {
      for (const part of encodeForChannel(encodeFrame(frame))) {
        this.sendText(part);
      }
    } catch {
      this.close('direct channel write failed');
    }
  }

  /** Sends one HTTP request directly to the host and streams back its Response. */
  request(input: {
    method: string;
    path: string;
    query: string;
    headers: Record<string, string>;
    body?: Uint8Array;
    signal?: AbortSignal;
  }): Promise<Response> {
    if (this.isClosed) {
      return Promise.reject(new Error('direct channel closed'));
    }
    if (input.body && input.body.byteLength > CHUNK_BYTES) {
      return Promise.reject(new Error('Request body too large for direct channel'));
    }
    if (input.signal?.aborted) {
      return Promise.reject(new Error('Request aborted'));
    }
    const id = randomUUID();
    return new Promise<Response>((resolve, reject) => {
      const cleanup = () => {
        clearTimeout(timer);
        if (input.signal && onAbort) input.signal.removeEventListener('abort', onAbort);
      };
      const timer = setTimeout(() => {
        const p = this.pending.get(id);
        if (!p) return;
        this.pending.delete(id);
        cleanup();
        this.sendFrame({ t: 'http.cancel', id });
        reject(new Error('The host did not answer over direct channel'));
      }, RESPONSE_HEADERS_TIMEOUT_MS);

      const onAbort = () => {
        const p = this.pending.get(id);
        if (!p) return;
        this.pending.delete(id);
        cleanup();
        this.sendFrame({ t: 'http.cancel', id });
        if (p.controller) {
          try { p.controller.error(new Error('Request aborted')); } catch {}
        } else {
          reject(new Error('Request aborted'));
        }
      };

      if (input.signal) input.signal.addEventListener('abort', onAbort, { once: true });
      this.pending.set(id, { resolve, reject, timer, onAbort, signal: input.signal });
      this.sendFrame({
        t: 'http.request',
        id,
        method: input.method,
        path: input.path,
        query: input.query,
        headers: Object.fromEntries(Object.entries(input.headers).map(([k, v]) => [k.toLowerCase(), v])),
        ...(input.body && input.body.byteLength ? { body: Buffer.from(input.body).toString('base64') } : {}),
      });
    });
  }

  /** Opens a multiplexed WebSocket channel (`/ws`, `/tcp/ws`, `/shell/ws`, `/xfer/ws`). */
  openSocket(path: string, query = ''): DirectSocket {
    const ch = randomUUID();
    const socket = new DirectSocketImpl(this, ch);
    if (this.isClosed) {
      setTimeout(() => socket._markClosed(1001, 'direct channel closed'), 0);
      return socket;
    }
    const entry: ChannelEntry = {
      socket,
      closing: false,
      toHost: new CreditSender<Frame>((frame) => {
        this.sendFrame(frame);
        if (frame.t === 'ws.close') {
          this.channels.delete(ch);
          this.reassembler.forget(ch);
        }
      }),
    };
    this.channels.set(ch, entry);
    this.sendFrame({ t: 'ws.open', ch, path, query });
    // FrameServer attaches the socket immediately on `ws.open` without a separate ack.
    setTimeout(() => socket._markOpen(), 0);
    return socket;
  }

  /** @internal */
  _sendSocketData(ch: string, data: string | Uint8Array): void {
    const entry = this.channels.get(ch);
    if (!entry || entry.closing) return;
    for (const { frame, bytes } of wsDataFrames(ch, data)) {
      entry.toHost.send(frame, bytes);
    }
  }

  /** @internal */
  _closeSocketFromClient(ch: string, code?: number, reason?: string): void {
    const entry = this.channels.get(ch);
    if (!entry || entry.closing) return;
    entry.closing = true;
    const closeFrame: Frame = {
      t: 'ws.close',
      ch,
      ...(code ? { code } : {}),
      ...(reason ? { reason } : {}),
    };
    // Queue behind any buffered `ws.data` so close never overtakes in-flight bytes.
    entry.toHost.send(closeFrame, 0);
  }

  /** Feeds one raw WebRTC DataChannel message into the frame decoder. */
  receive(raw: string | ArrayBuffer | Uint8Array): void {
    if (this.isClosed) return;
    const text = typeof raw === 'string'
      ? raw
      : Buffer.from(raw instanceof ArrayBuffer ? new Uint8Array(raw) : raw).toString('utf8');
    const whole = this.decoder.push(text);
    if (whole === null) return;
    let frame: Frame;
    try { frame = decodeFrame(whole); } catch { return; }
    this.handleFrame(frame);
  }

  private handleFrame(frame: Frame): void {
    switch (frame.t) {
      case 'http.response': {
        const p = this.pending.get(frame.id);
        if (!p) return;
        clearTimeout(p.timer);
        const id = frame.id;
        const body = new ReadableStream<Uint8Array>({
          start: (controller) => { p.controller = controller; },
          cancel: () => {
            const cur = this.pending.get(id);
            if (!cur) return;
            this.pending.delete(id);
            if (cur.signal && cur.onAbort) cur.signal.removeEventListener('abort', cur.onAbort);
            this.sendFrame({ t: 'http.cancel', id });
          },
        });
        p.resolve(new Response(body, { status: frame.status, headers: frame.headers }));
        return;
      }
      case 'http.chunk': {
        const p = this.pending.get(frame.id);
        if (!p?.controller) return;
        try {
          if (frame.data) p.controller.enqueue(Buffer.from(frame.data, 'base64'));
          if (frame.end) p.controller.close();
        } catch {
          this.pending.delete(frame.id);
          if (p.signal && p.onAbort) p.signal.removeEventListener('abort', p.onAbort);
          this.sendFrame({ t: 'http.cancel', id: frame.id });
          return;
        }
        if (frame.end) {
          this.pending.delete(frame.id);
          if (p.signal && p.onAbort) p.signal.removeEventListener('abort', p.onAbort);
        }
        return;
      }
      case 'ws.data': {
        const entry = this.channels.get(frame.ch);
        if (!entry || entry.closing) return;
        const message = this.reassembler.push(frame);
        const raw = frame.b64 ? Buffer.byteLength(frame.data, 'base64') : Buffer.byteLength(frame.data);
        if (message !== null) entry.socket._deliver(message);
        if (raw > 0) this.sendFrame({ t: 'credit', ch: frame.ch, bytes: raw });
        return;
      }
      case 'ws.close': {
        const entry = this.channels.get(frame.ch);
        if (!entry) return;
        this.channels.delete(frame.ch);
        this.reassembler.forget(frame.ch);
        entry.socket._markClosed(frame.code && frame.code >= 3000 ? frame.code : 1000, frame.reason ?? '');
        return;
      }
      case 'credit':
        this.channels.get(frame.ch)?.toHost.grant(frame.bytes);
        return;
      default:
        return;
    }
  }

  close(reason = 'direct channel closed'): void {
    if (this.isClosed) return;
    this.isClosed = true;
    for (const [id, p] of this.pending) {
      this.pending.delete(id);
      clearTimeout(p.timer);
      if (p.signal && p.onAbort) p.signal.removeEventListener('abort', p.onAbort);
      if (p.controller) {
        try { p.controller.error(new Error(reason)); } catch {}
      } else {
        p.reject(new Error(reason));
      }
    }
    for (const [ch, entry] of this.channels) {
      this.channels.delete(ch);
      this.reassembler.forget(ch);
      entry.socket._markClosed(1001, reason);
    }
  }
}

// ---------------------------------------------------------------------------
// WebRTC negotiation via hub signalling (`WS /hosts/:id/rtc`)
// ---------------------------------------------------------------------------

export type DirectState = 'connecting' | 'direct' | 'failed' | 'closed';

export interface DirectConnectOptions {
  hubUrl: string;
  token: string;
  hostId: string;
  hostPublicKey: string;
  privateKeyPem: string;
  connectTimeoutMs?: number;
  /** Periodic `/health` check over the DataChannel; 0 disables (for short-lived CLI calls). */
  keepaliveMs?: number;
  /** Optional ICE server override (defaults to `GET /hub/ice`). */
  iceServers?: IceServerConfig[];
  onStateChange?: (conn: DirectConnection) => void;
}

export class DirectConnection {
  state: DirectState = 'connecting';
  channel: DirectChannel | null = null;
  lastError: string | null = null;
  /** True when the remote refused trust/P2P support (worth a long backoff). */
  permanentFailure = false;

  private ws: WebSocket | null = null;
  private pc: InstanceType<Ndc['PeerConnection']> | null = null;
  private dc: ReturnType<InstanceType<Ndc['PeerConnection']>['createDataChannel']> | null = null;
  private connectTimer: ReturnType<typeof setTimeout> | null = null;
  private keepaliveTimer: ReturnType<typeof setInterval> | null = null;
  private signalPingTimer: ReturnType<typeof setInterval> | null = null;

  constructor(private readonly opts: DirectConnectOptions) {}

  get hostId(): string {
    return this.opts.hostId;
  }

  private setState(next: DirectState): void {
    if (this.state === next) return;
    this.state = next;
    try { this.opts.onStateChange?.(this); } catch {}
  }

  async connect(): Promise<DirectChannel> {
    if (process.env.CODIBY_P2P === '0') {
      this.permanentFailure = true;
      return this.failAndThrow('p2p disabled by CODIBY_P2P=0');
    }
    const lib = await loadNdc();
    if (!lib) {
      this.permanentFailure = true;
      return this.failAndThrow('node-datachannel unavailable');
    }

    let iceServers = this.opts.iceServers;
    if (!iceServers) {
      try {
        const res = await fetch(`${this.opts.hubUrl.replace(/\/+$/, '')}/hub/ice`, {
          headers: { authorization: `Bearer ${this.opts.token}` },
          signal: AbortSignal.timeout(5_000),
        });
        if (res.ok) {
          iceServers = ((await res.json()) as { iceServers?: IceServerConfig[] }).iceServers ?? [];
        } else {
          iceServers = [];
        }
      } catch {
        iceServers = [];
      }
    }

    const wsBase = this.opts.hubUrl.replace(/^http(s?):\/\//i, 'ws$1://').replace(/\/+$/, '');
    const signalUrl = `${wsBase}/hosts/${encodeURIComponent(this.opts.hostId)}/rtc?t=${encodeURIComponent(this.opts.token)}`;

    return await new Promise<DirectChannel>((resolve, reject) => {
      let settled = false;
      const resolveOnce = (ch: DirectChannel) => {
        if (settled) return;
        settled = true;
        resolve(ch);
      };
      const rejectOnce = (err: Error) => {
        if (settled) return;
        settled = true;
        reject(err);
      };

      const fail = (reason: string, permanent = false) => {
        this.lastError = reason;
        if (permanent) this.permanentFailure = true;
        this.teardown();
        this.setState('failed');
        rejectOnce(new Error(reason));
      };

      const timeoutMs = this.opts.connectTimeoutMs ?? DEFAULT_CONNECT_TIMEOUT_MS;
      this.connectTimer = setTimeout(() => {
        if (this.state === 'connecting') fail(`p2p connect timed out after ${timeoutMs}ms`);
      }, timeoutMs);

      let ws: WebSocket;
      try {
        ws = new WebSocket(signalUrl);
      } catch (err) {
        return fail(`signalling socket failed: ${err instanceof Error ? err.message : err}`);
      }
      this.ws = ws;
      let sid = '';

      ws.onmessage = (event) => {
        let m: { t?: string; sid?: string; sdp?: string; sig?: string; candidate?: string; mid?: string; error?: string };
        try { m = JSON.parse(String(event.data)); } catch { return; }

        if (m.t === 'session' && m.sid) {
          sid = m.sid;
          try {
            const pc = new lib.PeerConnection(`codiby-c-${sid.slice(0, 8)}`, { iceServers: iceStrings(iceServers) });
            this.pc = pc;
            // Register all callbacks before createDataChannel starts ICE gathering.
            pc.onLocalDescription((sdp, type) => {
              if (type !== 'offer' || this.state !== 'connecting') return;
              const fp = sdpFingerprint(sdp);
              if (!fp) return fail('local SDP missing DTLS fingerprint');
              const sig = signMessage(this.opts.privateKeyPem, rtcMessage(this.opts.hostId, sid, fp));
              if (ws.readyState === WebSocket.OPEN) {
                ws.send(JSON.stringify({ t: 'offer', sdp, sig }));
              }
            });
            pc.onLocalCandidate((candidate, mid) => {
              if (ws.readyState === WebSocket.OPEN) {
                ws.send(JSON.stringify({ t: 'candidate', candidate, mid }));
              }
            });
            pc.onStateChange((state) => {
              if (state === 'failed' || state === 'closed' || state === 'disconnected') {
                if (this.state === 'connecting') fail(`peer connection ${state}`);
                else this.close();
              }
            });

            const dc = pc.createDataChannel('codiby');
            this.dc = dc;
            const channel = new DirectChannel((text) => dc.sendMessage(text));

            const onOpen = () => {
              if (this.state !== 'connecting') return;
              if (this.connectTimer) { clearTimeout(this.connectTimer); this.connectTimer = null; }
              this.channel = channel;
              this.setState('direct');
              this.startKeepalives(channel);
              resolveOnce(channel);
            };
            dc.onOpen(onOpen);
            if (dc.isOpen()) onOpen();
            dc.onMessage((msg) => channel.receive(msg));
            dc.onClosed(() => {
              if (this.state === 'connecting') fail('data channel closed before open');
              else this.close();
            });
            dc.onError((err) => {
              if (this.state === 'connecting') fail(`data channel error: ${err}`);
              else this.close();
            });
          } catch (err) {
            fail(`webrtc init failed: ${err instanceof Error ? err.message : err}`);
          }
          return;
        }

        if (m.t === 'answer' && m.sdp && m.sig) {
          const fp = sdpFingerprint(m.sdp);
          if (!fp || !verifyMessage(this.opts.hostPublicKey, rtcMessage(this.opts.hostId, sid, fp), m.sig)) {
            return fail('host signature verification failed', true);
          }
          try {
            this.pc?.setRemoteDescription(m.sdp, 'answer' as never);
          } catch (err) {
            fail(`bad answer SDP: ${err instanceof Error ? err.message : err}`);
          }
          return;
        }

        if (m.t === 'candidate' && m.candidate) {
          try { this.pc?.addRemoteCandidate(m.candidate, m.mid ?? '0'); } catch {}
          return;
        }

        if (m.t === 'error') {
          const reason = m.error || 'host refused p2p';
          const permanent = /not trusted|unavailable/i.test(reason);
          fail(reason, permanent);
          return;
        }

        if (m.t === 'close') {
          if (this.state === 'connecting') fail('closed by host');
          else this.close();
        }
      };

      ws.onerror = () => {
        if (this.state === 'connecting') fail('signalling websocket error');
      };
      ws.onclose = (ev) => {
        if (this.state === 'connecting') {
          fail(ev.reason || `signalling closed (${ev.code})`);
        } else {
          this.close();
        }
      };
    });
  }

  private failAndThrow(reason: string): Promise<never> {
    this.lastError = reason;
    this.teardown();
    this.setState('failed');
    return Promise.reject(new Error(reason));
  }

  private startKeepalives(channel: DirectChannel): void {
    // Keep the signalling WS alive through reverse proxies (Cloudflare/Traefik):
    // closing `hub-rtc` makes the hub emit `rtc.close` to the host.
    this.signalPingTimer = setInterval(() => {
      if (this.ws?.readyState === WebSocket.OPEN) {
        try { this.ws.send(JSON.stringify({ t: 'ping' })); } catch {}
      }
    }, SIGNAL_PING_MS);
    this.signalPingTimer.unref?.();

    const keepaliveMs = this.opts.keepaliveMs ?? DEFAULT_KEEPALIVE_MS;
    if (keepaliveMs <= 0) return;
    this.keepaliveTimer = setInterval(() => {
      if (this.state !== 'direct' || channel.closed) return;
      Promise.race([
        channel.request({ method: 'GET', path: '/health', query: '', headers: {} }),
        new Promise<never>((_, rej) => setTimeout(() => rej(new Error('keepalive timeout')), KEEPALIVE_TIMEOUT_MS)),
      ]).catch(() => this.close());
    }, keepaliveMs);
    this.keepaliveTimer.unref?.();
  }

  close(): void {
    if (this.state === 'closed' || this.state === 'failed') return;
    this.teardown();
    this.setState('closed');
  }

  private teardown(): void {
    if (this.connectTimer) { clearTimeout(this.connectTimer); this.connectTimer = null; }
    if (this.keepaliveTimer) { clearInterval(this.keepaliveTimer); this.keepaliveTimer = null; }
    if (this.signalPingTimer) { clearInterval(this.signalPingTimer); this.signalPingTimer = null; }
    this.channel?.close();
    this.channel = null;
    try { this.dc?.close(); } catch {}
    this.dc = null;
    try { this.pc?.close(); } catch {}
    this.pc = null;
    try { this.ws?.close(); } catch {}
    this.ws = null;
  }
}

// ---------------------------------------------------------------------------
// Pool for long-lived bridge remotes (`network/hub-remotes.ts`)
// ---------------------------------------------------------------------------

interface PoolSlot {
  conn: DirectConnection | null;
  attempts: number;
  nextRetryAt: number;
  loggedRefusal: boolean;
}

const TRANSIENT_BACKOFF_MS = [5_000, 15_000, 30_000, 60_000];
const PERMANENT_BACKOFF_MS = 5 * 60_000;

export class P2PClientPool {
  private slots = new Map<string, PoolSlot>();

  /** Live open DirectChannel for `hostId`, or null when traffic should use the hub. */
  get(hostId: string): DirectChannel | null {
    const conn = this.slots.get(hostId)?.conn;
    return conn && conn.state === 'direct' && conn.channel && !conn.channel.closed ? conn.channel : null;
  }

  /** Starts a background P2P upgrade to `hostId` if not already active or in backoff. */
  ensure(opts: {
    hubUrl: string;
    token: string;
    hostId: string;
    hostName?: string;
    hostPublicKey: string;
    privateKeyPem: string;
  }): void {
    if (process.env.CODIBY_P2P === '0') return;
    let slot = this.slots.get(opts.hostId);
    if (!slot) {
      slot = { conn: null, attempts: 0, nextRetryAt: 0, loggedRefusal: false };
      this.slots.set(opts.hostId, slot);
    }
    if (slot.conn && (slot.conn.state === 'connecting' || slot.conn.state === 'direct')) return;
    if (Date.now() < slot.nextRetryAt) return;

    const label = opts.hostName ?? opts.hostId;
    const conn = new DirectConnection({
      hubUrl: opts.hubUrl,
      token: opts.token,
      hostId: opts.hostId,
      hostPublicKey: opts.hostPublicKey,
      privateKeyPem: opts.privateKeyPem,
      onStateChange: (c) => {
        if (slot!.conn !== c) return;
        if (c.state === 'direct') {
          slot!.attempts = 0;
          slot!.nextRetryAt = 0;
          slot!.loggedRefusal = false;
          log(`[p2p-client] upgraded ${label} to direct P2P`);
        } else if (c.state === 'closed') {
          log(`[p2p-client] direct P2P to ${label} closed; falling back to hub`);
          slot!.nextRetryAt = Date.now() + TRANSIENT_BACKOFF_MS[0]!;
        } else if (c.state === 'failed') {
          if (c.permanentFailure) {
            slot!.nextRetryAt = Date.now() + PERMANENT_BACKOFF_MS;
            if (!slot!.loggedRefusal) {
              slot!.loggedRefusal = true;
              log(`[p2p-client] staying on hub for ${label}: ${c.lastError}`);
            }
          } else {
            const delay = TRANSIENT_BACKOFF_MS[Math.min(slot!.attempts++, TRANSIENT_BACKOFF_MS.length - 1)]!;
            slot!.nextRetryAt = Date.now() + delay;
            log(`[p2p-client] P2P to ${label} unavailable (${c.lastError}); staying on hub, retry in ${delay / 1000}s`);
          }
        }
      },
    });
    slot.conn = conn;
    void conn.connect().catch(() => {});
  }

  /** Clears backoff when a host transitions to online so P2P retries promptly. */
  resetBackoff(hostId: string): void {
    const slot = this.slots.get(hostId);
    if (!slot) return;
    slot.attempts = 0;
    slot.nextRetryAt = 0;
  }

  close(hostId: string): void {
    const slot = this.slots.get(hostId);
    if (!slot) return;
    slot.conn?.close();
    this.slots.delete(hostId);
  }

  closeAll(): void {
    for (const hostId of [...this.slots.keys()]) this.close(hostId);
  }
}
