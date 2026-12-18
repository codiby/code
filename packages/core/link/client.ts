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

import type { HostPermissions } from '../api/scope';
import { log, logError } from '../lib/logger';
import { OFFLINE_AFTER_MS, PROTOCOL_VERSION, decodeFrame, encodeFrame, signAuth, type Frame } from './protocol';
import { currentSessions, onHostEvent } from './events';
import { FrameServer, type LinkedBridge } from './serve';

export type { LinkedBridge } from './serve';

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

export class HubLinkClient {
  private ws: WebSocket | null = null;
  private stopped = false;
  private attempt = 0;
  private retryTimer: ReturnType<typeof setTimeout> | null = null;
  private watchdog: ReturnType<typeof setInterval> | null = null;
  private lastFromHub = 0;
  private readonly server: FrameServer;
  /** Frames other than serving and link control (WebRTC signalling, link/p2p.ts). */
  onSignal: ((frame: Frame) => void) | null = null;
  /** Called once the hub welcomed this link. */
  onWelcome: (() => void) | null = null;
  private offEvents: (() => void) | null = null;
  readonly status: LinkStatus = { connected: false, lastError: null, connectedAt: null };

  constructor(private readonly bridge: LinkedBridge, private options: LinkOptions) {
    this.server = new FrameServer(bridge, {
      send: (frame) => this.send(frame),
      permissions: () => this.options.permissions,
      isOpen: () => this.status.connected,
      via: 'hub',
    });
  }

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
    this.server.close('hub link closed');
    this.status.connected = false;
  }

  /** New permissions take effect at once and are reported to the hub. */
  setPermissions(permissions: HostPermissions): void {
    this.options = { ...this.options, permissions };
    this.send({ t: 'permissions', permissions });
  }

  send(frame: Frame): void {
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
      this.server.close('hub link closed');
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
        this.onWelcome?.();
        return;
      case 'error':
        this.status.lastError = frame.error;
        logError(`[hub-link] hub refused the link: ${frame.error}`);
        return;
      case 'ping':
        this.send({ t: 'pong', at: frame.at });
        return;
      default:
        if (await this.server.handle(frame)) return;
        this.onSignal?.(frame);
        return;
    }
  }

}
