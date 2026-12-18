import { describe, expect, test } from 'bun:test';
import { generateKeyPair, publicKeyOf, signMessage, verifyMessage } from './keys';
import {
  AUTH_SKEW_MS, CreditSender, FrameError, MAX_FRAME_BYTES, chunkBase64, decodeFrame, encodeFrame,
  requestHeaders, signAuth, verifyAuth,
} from './protocol';

describe('keys', () => {
  test('a signature verifies with its public key and nothing else', () => {
    const a = generateKeyPair();
    const b = generateKeyPair();
    const sig = signMessage(a.privateKeyPem, 'hello');
    expect(verifyMessage(a.publicKey, 'hello', sig)).toBe(true);
    expect(verifyMessage(a.publicKey, 'hellO', sig)).toBe(false);
    expect(verifyMessage(b.publicKey, 'hello', sig)).toBe(false);
  });

  test('public keys are 32 raw bytes and recoverable from the private key', () => {
    const k = generateKeyPair();
    expect(Buffer.from(k.publicKey, 'base64url').length).toBe(32);
    expect(publicKeyOf(k.privateKeyPem)).toBe(k.publicKey);
  });

  test('garbage keys and signatures are refused, not thrown', () => {
    expect(verifyMessage('nope', 'x', 'nope')).toBe(false);
    expect(verifyMessage(generateKeyPair().publicKey, 'x', 'AAAA')).toBe(false);
  });
});

describe('link challenge', () => {
  const host = generateKeyPair();
  const now = 1_800_000_000_000;

  test('a fresh signature of the nonce passes', () => {
    const auth = signAuth(host.privateKeyPem, 'n1', 'h1', now);
    expect(verifyAuth(host.publicKey, 'n1', auth, now)).toEqual({ ok: true });
  });

  test('another nonce, host id or key fails', () => {
    const auth = signAuth(host.privateKeyPem, 'n1', 'h1', now);
    expect(verifyAuth(host.publicKey, 'n2', auth, now)).toEqual({ ok: false, reason: 'signature' });
    expect(verifyAuth(host.publicKey, 'n1', { ...auth, hostId: 'h2' }, now)).toEqual({ ok: false, reason: 'signature' });
    expect(verifyAuth(generateKeyPair().publicKey, 'n1', auth, now)).toEqual({ ok: false, reason: 'signature' });
  });

  test('a timestamp more than 60 s off fails', () => {
    const stale = signAuth(host.privateKeyPem, 'n1', 'h1', now - AUTH_SKEW_MS - 1);
    expect(verifyAuth(host.publicKey, 'n1', stale, now)).toEqual({ ok: false, reason: 'clock' });
    const edge = signAuth(host.privateKeyPem, 'n1', 'h1', now + AUTH_SKEW_MS);
    expect(verifyAuth(host.publicKey, 'n1', edge, now)).toEqual({ ok: true });
  });
});

describe('frame codec', () => {
  test('round-trips a frame', () => {
    const frame = { t: 'http.request' as const, id: '1', method: 'GET', path: '/sessions', query: '', headers: { accept: 'application/json' } };
    expect(decodeFrame(encodeFrame(frame))).toEqual(frame);
    expect(decodeFrame(new TextEncoder().encode(encodeFrame(frame)))).toEqual(frame);
  });

  test('refuses malformed, unknown and oversize frames', () => {
    expect(() => decodeFrame('{')).toThrow(FrameError);
    expect(() => decodeFrame('{"t":"nope"}')).toThrow(FrameError);
    expect(() => decodeFrame('{"t":"credit","ch":"a","bytes":-1}')).toThrow(FrameError);
    expect(() => encodeFrame({ t: 'event', event: 'x', data: 'a'.repeat(MAX_FRAME_BYTES) })).toThrow(FrameError);
  });

  test('chunks bodies so each piece fits a frame', () => {
    const body = new Uint8Array(1_300_000).fill(7);
    const pieces = chunkBase64(body);
    expect(pieces.length).toBe(3);
    for (const p of pieces) expect(encodeFrame({ t: 'http.chunk', id: 'x', data: p, end: false }).length).toBeLessThan(MAX_FRAME_BYTES);
    const joined = Buffer.concat(pieces.map((p) => Buffer.from(p, 'base64')));
    expect(joined.equals(Buffer.from(body))).toBe(true);
    expect(chunkBase64(new Uint8Array())).toEqual(['']);
  });

  test('only allowlisted request headers cross the link', () => {
    const h = new Headers({ accept: 'text/plain', authorization: 'Bearer x', cookie: 'a=b', 'Content-Type': 'application/json' });
    expect(requestHeaders(h)).toEqual({ accept: 'text/plain', 'content-type': 'application/json' });
  });
});

describe('credit flow control', () => {
  test('holds data past the window until credit comes back', () => {
    const sent: number[] = [];
    const s = new CreditSender<number>((n) => sent.push(n), 100);
    s.send(1, 60);
    s.send(2, 60);
    expect(sent).toEqual([1]);
    expect(s.queued).toBe(1);
    s.grant(60);
    expect(sent).toEqual([1, 2]);
  });

  test('a message bigger than the window goes alone once nothing is outstanding', () => {
    const sent: number[] = [];
    const s = new CreditSender<number>((n) => sent.push(n), 100);
    s.send(1, 250);
    expect(sent).toEqual([1]);
    s.send(2, 10);
    expect(sent).toEqual([1]);
    s.grant(250);
    expect(sent).toEqual([1, 2]);
  });

  test('a big message after a small one is never stuck, whichever way the receiver pays', async () => {
    for (const holdsBack of [0, 50]) {
      let owed = 0;
      const sent: number[] = [];
      const s: CreditSender<number> = new CreditSender<number>((bytes) => {
        sent.push(bytes);
        owed += bytes;
        if (owed >= holdsBack) { const pay = owed; owed = 0; queueMicrotask(() => s.grant(pay)); }
      }, 100);
      for (const bytes of [3, 250, 40, 90, 250]) s.send(bytes, bytes);
      await Bun.sleep(1);
      expect([holdsBack, sent]).toEqual([holdsBack, [3, 250, 40, 90, 250]]);
    }
  });

  test('sender and receiver together never exceed the window in flight', () => {
    let inFlight = 0;
    let max = 0;
    const s: CreditSender<number> = new CreditSender<number>((bytes) => {
      inFlight += bytes;
      max = Math.max(max, inFlight);
      queueMicrotask(() => { inFlight -= bytes; s.grant(bytes); });
    }, 100);
    for (let i = 0; i < 50; i++) s.send(20, 20);
    return Bun.sleep(5).then(() => { expect(max).toBeLessThanOrEqual(100); expect(s.queued).toBe(0); });
  });
});
