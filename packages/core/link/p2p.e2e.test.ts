/**
 * Phase 5 of docs/hub.md: a device negotiates a direct WebRTC channel through
 * the hub's signalling, then uses the host's API over it (no hub in the data
 * path). The "device" here is node-datachannel in the test process.
 */

import { afterAll, beforeAll, describe, expect, test } from 'bun:test';
import { readFileSync } from 'fs';
import { join } from 'path';
import ndc from 'node-datachannel';
import { startTestBridge, type TestBridge } from '../api/test-bridge';
import { ChannelDecoder, encodeForChannel, rtcMessage, sdpFingerprint } from './dc-codec';
import { generateKeyPair, signMessage, verifyMessage } from './keys';
import { decodeFrame, encodeFrame, type Frame } from './protocol';

let hub: TestBridge;
let host: TestBridge;
let hostId = '';
let hostKey = '';
const phone = generateKeyPair();
let token = '';

const localCode = async (kind: string) => ((await (await fetch(`${hub.base}/hub/local/codes`, { method: 'POST', body: JSON.stringify({ kind }), headers: { 'content-type': 'application/json' } })).json()) as { code: string }).code;

interface Direct {
  send(frame: Frame): void;
  next(match: (f: Frame) => boolean, ms?: number): Promise<Frame>;
  hostSigned: boolean;
  close(): void;
}

/** Negotiate through the hub as the phone; resolves when the data channel is open. */
async function connectDirect(key = phone): Promise<Direct> {
  const ws = new WebSocket(`${hub.base.replace('http', 'ws')}/hosts/${hostId}/rtc?t=${token}`);
  const frames: Frame[] = [];
  const waiters: { match: (f: Frame) => boolean; resolve: (f: Frame) => void }[] = [];
  const decoder = new ChannelDecoder();
  const errors: string[] = [];
  let hostSigned = false;
  let pc: InstanceType<typeof ndc.PeerConnection> | null = null;
  let dc: ReturnType<InstanceType<typeof ndc.PeerConnection>['createDataChannel']> | null = null;
  let sid = '';
  let failOpen: (e: Error) => void = () => {};
  const opened = new Promise<void>((resolve, reject) => {
    failOpen = reject;
    ws.onmessage = (e) => {
      const m = JSON.parse(String(e.data));
      if (m.t === 'session') {
        sid = m.sid;
        // Callbacks first: creating the channel starts negotiating at once.
        pc = new ndc.PeerConnection('phone', { iceServers: [] });
        pc.onLocalDescription((sdp, type) => {
          if (type === 'offer') ws.send(JSON.stringify({ t: 'offer', sdp, sig: signMessage(key.privateKeyPem, rtcMessage(hostId, sid, sdpFingerprint(sdp)!)) }));
        });
        pc.onLocalCandidate((candidate, mid) => ws.send(JSON.stringify({ t: 'candidate', candidate, mid })));
        dc = pc.createDataChannel('codiby');
        dc.onOpen(() => resolve());
        dc.onMessage((msg) => {
          const whole = decoder.push(typeof msg === 'string' ? msg : Buffer.from(msg as ArrayBuffer).toString('utf8'));
          if (whole === null) return;
          const f = decodeFrame(whole);
          const w = waiters.findIndex((x) => x.match(f));
          if (w >= 0) waiters.splice(w, 1)[0]!.resolve(f); else frames.push(f);
        });
      } else if (m.t === 'answer') {
        hostSigned = verifyMessage(hostKey, rtcMessage(hostId, sid, sdpFingerprint(m.sdp)!), m.sig);
        pc!.setRemoteDescription(m.sdp, 'answer' as never);
      } else if (m.t === 'candidate') {
        pc!.addRemoteCandidate(m.candidate, m.mid);
      } else if (m.t === 'error') {
        errors.push(m.error);
        reject(new Error(m.error));
      }
    };
    setTimeout(() => reject(new Error(`no channel: ${errors.join(', ')}`)), 8_000);
  });
  void failOpen;
  await opened;
  return {
    send: (frame) => { for (const part of encodeForChannel(encodeFrame(frame))) dc!.sendMessage(part); },
    next: (match, ms = 5_000) => {
      const i = frames.findIndex(match);
      if (i >= 0) return Promise.resolve(frames.splice(i, 1)[0]!);
      return new Promise((resolve, reject) => {
        waiters.push({ match, resolve });
        setTimeout(() => reject(new Error('timeout waiting for a frame')), ms);
      });
    },
    get hostSigned() { return hostSigned; },
    close: () => { try { dc?.close(); pc?.close(); ws.close(); } catch {} },
  };
}

beforeAll(async () => {
  [hub, host] = await Promise.all([startTestBridge({ role: 'hub' }), startTestBridge()]);
  token = ((await (await fetch(`${hub.base}/hub/devices/enroll`, {
    method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ code: await localCode('device'), name: 'Pixel', kind: 'android', publicKey: phone.publicKey }),
  })).json()) as { token: string }).token;
  const hostToken = readFileSync(join(host.home, 'data', 'ui-mobile-token'), 'utf8').trim();
  hostId = ((await (await fetch(`${host.base}/hub/link`, {
    method: 'POST', headers: { authorization: `Bearer ${hostToken}`, 'content-type': 'application/json' },
    body: JSON.stringify({ hubUrl: hub.base, code: await localCode('host'), name: 'mac' }),
  })).json()) as { hostId: string }).hostId;
  for (let i = 0; i < 50; i++) {
    const h = await (await fetch(`${hub.base}/hosts/${hostId}`, { headers: { authorization: `Bearer ${token}` } })).json() as { status: string; publicKey: string };
    hostKey = h.publicKey;
    if (h.status === 'online') break;
    await Bun.sleep(100);
  }
}, 60_000);

afterAll(() => { host?.stop(); hub?.stop(); ndc.cleanup(); });

describe('direct channel', () => {
  test('the hub hands out ICE servers', async () => {
    const { iceServers } = await (await fetch(`${hub.base}/hub/ice`, { headers: { authorization: `Bearer ${token}` } })).json() as any;
    expect(iceServers[0].urls).toContain('stun:');
  });

  test('a trusted phone opens it, checks the host signature and uses the API over it', { timeout: 20_000 }, async () => {
    const direct = await connectDirect();
    expect(direct.hostSigned).toBe(true);
    direct.send({ t: 'http.request', id: 'r1', method: 'GET', path: '/sessions', query: '', headers: { accept: 'application/json' } });
    const res = await direct.next((f) => f.t === 'http.response' && f.id === 'r1') as Extract<Frame, { t: 'http.response' }>;
    expect(res.status).toBe(200);
    let body = '';
    for (;;) {
      const chunk = await direct.next((f) => f.t === 'http.chunk' && f.id === 'r1') as Extract<Frame, { t: 'http.chunk' }>;
      body += Buffer.from(chunk.data, 'base64').toString('utf8');
      if (chunk.end) break;
    }
    expect(Array.isArray(JSON.parse(body))).toBe(true);

    // The host's /ws works over it too.
    direct.send({ t: 'ws.open', ch: 'c1', path: '/ws', query: '' });
    const first = await direct.next((f) => f.t === 'ws.data' && f.ch === 'c1') as Extract<Frame, { t: 'ws.data' }>;
    expect(JSON.parse(first.data).type).toBe('welcome');
    direct.close();
  });

  test('a device the host does not trust gets no channel', async () => {
    const strangerKey = generateKeyPair();
    // Enrolled after the host linked: known to the hub, not trusted by the host.
    const stranger = ((await (await fetch(`${hub.base}/hub/devices/enroll`, {
      method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ code: await localCode('device'), name: 'X', kind: 'android', publicKey: strangerKey.publicKey }),
    })).json()) as { token: string }).token;
    const saved = token;
    token = stranger;
    await expect(connectDirect(strangerKey)).rejects.toThrow('device not trusted by this host');
    token = saved;
  });
});
