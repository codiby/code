/**
 * The Codiby hub (docs/hub.md): the one address this app talks to. The phone
 * enrolls once with a code (the hub's bootstrap QR, or one an enrolled device
 * created), keeps the device token and its Ed25519 key in the Keychain, and
 * reaches every host through the hub's proxy: `<hub>/hosts/<id>/api`.
 */

import { ed25519 } from '@noble/curves/ed25519.js';
import * as Keychain from 'react-native-keychain';

import { requestJson, ServerError } from '../api/client';

const KEYCHAIN_SERVICE = 'codiby.hub';

export interface HubConfig {
  /** `https://hub.example.com`, without a trailing slash. */
  readonly url: string;
  readonly deviceId: string;
  /** Bearer token for every hub request; shown once at enrollment. */
  readonly token: string;
  /** Ed25519 secret key, base64url: signs `exec` approvals (phase 4). Never leaves the phone. */
  readonly secretKey: string;
}

export type HostStatus = 'online' | 'offline' | 'needs_update';

export interface HubHost {
  readonly id: string;
  readonly name: string;
  readonly status: HostStatus;
  readonly version: string | null;
  readonly providers: readonly string[];
  readonly lastSeenAt: number | null;
  /** The host's key: it signs its end of a direct channel (p2p/manager.ts). */
  readonly publicKey: string;
  /** The hub's own agent bridge: the direct chat runs there. */
  readonly agent: boolean;
}

// ---------------------------------------------------------------------------
// Enrollment links and codes
// ---------------------------------------------------------------------------

export function normalizeHubUrl(value: string): string {
  const trimmed = value.trim().replace(/\/+$/, '');
  if (trimmed.length === 0) {
    return '';
  }
  return /^https?:\/\//i.test(trimmed) ? trimmed : `https://${trimmed}`;
}

/** `abcd efgh` → `ABCD-EFGH`; null unless it is 8 letters and digits. */
export function normalizeCode(value: string): string | null {
  const raw = value.toUpperCase().replace(/[^A-Z0-9]/g, '');
  return raw.length === 8 ? `${raw.slice(0, 4)}-${raw.slice(4)}` : null;
}

/**
 * What the hub's QR holds: `codiby://hub?url=<hub>&code=<code>`. Also takes
 * the same query on an https link, for a QR read by another app.
 */
export function parseEnrollmentLink(text: string): { url: string; code: string } | null {
  const match = text.trim().match(/^(codiby:\/\/hub|https?:\/\/[^?#]+)\?(.*)$/i);
  if (!match) {
    return null;
  }
  const params: Record<string, string> = {};
  for (const pair of match[2]!.split('&')) {
    const [key, value = ''] = pair.split('=');
    if (key) {
      try {
        params[decodeURIComponent(key)] = decodeURIComponent(value.replace(/\+/g, ' '));
      } catch {
        return null;
      }
    }
  }
  const url = normalizeHubUrl(params.url ?? '');
  const code = normalizeCode(params.code ?? '');
  return url && code ? { url, code } : null;
}

// ---------------------------------------------------------------------------
// Device key and storage
// ---------------------------------------------------------------------------

const B64URL = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_';

/** Unpadded base64url, the form the bridge's keys use (packages/core/link/keys.ts). */
/* eslint-disable no-bitwise -- packing bytes into base64 sextets */
export function base64url(bytes: Uint8Array): string {
  let out = '';
  for (let i = 0; i < bytes.length; i += 3) {
    const n = (bytes[i]! << 16) | ((bytes[i + 1] ?? 0) << 8) | (bytes[i + 2] ?? 0);
    out += B64URL[(n >> 18) & 63]! + B64URL[(n >> 12) & 63]!;
    if (i + 1 < bytes.length) out += B64URL[(n >> 6) & 63]!;
    if (i + 2 < bytes.length) out += B64URL[n & 63]!;
  }
  return out;
}

/** Inverse of base64url. */
export function fromBase64url(text: string): Uint8Array {
  const clean = text.replace(/=+$/, '');
  const out: number[] = [];
  let buffer = 0;
  let bits = 0;
  for (const ch of clean) {
    const v = B64URL.indexOf(ch === '+' ? '-' : ch === '/' ? '_' : ch);
    if (v < 0) {
      throw new Error('not base64url');
    }
    buffer = (buffer << 6) | v;
    bits += 6;
    if (bits >= 8) {
      bits -= 8;
      out.push((buffer >> bits) & 255);
    }
  }
  return Uint8Array.from(out);
}
/* eslint-enable no-bitwise */

/** A fresh Ed25519 key pair, made on the phone; only the public half is sent. */
export function generateDeviceKey(): { secretKey: string; publicKey: string } {
  const secret = ed25519.utils.randomSecretKey();
  return { secretKey: base64url(secret), publicKey: base64url(ed25519.getPublicKey(secret)) };
}

function parseConfig(raw: string): HubConfig | null {
  try {
    const value = JSON.parse(raw) as Partial<HubConfig>;
    if (typeof value.url === 'string' && typeof value.token === 'string' && typeof value.deviceId === 'string') {
      return { url: value.url, token: value.token, deviceId: value.deviceId, secretKey: value.secretKey ?? '' };
    }
  } catch {
    // Unreadable: treated as not enrolled.
  }
  return null;
}

export async function loadHubConfig(): Promise<HubConfig | null> {
  const stored = await Keychain.getGenericPassword({ service: KEYCHAIN_SERVICE });
  return stored ? parseConfig(stored.password) : null;
}

export async function saveHubConfig(config: HubConfig): Promise<void> {
  await Keychain.setGenericPassword('hub', JSON.stringify(config), {
    service: KEYCHAIN_SERVICE,
    accessible: Keychain.ACCESSIBLE.AFTER_FIRST_UNLOCK,
  });
}

export async function clearHubConfig(): Promise<void> {
  await Keychain.resetGenericPassword({ service: KEYCHAIN_SERVICE });
}

// ---------------------------------------------------------------------------
// Hub API
// ---------------------------------------------------------------------------

/** Where a host's own API answers, through the hub. */
export function hostBaseUrl(hubUrl: string, hostId: string): string {
  return `${hubUrl}/hosts/${encodeURIComponent(hostId)}/api`;
}

function asObject(body: unknown): Record<string, unknown> {
  if (typeof body !== 'object' || body === null) {
    throw new ServerError('Unexpected answer from the hub');
  }
  return body as Record<string, unknown>;
}

/** Redeems `code` at the hub with a key made here; stores and returns the result. */
export async function enrollDevice(input: { url: string; code: string; name: string }): Promise<HubConfig> {
  const key = generateDeviceKey();
  const body = await requestJson(input.url, '/hub/devices/enroll', asObject, '', {
    method: 'POST',
    body: { code: input.code, name: input.name, kind: 'android', publicKey: key.publicKey },
    timeoutMs: 15_000,
  }).catch((error: unknown) => {
    if (error instanceof ServerError && /HTTP 403/.test(error.message)) {
      throw new ServerError('That code is invalid, used or expired. Ask for a new one.');
    }
    throw error;
  });
  if (typeof body.token !== 'string' || typeof body.deviceId !== 'string') {
    throw new ServerError('Unexpected answer from the hub');
  }
  const config: HubConfig = { url: input.url, token: body.token, deviceId: body.deviceId, secretKey: key.secretKey };
  await saveHubConfig(config);
  return config;
}

function parseHost(value: unknown): HubHost | null {
  if (typeof value !== 'object' || value === null) {
    return null;
  }
  const h = value as Record<string, unknown>;
  if (typeof h.id !== 'string' || typeof h.name !== 'string') {
    return null;
  }
  const status = h.status === 'online' || h.status === 'needs_update' ? h.status : 'offline';
  return {
    id: h.id,
    name: h.name,
    status,
    version: typeof h.version === 'string' ? h.version : null,
    providers: Array.isArray(h.providers) ? h.providers.filter((p): p is string => typeof p === 'string') : [],
    lastSeenAt: typeof h.lastSeenAt === 'number' ? h.lastSeenAt : null,
    publicKey: typeof h.publicKey === 'string' ? h.publicKey : '',
    agent: h.agent === true,
  };
}

export function fetchHosts(hub: HubConfig): Promise<HubHost[]> {
  return requestJson(hub.url, '/hosts', body => {
    const hosts = asObject(body).hosts;
    return Array.isArray(hosts) ? hosts.map(parseHost).filter((h): h is HubHost => h !== null) : [];
  }, hub.token);
}

/** A one-time code (10 minutes) for `codiby --setup` on a new host, or for another device. */
export function createCode(hub: HubConfig, kind: 'host' | 'device'): Promise<{ code: string; expiresAt: number; link: string | null }> {
  return requestJson(hub.url, '/hub/codes', body => {
    const o = asObject(body);
    return {
      code: String(o.code),
      expiresAt: Number(o.expiresAt),
      link: typeof o.link === 'string' ? o.link : null,
    };
  }, hub.token, { method: 'POST', body: { kind } });
}

export function renameHost(hub: HubConfig, hostId: string, name: string): Promise<unknown> {
  return requestJson(hub.url, `/hosts/${encodeURIComponent(hostId)}/rename`, asObject, hub.token, {
    method: 'POST',
    body: { name },
  });
}

export function removeHost(hub: HubConfig, hostId: string): Promise<unknown> {
  return requestJson(hub.url, `/hosts/${encodeURIComponent(hostId)}/remove`, asObject, hub.token, {
    method: 'POST',
    body: {},
  });
}

/** The command a new host runs to link itself with `code`. */
export function setupCommand(hubUrl: string, code: string): string {
  return `codiby --setup --role host --hub ${hubUrl} --code ${code}`;
}

/** Where the hub sends its pushes for this phone (null clears it). */
export function registerHubPush(hub: HubConfig, fcmToken: string | null, platform: 'android' | 'ios'): Promise<unknown> {
  return requestJson(hub.url, '/hub/push/register', asObject, hub.token, {
    method: 'POST',
    body: { fcmToken, platform },
  });
}

export interface QueueItem {
  readonly id: string;
  readonly kind: string;
  readonly summary: string;
  readonly status: 'queued' | 'delivering' | 'delivered' | 'failed' | 'expired' | 'cancelled';
  readonly createdAt: number;
  readonly sessionId?: string;
}

function parseQueueItem(value: unknown): QueueItem | null {
  if (typeof value !== 'object' || value === null) {
    return null;
  }
  const q = value as Record<string, unknown>;
  if (typeof q.id !== 'string' || typeof q.status !== 'string') {
    return null;
  }
  return {
    id: q.id,
    kind: String(q.kind ?? ''),
    summary: String(q.summary ?? ''),
    status: q.status as QueueItem['status'],
    createdAt: Number(q.createdAt) || 0,
    ...(typeof q.sessionId === 'string' ? { sessionId: q.sessionId } : {}),
  };
}

/** What waits for a host at the hub, and the last orders settled. */
export function fetchQueue(hub: HubConfig, hostId: string): Promise<QueueItem[]> {
  return requestJson(hub.url, `/hosts/${encodeURIComponent(hostId)}/queue`, body => {
    const items = asObject(body).items;
    return Array.isArray(items) ? items.map(parseQueueItem).filter((q): q is QueueItem => q !== null) : [];
  }, hub.token);
}

export function cancelQueued(hub: HubConfig, hostId: string, id: string): Promise<unknown> {
  return requestJson(hub.url, `/hosts/${encodeURIComponent(hostId)}/queue/${encodeURIComponent(id)}/cancel`, asObject, hub.token, {
    method: 'POST',
    body: {},
  });
}

// ---------------------------------------------------------------------------
// Signed exec (docs/hub.md, "Signed exec")
// ---------------------------------------------------------------------------

export interface ExecApproval {
  readonly id: string;
  readonly hostId: string;
  readonly hostName: string | null;
  readonly cmd: string;
  readonly cwd: string;
  readonly status: 'pending' | 'approved' | 'denied' | 'expired';
  readonly createdAt: number;
  readonly expiresAt: number;
  readonly nonce: string;
}

function parseApproval(value: unknown): ExecApproval | null {
  if (typeof value !== 'object' || value === null) {
    return null;
  }
  const a = value as Record<string, unknown>;
  const signed = (a.approval ?? {}) as Record<string, unknown>;
  if (typeof a.id !== 'string' || typeof signed.nonce !== 'string' || typeof signed.cmd !== 'string') {
    return null;
  }
  return {
    id: a.id,
    hostId: String(signed.hostId ?? ''),
    hostName: typeof a.hostName === 'string' ? a.hostName : null,
    cmd: signed.cmd,
    cwd: String(signed.cwd ?? ''),
    status: a.status as ExecApproval['status'],
    createdAt: Number(a.createdAt) || 0,
    expiresAt: Number(signed.expiresAt) || 0,
    nonce: signed.nonce,
  };
}

/**
 * The text a device signs, built here from the fields the owner sees — never
 * taken from the hub, so what is shown is what is signed. Same text as
 * packages/core/link/exec.ts.
 */
export function execMessage(a: Pick<ExecApproval, 'hostId' | 'cwd' | 'expiresAt' | 'nonce' | 'cmd'>): string {
  return `codiby-exec:v1\n${a.hostId}\n${a.cwd}\n${a.expiresAt}\n${a.nonce}\n${a.cmd}`;
}

/** UTF-8 bytes of `text` (no TextEncoder typing in the app's TS lib). */
function utf8(text: string): Uint8Array {
  const escaped = unescape(encodeURIComponent(text));
  const out = new Uint8Array(escaped.length);
  for (let i = 0; i < escaped.length; i++) {
    out[i] = escaped.charCodeAt(i);
  }
  return out;
}

export function signExec(secretKey: string, approval: ExecApproval): string {
  const message = utf8(execMessage(approval));
  return base64url(ed25519.sign(message, fromBase64url(secretKey)));
}

export function fetchApprovals(hub: HubConfig): Promise<ExecApproval[]> {
  return requestJson(hub.url, '/approvals', body => {
    const list = asObject(body).approvals;
    return Array.isArray(list) ? list.map(parseApproval).filter((a): a is ExecApproval => a !== null) : [];
  }, hub.token);
}

export function approveExec(hub: HubConfig, approval: ExecApproval): Promise<unknown> {
  if (!hub.secretKey) {
    throw new ServerError('This phone has no signing key: leave the hub and enroll again');
  }
  return requestJson(hub.url, `/approvals/${encodeURIComponent(approval.id)}/approve`, asObject, hub.token, {
    method: 'POST',
    body: { signature: signExec(hub.secretKey, approval) },
  });
}

export function denyExec(hub: HubConfig, approval: ExecApproval): Promise<unknown> {
  return requestJson(hub.url, `/approvals/${encodeURIComponent(approval.id)}/deny`, asObject, hub.token, {
    method: 'POST',
    body: {},
  });
}
