/**
 * Direct device ↔ host channels over WebRTC (docs/hub.md, "P2P"). The hub
 * only relays the signalling (`rtc.*` frames on the host's link); the data
 * channel then carries the same frames as the link and is served by the same
 * FrameServer, under the same permissions.
 *
 * Neither side trusts the hub with the connection: the device signs its DTLS
 * fingerprint with its key (checked here against the devices this host
 * trusts) and the host signs its own with the host key, so a hub in the
 * middle cannot swap either end.
 *
 * Uses node-datachannel (libdatachannel); when it cannot load (no prebuilt
 * binary next to the bundle) the host answers `rtc.error` and the device
 * stays on the hub.
 */

import { loadNodeConfig, loadOrCreateHostKey } from '../config/node';
import { log, logError } from '../lib/logger';
import { verifyMessage, signMessage } from './keys';
import { ChannelDecoder, encodeForChannel, rtcMessage, sdpFingerprint } from './dc-codec';
import { decodeFrame, encodeFrame, type Frame, type FrameOf } from './protocol';
import { FrameServer, type LinkedBridge } from './serve';

export type Ndc = typeof import('node-datachannel');
let ndc: Ndc | null | undefined;

export async function loadNdc(): Promise<Ndc | null> {
  if (ndc !== undefined) return ndc;
  try {
    const mod = await import('node-datachannel');
    ndc = ((mod as unknown as { default?: Ndc }).default ?? mod) as Ndc;
    process.on('exit', () => { try { ndc?.cleanup(); } catch {} });
  } catch (err) {
    logError(`[p2p] node-datachannel unavailable: ${err instanceof Error ? err.message : err}`);
    ndc = null;
  }
  return ndc;
}

/** node-datachannel's ICE server strings: `stun:host:port`, `turn:user:pass@host:port`. */
export function iceStrings(ice: FrameOf<'rtc.offer'>['ice']): string[] {
  const out: string[] = [];
  for (const s of ice ?? [{ urls: 'stun:stun.l.google.com:19302' }]) {
    for (const url of Array.isArray(s.urls) ? s.urls : [s.urls]) {
      const m = url.match(/^(stun|turns?):(.+)$/);
      if (!m) continue;
      if (m[1] === 'stun' || !s.username) out.push(url);
      else out.push(`${m[1]}:${encodeURIComponent(s.username)}:${encodeURIComponent(s.credential ?? '')}@${m[2]}`);
    }
  }
  return out;
}

interface Peer {
  pc: InstanceType<Ndc['PeerConnection']>;
  server: FrameServer | null;
  open: boolean;
}

export class P2PHost {
  private peers = new Map<string, Peer>();

  constructor(
    private readonly bridge: LinkedBridge,
    /** Sends a signalling frame to the hub. */
    private readonly signal: (frame: Frame) => void,
  ) {}

  get count(): number {
    return this.peers.size;
  }

  async handle(frame: Frame): Promise<void> {
    switch (frame.t) {
      case 'rtc.offer':
        return this.offer(frame);
      case 'rtc.candidate': {
        const peer = this.peers.get(frame.sid);
        try { peer?.pc.addRemoteCandidate(frame.candidate, frame.mid); } catch {}
        return;
      }
      case 'rtc.close':
        return this.close(frame.sid);
      default:
        return;
    }
  }

  private fail(sid: string, error: string): void {
    this.signal({ t: 'rtc.error', sid, error });
    this.close(sid);
  }

  private async offer(f: FrameOf<'rtc.offer'>): Promise<void> {
    const config = loadNodeConfig();
    if (!config.hub) return this.fail(f.sid, 'not linked');
    const device = config.trustedDevices.find((d) => d.id === f.deviceId);
    const fingerprint = sdpFingerprint(f.sdp);
    if (!device || !fingerprint || !verifyMessage(device.publicKey, rtcMessage(config.hub.hostId, f.sid, fingerprint), f.sig)) {
      log(`[p2p] refused an offer: ${device ? 'bad signature' : 'device not trusted by this host'}`);
      return this.fail(f.sid, device ? 'bad signature' : 'device not trusted by this host');
    }
    const lib = await loadNdc();
    if (!lib) return this.fail(f.sid, 'p2p unavailable on this host');

    const pc = new lib.PeerConnection(`codiby-${f.sid.slice(0, 8)}`, { iceServers: iceStrings(f.ice) });
    const peer: Peer = { pc, server: null, open: false };
    this.peers.set(f.sid, peer);
    const hostId = config.hub.hostId;
    pc.onLocalDescription((sdp, type) => {
      if (type !== 'answer') return;
      const fp = sdpFingerprint(sdp) ?? '';
      this.signal({ t: 'rtc.answer', sid: f.sid, sdp, sig: signMessage(loadOrCreateHostKey().privateKeyPem, rtcMessage(hostId, f.sid, fp)) });
    });
    pc.onLocalCandidate((candidate, mid) => this.signal({ t: 'rtc.candidate', sid: f.sid, candidate, mid }));
    pc.onStateChange((state) => {
      if (state === 'failed' || state === 'closed') this.close(f.sid);
    });
    pc.onDataChannel((dc) => {
      const decoder = new ChannelDecoder();
      peer.server = new FrameServer(this.bridge, {
        send: (frame) => {
          if (!peer.open) return;
          for (const msg of encodeForChannel(encodeFrame(frame))) dc.sendMessage(msg);
        },
        permissions: () => loadNodeConfig().permissions,
        isOpen: () => peer.open,
        via: 'p2p',
      });
      dc.onOpen(() => { peer.open = true; log(`[p2p] direct channel open for ${device.name}`); });
      if (dc.isOpen()) peer.open = true;
      dc.onClosed(() => this.close(f.sid));
      dc.onMessage((msg) => {
        const text = typeof msg === 'string' ? msg : Buffer.from(msg as ArrayBuffer).toString('utf8');
        const whole = decoder.push(text);
        if (whole === null) return;
        let frame: Frame;
        try { frame = decodeFrame(whole); } catch { return; }
        void peer.server!.handle(frame).catch((err) => logError(`[p2p] ${frame.t} failed: ${err}`));
      });
    });
    try {
      pc.setRemoteDescription(f.sdp, 'offer' as never);
    } catch (err) {
      this.fail(f.sid, `bad offer: ${err instanceof Error ? err.message : err}`);
    }
  }

  close(sid: string): void {
    const peer = this.peers.get(sid);
    if (!peer) return;
    this.peers.delete(sid);
    peer.open = false;
    peer.server?.close('direct channel closed');
    try { peer.pc.close(); } catch {}
  }

  closeAll(): void {
    for (const sid of [...this.peers.keys()]) this.close(sid);
  }
}
