/**
 * The host ↔ hub link protocol (docs/hub.md, "Host ↔ hub link").
 *
 * Both ends share this file: the hub's link server (hub/link-server.ts) and
 * the host's client (link/client.ts). Frames are JSON text, at most
 * `MAX_FRAME_BYTES` each; binary payloads go as base64 and larger bodies are
 * cut into `http.chunk` frames.
 */

import { z } from 'zod';
import { signMessage, verifyMessage } from './keys';

/** Bumped when the frames change in a way an older host cannot follow. */
export const PROTOCOL_VERSION = 1;

export const MAX_FRAME_BYTES = 1024 * 1024;
/** Raw bytes per `http.chunk` / `ws.data` piece: base64 grows by 4/3, leave room for the envelope. */
export const CHUNK_BYTES = 512 * 1024;
/** Flow-control window per WebSocket channel. */
export const CREDIT_WINDOW = 256 * 1024;
export const PING_INTERVAL_MS = 20_000;
export const OFFLINE_AFTER_MS = 60_000;
/** How far the host's clock may be from the hub's when it signs the challenge. */
export const AUTH_SKEW_MS = 60_000;

// ---------------------------------------------------------------------------
// Authentication
// ---------------------------------------------------------------------------

/** What the host signs: `nonce|hostId|ts`. */
export function authMessage(nonce: string, hostId: string, ts: number): string {
  return `${nonce}|${hostId}|${ts}`;
}

export function signAuth(privateKeyPem: string, nonce: string, hostId: string, ts = Date.now()) {
  return { t: 'auth' as const, hostId, ts, sig: signMessage(privateKeyPem, authMessage(nonce, hostId, ts)) };
}

export type AuthResult = { ok: true } | { ok: false; reason: 'clock' | 'signature' };

/** Checks a host's answer to `nonce` against its stored public key. */
export function verifyAuth(
  publicKey: string,
  nonce: string,
  auth: { hostId: string; ts: number; sig: string },
  now = Date.now(),
): AuthResult {
  if (!Number.isFinite(auth.ts) || Math.abs(now - auth.ts) > AUTH_SKEW_MS) return { ok: false, reason: 'clock' };
  if (!verifyMessage(publicKey, authMessage(nonce, auth.hostId, auth.ts), auth.sig)) return { ok: false, reason: 'signature' };
  return { ok: true };
}

// ---------------------------------------------------------------------------
// Frames
// ---------------------------------------------------------------------------

const headers = z.record(z.string(), z.string());
const permissions = z.object({ read: z.boolean(), write: z.boolean(), control: z.boolean(), exec: z.boolean() });

export const frameSchema = z.discriminatedUnion('t', [
  z.object({ t: z.literal('challenge'), nonce: z.string() }),
  z.object({ t: z.literal('auth'), hostId: z.string(), ts: z.number(), sig: z.string() }),
  z.object({
    t: z.literal('hello'),
    version: z.string(),
    protocolVersion: z.number().int(),
    name: z.string().optional(),
    /** The Codiby Agent's own bridge on the hub (CODIBY_HUB_AGENT=1): where the apps' direct chat runs. */
    agent: z.boolean().optional(),
    permissions,
    providers: z.array(z.string()),
    sessionsSummary: z.object({ total: z.number().int(), running: z.number().int() }).optional(),
  }),
  z.object({ t: z.literal('welcome'), hostId: z.string(), needsUpdate: z.boolean().optional() }),
  z.object({ t: z.literal('error'), error: z.string() }),
  z.object({
    t: z.literal('http.request'),
    id: z.string(),
    method: z.string(),
    path: z.string(),
    query: z.string(),
    headers,
    /** base64; absent for no body. */
    body: z.string().optional(),
  }),
  z.object({ t: z.literal('http.response'), id: z.string(), status: z.number().int(), headers }),
  z.object({ t: z.literal('http.chunk'), id: z.string(), data: z.string(), end: z.boolean() }),
  /** The device gave up on the request (closed, timed out): the host stops sending. */
  z.object({ t: z.literal('http.cancel'), id: z.string() }),
  z.object({ t: z.literal('ws.open'), ch: z.string(), path: z.string(), query: z.string() }),
  z.object({
    t: z.literal('ws.data'),
    ch: z.string(),
    data: z.string(),
    binary: z.boolean(),
    /** `data` is base64 (always for binary; for a text message too big for one frame). */
    b64: z.boolean().optional(),
    /** More pieces of the same message follow. */
    more: z.boolean().optional(),
  }),
  z.object({ t: z.literal('ws.close'), ch: z.string(), code: z.number().int().optional(), reason: z.string().optional() }),
  z.object({ t: z.literal('credit'), ch: z.string(), bytes: z.number().int().positive() }),
  z.object({ t: z.literal('event'), event: z.string(), data: z.unknown().optional() }),
  z.object({ t: z.literal('permissions'), permissions }),
  /** WebRTC signalling for a direct device ↔ host channel (link/p2p.ts). */
  z.object({
    t: z.literal('rtc.offer'), sid: z.string(), sdp: z.string(), deviceId: z.string(), sig: z.string(),
    /** ICE servers for this session (STUN, and TURN with short-lived credentials). */
    ice: z.array(z.object({ urls: z.union([z.string(), z.array(z.string())]), username: z.string().optional(), credential: z.string().optional() })).optional(),
  }),
  z.object({ t: z.literal('rtc.answer'), sid: z.string(), sdp: z.string(), sig: z.string() }),
  z.object({ t: z.literal('rtc.candidate'), sid: z.string(), candidate: z.string(), mid: z.string() }),
  z.object({ t: z.literal('rtc.close'), sid: z.string(), reason: z.string().optional() }),
  z.object({ t: z.literal('rtc.error'), sid: z.string(), error: z.string() }),
  /** A host asks for a device token for its own desktop app (link/desktop.ts). */
  z.object({ t: z.literal('device.request'), name: z.string() }),
  z.object({ t: z.literal('device.issued'), token: z.string(), deviceId: z.string() }),
  z.object({ t: z.literal('ping'), at: z.number() }),
  z.object({ t: z.literal('pong'), at: z.number() }),
]);

export type Frame = z.infer<typeof frameSchema>;
export type FrameOf<T extends Frame['t']> = Extract<Frame, { t: T }>;

export class FrameError extends Error {}

export function encodeFrame(frame: Frame): string {
  const text = JSON.stringify(frame);
  if (Buffer.byteLength(text) > MAX_FRAME_BYTES) throw new FrameError(`frame ${frame.t} is over ${MAX_FRAME_BYTES} bytes`);
  return text;
}

/** Parses one frame; throws FrameError for oversize, malformed or unknown frames. */
export function decodeFrame(raw: string | ArrayBuffer | Uint8Array): Frame {
  const text = typeof raw === 'string' ? raw : Buffer.from(raw as ArrayBuffer).toString('utf8');
  if (Buffer.byteLength(text) > MAX_FRAME_BYTES) throw new FrameError('frame over the size limit');
  let json: unknown;
  try { json = JSON.parse(text); } catch { throw new FrameError('frame is not JSON'); }
  const parsed = frameSchema.safeParse(json);
  if (!parsed.success) throw new FrameError(`bad frame: ${parsed.error.issues[0]?.message ?? 'invalid'}`);
  return parsed.data;
}

/** `bytes` cut into base64 pieces of at most CHUNK_BYTES raw bytes; one empty piece for no bytes. */
export function chunkBase64(bytes: Uint8Array, size = CHUNK_BYTES): string[] {
  if (bytes.length === 0) return [''];
  const out: string[] = [];
  for (let i = 0; i < bytes.length; i += size) out.push(Buffer.from(bytes.subarray(i, i + size)).toString('base64'));
  return out;
}

/** Text messages up to this size travel as is: even fully escaped, they fit a frame. */
const PLAIN_TEXT_BYTES = 64 * 1024;

/**
 * One WebSocket message as `ws.data` frames, each with the raw bytes it
 * carries (what flow control counts). Big messages are cut into base64
 * pieces that `WsReassembler` puts back together.
 */
export function wsDataFrames(ch: string, message: string | Uint8Array): { frame: FrameOf<'ws.data'>; bytes: number }[] {
  if (typeof message === 'string') {
    const bytes = Buffer.byteLength(message);
    if (bytes <= PLAIN_TEXT_BYTES) return [{ frame: { t: 'ws.data', ch, data: message, binary: false }, bytes }];
    return pieces(ch, new TextEncoder().encode(message), false);
  }
  return pieces(ch, message, true);
}

function pieces(ch: string, bytes: Uint8Array, binary: boolean): { frame: FrameOf<'ws.data'>; bytes: number }[] {
  const parts = chunkBase64(bytes);
  return parts.map((data, i) => {
    const last = i === parts.length - 1;
    const size = last ? bytes.length - CHUNK_BYTES * i : CHUNK_BYTES;
    return { frame: { t: 'ws.data', ch, data, binary, b64: true, ...(last ? {} : { more: true }) }, bytes: size };
  });
}

/** Puts `ws.data` pieces back into whole messages, per channel. */
export class WsReassembler {
  private partial = new Map<string, Buffer[]>();

  /** The whole message once its last piece arrives, else null. */
  push(frame: FrameOf<'ws.data'>): string | Uint8Array | null {
    if (!frame.b64 && !frame.binary && !frame.more) return frame.data;
    const buf = Buffer.from(frame.data, 'base64');
    const parts = this.partial.get(frame.ch) ?? [];
    parts.push(buf);
    if (frame.more) { this.partial.set(frame.ch, parts); return null; }
    this.partial.delete(frame.ch);
    const whole = parts.length === 1 ? parts[0]! : Buffer.concat(parts);
    return frame.binary ? new Uint8Array(whole) : whole.toString('utf8');
  }

  forget(ch: string): void {
    this.partial.delete(ch);
  }
}

/** Raw size of a message, as flow control counts it. */
export const messageBytes = (m: string | Uint8Array) => (typeof m === 'string' ? Buffer.byteLength(m) : m.length);

/** Headers a request may carry across the link; the rest (cookies, auth, hop-by-hop) stays behind. */
const REQUEST_HEADERS = new Set(['accept', 'accept-language', 'content-type', 'x-session-id', 'x-codiby-client', 'if-none-match']);
/** Headers a response may carry back. */
const RESPONSE_HEADERS = new Set(['content-type', 'cache-control', 'etag', 'content-disposition', 'last-modified']);

function pick(h: Headers, allowed: Set<string>): Record<string, string> {
  const out: Record<string, string> = {};
  h.forEach((value, key) => { if (allowed.has(key.toLowerCase())) out[key.toLowerCase()] = value; });
  return out;
}

export const requestHeaders = (h: Headers) => pick(h, REQUEST_HEADERS);
export const responseHeaders = (h: Headers) => pick(h, RESPONSE_HEADERS);

// ---------------------------------------------------------------------------
// Flow control
// ---------------------------------------------------------------------------

/**
 * Sender side of one channel's credit window: `send` passes data on while the
 * peer has room for it and queues the rest until `grant` (a `credit` frame)
 * opens the window again. One message bigger than the whole window goes
 * through alone once the window is full, so nothing can block forever.
 */
export class CreditSender<T> {
  private available: number;
  private queue: { item: T; bytes: number }[] = [];

  constructor(private readonly deliver: (item: T) => void, private readonly window = CREDIT_WINDOW) {
    this.available = window;
  }

  get queued(): number {
    return this.queue.length;
  }

  send(item: T, bytes: number): void {
    this.queue.push({ item, bytes });
    this.flush();
  }

  grant(bytes: number): void {
    this.available += bytes;
    this.flush();
  }

  private flush(): void {
    while (this.queue.length) {
      const next = this.queue[0]!;
      // Over-sized messages wait until nothing is outstanding, then go alone.
      const fits = next.bytes <= this.available || this.available >= this.window;
      if (!fits) break;
      this.queue.shift();
      this.available -= next.bytes;
      this.deliver(next.item);
    }
  }
}

/**
 * Receiver side: counts what it consumed and says when to hand credit back
 * (every half window), so the sender rarely stalls.
 */
export class CreditReceiver {
  private consumed = 0;

  constructor(private readonly window = CREDIT_WINDOW) {}

  /** Bytes to grant back now, or 0. */
  consume(bytes: number): number {
    this.consumed += bytes;
    if (this.consumed < this.window / 2) return 0;
    const grant = this.consumed;
    this.consumed = 0;
    return grant;
  }
}
