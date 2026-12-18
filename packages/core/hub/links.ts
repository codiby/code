/**
 * The hub's side of the host links (docs/hub.md, "Host ↔ hub link"):
 * authenticates each host's `WS /hub/link`, keeps one live link per host, and
 * carries the devices' proxied requests (`/hosts/:id/api/*`) and WebSockets
 * (`/hosts/:id/ws`) over it.
 */

import { randomUUID } from 'crypto';
import { randomToken } from '../link/keys';
import {
  CHUNK_BYTES, CreditReceiver, CreditSender, OFFLINE_AFTER_MS, PING_INTERVAL_MS, PROTOCOL_VERSION, WsReassembler,
  decodeFrame, encodeFrame, verifyAuth, wsDataFrames, type Frame, type FrameOf,
} from '../link/protocol';
import { log } from '../lib/logger';
import { hostEvent, publish } from './events';
import { deliverQueue, requeueInterrupted } from './queue';
import { audit, enrollHostDesktop, hostPublicKey, recordHello, setHostPermissions, setHostStatus } from './store';

/** What the link needs of a WebSocket (Bun's ServerWebSocket, or a test double). */
export interface LinkSocket {
  send(data: string): unknown;
  close(code?: number, reason?: string): void;
}

/** A device's WebSocket proxied to a host (`/hosts/:id/ws`). */
export interface DeviceSocket {
  send(data: string | Uint8Array): unknown;
  close(code?: number, reason?: string): void;
}

/** A device's signalling socket for one direct channel (`WS /hosts/:id/rtc`). */
export interface RtcSocket {
  send(data: string): unknown;
  close(code?: number, reason?: string): void;
}

/** Largest request body a device may send through the link in phase 1 (one frame). */
export const MAX_REQUEST_BODY = CHUNK_BYTES;
const RESPONSE_HEADERS_TIMEOUT_MS = 120_000;

interface PendingRequest {
  resolve(res: Response): void;
  controller?: ReadableStreamDefaultController<Uint8Array>;
  timer: ReturnType<typeof setTimeout>;
}

interface Channel {
  device: DeviceSocket;
  /** Device → host, paced by the host's credit. */
  toHost: CreditSender<FrameOf<'ws.data'>>;
  /** Host → device: what we hand back as credit. */
  fromHost: CreditReceiver;
}

/** One authenticated host's link. */
export class HostLink {
  private pending = new Map<string, PendingRequest>();
  private channels = new Map<string, Channel>();
  private reassembler = new WsReassembler();
  private rtc = new Map<string, RtcSocket>();
  lastPong = Date.now();

  constructor(readonly hostId: string, private readonly socket: LinkSocket) {}

  send(frame: Frame): void {
    this.socket.send(encodeFrame(frame));
  }

  close(code = 1000, reason = ''): void {
    this.socket.close(code, reason);
  }

  /** Runs a device's request on the host and answers with its streamed response. */
  request(input: { method: string; path: string; query: string; headers: Record<string, string>; body?: Uint8Array }): Promise<Response> {
    if (input.body && input.body.length > MAX_REQUEST_BODY) {
      return Promise.resolve(Response.json({ error: 'Request body too large for the hub link' }, { status: 413 }));
    }
    const id = randomUUID();
    return new Promise<Response>((resolve) => {
      const timer = setTimeout(() => {
        this.pending.delete(id);
        resolve(Response.json({ error: 'The host did not answer' }, { status: 504 }));
      }, RESPONSE_HEADERS_TIMEOUT_MS);
      this.pending.set(id, { resolve, timer });
      this.send({
        t: 'http.request', id, method: input.method, path: input.path, query: input.query, headers: input.headers,
        ...(input.body && input.body.length ? { body: Buffer.from(input.body).toString('base64') } : {}),
      });
    });
  }

  /** Opens a channel to the host's `path` WebSocket for a device's socket. */
  openChannel(device: DeviceSocket, path: string, query: string): string {
    const ch = randomUUID();
    this.channels.set(ch, {
      device,
      toHost: new CreditSender((frame) => this.send(frame)),
      fromHost: new CreditReceiver(),
    });
    this.send({ t: 'ws.open', ch, path, query });
    return ch;
  }

  /** A device's message on `ch`, sent on when the host has room for it. */
  deviceData(ch: string, data: string | Uint8Array): void {
    const channel = this.channels.get(ch);
    if (!channel) return;
    for (const { frame, bytes } of wsDataFrames(ch, data)) channel.toHost.send(frame, bytes);
  }

  deviceClosed(ch: string, code?: number): void {
    if (!this.channels.delete(ch)) return;
    this.reassembler.forget(ch);
    this.send({ t: 'ws.close', ch, ...(code ? { code } : {}) });
  }

  /** A device starts negotiating a direct channel; frames for `sid` go to `socket`. */
  rtcOpen(sid: string, socket: RtcSocket): void {
    this.rtc.set(sid, socket);
  }

  rtcClosed(sid: string): void {
    if (this.rtc.delete(sid)) this.send({ t: 'rtc.close', sid });
  }

  /** Frames from the host once it is authenticated. */
  handle(frame: Frame): void {
    switch (frame.t) {
      case 'http.response': {
        const p = this.pending.get(frame.id);
        if (!p) return;
        clearTimeout(p.timer);
        const id = frame.id;
        const body = new ReadableStream<Uint8Array>({
          start: (controller) => { p.controller = controller; },
          // The device went away: drop the request and tell the host to stop.
          cancel: () => {
            if (this.pending.delete(id)) this.send({ t: 'http.cancel', id });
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
          // The stream was closed under us (the device left): stop the host.
          this.pending.delete(frame.id);
          this.send({ t: 'http.cancel', id: frame.id });
          return;
        }
        if (frame.end) this.pending.delete(frame.id);
        return;
      }
      case 'ws.data': {
        const channel = this.channels.get(frame.ch);
        if (!channel) return;
        const message = this.reassembler.push(frame);
        const raw = frame.b64 ? Buffer.byteLength(frame.data, 'base64') : Buffer.byteLength(frame.data);
        if (message !== null) channel.device.send(message);
        const grant = channel.fromHost.consume(raw);
        if (grant) this.send({ t: 'credit', ch: frame.ch, bytes: grant });
        return;
      }
      case 'ws.close': {
        const channel = this.channels.get(frame.ch);
        if (!channel) return;
        this.channels.delete(frame.ch);
        this.reassembler.forget(frame.ch);
        channel.device.close(frame.code && frame.code >= 3000 ? frame.code : 1000, frame.reason ?? '');
        return;
      }
      case 'credit':
        this.channels.get(frame.ch)?.toHost.grant(frame.bytes);
        return;
      case 'pong':
        this.lastPong = Date.now();
        return;
      case 'rtc.answer':
      case 'rtc.candidate':
      case 'rtc.error':
      case 'rtc.close': {
        const socket = this.rtc.get(frame.sid);
        if (!socket) return;
        const { sid: _sid, ...rest } = frame;
        socket.send(JSON.stringify({ ...rest, t: frame.t.slice(4) }));
        if (frame.t === 'rtc.close' || frame.t === 'rtc.error') {
          this.rtc.delete(frame.sid);
          if (frame.t === 'rtc.close') socket.close(1000, 'closed by host');
        }
        return;
      }
      case 'permissions':
        setHostPermissions(this.hostId, frame.permissions);
        publish('host.status', this.hostId, { permissions: frame.permissions });
        return;
      case 'event':
        hostEvent(this.hostId, frame.event, frame.data);
        return;
      case 'device.request': {
        // The host's own desktop app: reaches the other hosts as a device.
        const { device, token } = enrollHostDesktop(this.hostId, frame.name);
        audit(`host:${this.hostId}`, 'device.desktop', this.hostId, { deviceId: device.id });
        this.send({ t: 'device.issued', token, deviceId: device.id });
        return;
      }
      default:
        return;
    }
  }

  /** The link dropped: pending requests fail and device sockets close. */
  teardown(): void {
    for (const [id, p] of this.pending) {
      clearTimeout(p.timer);
      if (p.controller) { try { p.controller.error(new Error('host disconnected')); } catch {} }
      else p.resolve(Response.json({ error: 'Host disconnected', offline: true }, { status: 503 }));
      this.pending.delete(id);
    }
    for (const [ch, channel] of this.channels) {
      this.channels.delete(ch);
      channel.device.close(4503, 'host offline');
    }
    for (const [sid, socket] of this.rtc) {
      this.rtc.delete(sid);
      socket.close(4503, 'host offline');
    }
  }
}

// ---------------------------------------------------------------------------
// Registry and the link socket's state machine
// ---------------------------------------------------------------------------

const links = new Map<string, HostLink>();

export const getLink = (hostId: string): HostLink | undefined => links.get(hostId);
export const onlineHostIds = (): string[] => [...links.keys()];

/** Per-socket state of `WS /hub/link`, kept in the socket's `data`. */
export interface LinkSocketState {
  type: 'hub-link';
  nonce: string;
  stage: 'auth' | 'hello' | 'ready' | 'closed';
  hostId?: string;
  link?: HostLink;
}

export function newLinkState(): LinkSocketState {
  return { type: 'hub-link', nonce: randomToken(), stage: 'auth' };
}

export function linkOpened(socket: LinkSocket, state: LinkSocketState): void {
  socket.send(encodeFrame({ t: 'challenge', nonce: state.nonce }));
}

function refuse(socket: LinkSocket, state: LinkSocketState, error: string, code = 4401): void {
  state.stage = 'closed';
  try { socket.send(encodeFrame({ t: 'error', error })); } catch {}
  socket.close(code, error);
}

export function linkMessage(socket: LinkSocket, state: LinkSocketState, raw: string | Buffer): void {
  let frame: Frame;
  try { frame = decodeFrame(typeof raw === 'string' ? raw : new Uint8Array(raw)); } catch (err) {
    return refuse(socket, state, (err as Error).message, 4400);
  }
  if (state.stage === 'auth') {
    if (frame.t !== 'auth') return refuse(socket, state, 'Expected auth');
    const key = hostPublicKey(frame.hostId);
    if (!key) return refuse(socket, state, 'Unknown host');
    const result = verifyAuth(key, state.nonce, frame);
    if (!result.ok) {
      audit(`host:${frame.hostId}`, 'link.refused', frame.hostId, { reason: result.reason });
      return refuse(socket, state, result.reason === 'clock' ? 'Clock out of sync' : 'Bad signature');
    }
    state.hostId = frame.hostId;
    state.stage = 'hello';
    return;
  }
  if (state.stage === 'hello') {
    if (frame.t !== 'hello') return refuse(socket, state, 'Expected hello');
    const hostId = state.hostId!;
    const needsUpdate = frame.protocolVersion < PROTOCOL_VERSION;
    recordHello(hostId, frame, needsUpdate ? 'needs_update' : 'online');
    // A host that reconnects replaces its previous link. The new one goes in
    // first: Bun can run the old socket's close handler inside close(), and
    // while it still found itself current it marked the host offline.
    const previous = links.get(hostId);
    const link = new HostLink(hostId, socket);
    links.set(hostId, link);
    if (previous) { previous.teardown(); previous.close(4409, 'replaced'); }
    state.link = link;
    state.stage = 'ready';
    link.send({ t: 'welcome', hostId, ...(needsUpdate ? { needsUpdate: true } : {}) });
    audit(`host:${hostId}`, 'link.up', hostId, { version: frame.version });
    publish('host.status', hostId, { status: needsUpdate ? 'needs_update' : 'online', version: frame.version });
    log(`[hub] host ${hostId} linked (${frame.version})`);
    // What waited for this host goes out now (not to an outdated one).
    if (!needsUpdate) void deliverQueue(link).catch((err) => log(`[hub] queue delivery to ${hostId} failed: ${err}`));
    return;
  }
  if (state.stage === 'ready') state.link!.handle(frame);
}

export function linkClosed(state: LinkSocketState): void {
  const link = state.link;
  state.stage = 'closed';
  if (!link) return;
  link.teardown();
  // Only the current link takes the host offline, not one it replaced.
  if (links.get(link.hostId) === link) {
    links.delete(link.hostId);
    setHostStatus(link.hostId, 'offline');
    requeueInterrupted(link.hostId);
    publish('host.status', link.hostId, { status: 'offline' });
    audit(`host:${link.hostId}`, 'link.down', link.hostId);
    log(`[hub] host ${link.hostId} offline`);
  }
}

/** Pings every link; one silent for OFFLINE_AFTER_MS is closed (and goes offline). */
export function startLinkHeartbeat(now = () => Date.now()): () => void {
  const timer = setInterval(() => {
    for (const link of links.values()) {
      if (now() - link.lastPong > OFFLINE_AFTER_MS) { link.close(4408, 'no pong'); continue; }
      try { link.send({ t: 'ping', at: now() }); } catch {}
    }
  }, PING_INTERVAL_MS);
  return () => clearInterval(timer);
}
