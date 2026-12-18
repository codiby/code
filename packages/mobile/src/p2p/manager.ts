/**
 * Direct WebRTC channels from this phone to its hosts (docs/hub.md, "P2P").
 *
 * The hub only introduces the two ends (`WS /hosts/:id/rtc`) and hands out
 * ICE servers; ICE then tries the same network, STUN, and the hub's TURN, in
 * that order. The phone signs its DTLS fingerprint with its device key and
 * checks the host's signature with the host key the hub listed, so the hub
 * cannot sit in the middle. While a channel is up, requests and the `/ws`
 * socket for that host go over it (registry below); otherwise, or if it
 * fails, they keep going through the hub.
 */

import { ed25519 } from '@noble/curves/ed25519.js';
import { RTCIceCandidate, RTCPeerConnection, RTCSessionDescription } from 'react-native-webrtc';

import { fromBase64url, base64url, hostBaseUrl, type HubConfig } from '../config/hub';
import type { ServerEntry } from '../config/servers';
import { DirectChannel } from './channel';
import { rtcMessage, sdpFingerprint } from './codec';

export type DirectState = 'connecting' | 'direct' | 'failed' | 'closed';

const CONNECT_TIMEOUT_MS = 15_000;
/** How often an open channel proves it still carries traffic, and how long it gets to answer. */
const KEEPALIVE_MS = 10_000;
const KEEPALIVE_TIMEOUT_MS = 4_000;

function utf8(text: string): Uint8Array {
  const escaped = unescape(encodeURIComponent(text));
  const out = new Uint8Array(escaped.length);
  for (let i = 0; i < escaped.length; i++) {
    out[i] = escaped.charCodeAt(i);
  }
  return out;
}

export class DirectConnection {
  state: DirectState = 'connecting';
  channel: DirectChannel | null = null;
  private ws: WebSocket | null = null;
  private pc: RTCPeerConnection | null = null;
  private timer: ReturnType<typeof setTimeout> | null = null;
  private keepalive: ReturnType<typeof setInterval> | null = null;

  constructor(
    readonly hostId: string,
    private readonly onChange: (c: DirectConnection) => void,
  ) {}

  private set(state: DirectState): void {
    if (this.state === state) {
      return;
    }
    this.state = state;
    this.onChange(this);
  }

  async connect(hub: HubConfig, server: ServerEntry): Promise<void> {
    const hostKey = server.publicKey;
    if (!hub.secretKey || !hostKey) {
      return this.fail();
    }
    let iceServers: { urls: string | string[]; username?: string; credential?: string }[] = [];
    try {
      const res = await fetch(`${hub.url}/hub/ice`, { headers: { Authorization: `Bearer ${hub.token}` } });
      iceServers = ((await res.json()) as { iceServers: typeof iceServers }).iceServers;
    } catch {
      return this.fail();
    }
    this.timer = setTimeout(() => this.state === 'connecting' && this.fail(), CONNECT_TIMEOUT_MS);
    const ws = new WebSocket(`${hub.url.replace(/^http/, 'ws')}/hosts/${encodeURIComponent(this.hostId)}/rtc?t=${encodeURIComponent(hub.token)}`);
    this.ws = ws;
    let sid = '';
    ws.onmessage = async event => {
      let m: { t: string; sid?: string; sdp?: string; sig?: string; candidate?: string; mid?: string; error?: string };
      try {
        m = JSON.parse(String(event.data));
      } catch {
        return;
      }
      try {
        if (m.t === 'session' && m.sid) {
          sid = m.sid;
          await this.offer(ws, sid, iceServers, hub);
        } else if (m.t === 'answer' && m.sdp && m.sig) {
          const fp = sdpFingerprint(m.sdp);
          const ok = fp !== null && ed25519.verify(fromBase64url(m.sig), utf8(rtcMessage(this.hostId, sid, fp)), fromBase64url(hostKey));
          if (!ok) {
            // Not signed by the host the hub listed: someone is in the middle.
            return this.fail();
          }
          await this.pc?.setRemoteDescription(new RTCSessionDescription({ type: 'answer', sdp: m.sdp }));
        } else if (m.t === 'candidate' && m.candidate) {
          await this.pc?.addIceCandidate(new RTCIceCandidate({ candidate: m.candidate.replace(/^a=/, ''), sdpMid: m.mid ?? '0' }));
        } else if (m.t === 'error' || m.t === 'close') {
          this.fail();
        }
      } catch {
        this.fail();
      }
    };
    ws.onclose = () => this.close();
  }

  private async offer(ws: WebSocket, sid: string, iceServers: unknown[], hub: HubConfig): Promise<void> {
    const pc = new RTCPeerConnection({ iceServers: iceServers as never });
    this.pc = pc;
    const dc = pc.createDataChannel('codiby');
    const channel = new DirectChannel(text => dc.send(text));
    (pc as unknown as { addEventListener: (e: string, f: (ev: { candidate: { candidate: string; sdpMid: string | null } | null }) => void) => void })
      .addEventListener('icecandidate', ev => {
        if (ev.candidate) {
          ws.send(JSON.stringify({ t: 'candidate', candidate: ev.candidate.candidate, mid: ev.candidate.sdpMid ?? '0' }));
        }
      });
    // 'disconnected' too: after a network change (wifi → cellular) the old
    // path is gone, and waiting for 'failed' leaves the app writing into it
    // for half a minute. The hub carries everything meanwhile.
    const onState = () => {
      const p = pc as unknown as { connectionState: string; iceConnectionState: string };
      if (['failed', 'closed', 'disconnected'].includes(p.connectionState) || ['failed', 'closed', 'disconnected'].includes(p.iceConnectionState)) {
        this.close();
      }
    };
    (pc as unknown as { addEventListener: (e: string, f: () => void) => void }).addEventListener('connectionstatechange', onState);
    (pc as unknown as { addEventListener: (e: string, f: () => void) => void }).addEventListener('iceconnectionstatechange', onState);
    const ch = dc as unknown as { addEventListener: (e: string, f: (ev: { data: unknown }) => void) => void };
    ch.addEventListener('open', () => {
      if (this.timer) {
        clearTimeout(this.timer);
      }
      this.channel = channel;
      this.set('direct');
      this.startKeepalive(channel);
    });
    ch.addEventListener('message', ev => channel.receive(String(ev.data)));
    ch.addEventListener('close', () => this.close());

    const offer = await pc.createOffer({});
    await pc.setLocalDescription(offer);
    const sdp = offer.sdp ?? '';
    const fp = sdpFingerprint(sdp);
    if (!fp) {
      return this.fail();
    }
    const sig = base64url(ed25519.sign(utf8(rtcMessage(this.hostId, sid, fp)), fromBase64url(hub.secretKey)));
    ws.send(JSON.stringify({ t: 'offer', sdp, sig }));
  }

  /** A channel that stops answering is closed, so requests and the socket go back to the hub. */
  private startKeepalive(channel: DirectChannel): void {
    this.keepalive = setInterval(() => {
      Promise.race([
        channel.request('GET', '/health', {}),
        new Promise<never>((_, reject) => setTimeout(() => reject(new Error('keepalive timeout')), KEEPALIVE_TIMEOUT_MS)),
      ]).catch(() => this.close());
    }, KEEPALIVE_MS);
  }

  private fail(): void {
    this.teardown();
    this.set('failed');
  }

  close(): void {
    if (this.state === 'closed' || this.state === 'failed') {
      return;
    }
    this.teardown();
    this.set('closed');
  }

  private teardown(): void {
    if (this.timer) {
      clearTimeout(this.timer);
    }
    if (this.keepalive) {
      clearInterval(this.keepalive);
      this.keepalive = null;
    }
    this.channel?.close();
    this.channel = null;
    try {
      this.pc?.close();
    } catch {
      // Already closed.
    }
    this.pc = null;
    try {
      this.ws?.close();
    } catch {
      // Already closed.
    }
    this.ws = null;
  }
}

// ---------------------------------------------------------------------------
// Registry: which hosts have a channel, and the transport for a base URL
// ---------------------------------------------------------------------------

const connections = new Map<string, DirectConnection>();
const listeners = new Set<() => void>();

export function onDirectChange(fn: () => void): () => void {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

function notify(): void {
  for (const fn of listeners) {
    fn();
  }
}

export function directState(hostId: string): DirectState | null {
  return connections.get(hostId)?.state ?? null;
}

/** Tries a channel to `server` unless one is up or being set up. */
export function ensureDirect(hub: HubConfig, server: ServerEntry): void {
  const current = connections.get(server.id);
  if (current && (current.state === 'connecting' || current.state === 'direct')) {
    return;
  }
  const conn = new DirectConnection(server.id, () => notify());
  // A failed attempt stays in the map (state 'failed') until retried or closed.
  connections.set(server.id, conn);
  notify();
  conn.connect(hub, server).catch(() => conn.close());
}

export function closeDirect(hostId: string): void {
  const conn = connections.get(hostId);
  if (!conn) {
    return;
  }
  conn.close();
  connections.delete(hostId);
  notify();
}

export function closeAllDirect(): void {
  for (const id of [...connections.keys()]) {
    closeDirect(id);
  }
}

/** Base URLs `<hub>/hosts/<id>/api` → host id, for the request layer. */
let hubUrl = '';
export function setDirectHub(url: string): void {
  hubUrl = url;
}

/** The live channel for a host's base URL, if any. */
export function directFor(baseUrl: string): DirectChannel | null {
  if (!hubUrl || !baseUrl.startsWith(`${hubUrl}/hosts/`)) {
    return null;
  }
  const id = decodeURIComponent(baseUrl.slice(hubUrl.length + '/hosts/'.length).split('/')[0] ?? '');
  const conn = connections.get(id);
  return conn?.state === 'direct' && conn.channel && !conn.channel.closed ? conn.channel : null;
}

export { hostBaseUrl };

/** Close the channel behind a host's base URL (it failed a request). */
export function closeDirectFor(baseUrl: string): void {
  if (!hubUrl || !baseUrl.startsWith(`${hubUrl}/hosts/`)) {
    return;
  }
  closeDirect(decodeURIComponent(baseUrl.slice(hubUrl.length + '/hosts/'.length).split('/')[0] ?? ''));
}
