/**
 * Push from the hub (docs/hub.md, phase 2): every host's permission requests,
 * their answers and finished turns reach the phone through Firebase Cloud
 * Messaging, sent by the hub, so a host needs no Firebase key, no agent and no
 * phone registration of its own.
 *
 * The Firebase service account comes from `CODIBY_FIREBASE_SERVICE_ACCOUNT`
 * (its JSON) or `<CODIBY_DIR>/firebase-service-account.json` (0600, written
 * by `POST /hub/push/firebase` from a shell on the hub). The message shape is
 * the same as a host's own pushes (agent/push/messages.ts), with `host` set to
 * the `hostId` so the app answers through the hub.
 */

import { chmodSync, existsSync, mkdirSync, readFileSync, writeFileSync } from 'fs';
import { join } from 'path';
import { createFcmClient, type FcmClient } from '../agent/push/fcm';
import { buildFcmMessage, type PushPayload } from '../agent/push/messages';
import { parseServiceAccount, type ServiceAccount } from '../agent/push/serviceAccount';
import { CODIBY_DIR } from '../config/config';
import { log, logError } from '../lib/logger';
import { onHubEvent, type HubEvent } from './events';
import { getHost, pushTargets, setDevicePushToken } from './store';

export const FIREBASE_FILE = join(CODIBY_DIR, 'firebase-service-account.json');

let client: FcmClient | null = null;
let account: ServiceAccount | null | undefined;
let lastError: { message: string; at: number } | null = null;
let lastSuccessAt: number | null = null;

/** The configured credential, or null (and why, in `lastError`). */
export function serviceAccount(): ServiceAccount | null {
  if (account !== undefined) return account;
  const raw = process.env.CODIBY_FIREBASE_SERVICE_ACCOUNT || (existsSync(FIREBASE_FILE) ? readFileSync(FIREBASE_FILE, 'utf8') : '');
  if (!raw) return (account = null);
  try {
    account = parseServiceAccount(raw);
  } catch (err) {
    account = null;
    lastError = { message: (err as Error).message, at: Date.now() };
  }
  return account;
}

export function saveServiceAccountFile(json: string): ServiceAccount {
  const sa = parseServiceAccount(json);
  mkdirSync(CODIBY_DIR, { recursive: true });
  writeFileSync(FIREBASE_FILE, json, { mode: 0o600 });
  try { chmodSync(FIREBASE_FILE, 0o600); } catch {}
  account = sa;
  client?.reset();
  return sa;
}

export function pushStatus() {
  const sa = serviceAccount();
  return {
    configured: !!sa,
    projectId: sa?.projectId ?? null,
    devices: pushTargets().length,
    lastError: lastError?.message ?? null,
    lastErrorAt: lastError?.at ?? null,
    lastSuccessAt,
  };
}

/** Tests only: a fake FCM client and credential. */
export function _setPushForTest(fake: FcmClient | null, sa?: ServiceAccount | null): void {
  client = fake;
  account = sa === undefined ? undefined : sa;
}

/** Sends `payload` to every device with a token; drops tokens FCM rejects. */
export async function pushToHubDevices(payload: PushPayload, hostId: string): Promise<{ sent: number; failed: number }> {
  const sa = serviceAccount();
  const targets = pushTargets();
  if (!sa || targets.length === 0) return { sent: 0, failed: 0 };
  client ??= createFcmClient();
  let sent = 0;
  let failed = 0;
  await Promise.all(targets.map(async (t) => {
    const outcome = await client!.send(sa, buildFcmMessage(t.token, payload, { host: hostId, now: Date.now() }));
    if (outcome.ok) {
      sent++;
      lastSuccessAt = Date.now();
      return;
    }
    failed++;
    lastError = { message: `${outcome.kind}: ${outcome.message}`, at: Date.now() };
    if (outcome.kind === 'token') setDevicePushToken(t.id, null, null);
    logError(`[hub-push] ${payload.type} to device ${t.id} failed: ${outcome.message}`);
  }));
  return { sent, failed };
}

// What a request was about, for its "answered" push (which carries no session).
const requests = new Map<string, { sessionId: string; sessionName: string; at: number }>();
const FORGET_AFTER_MS = 24 * 3600_000;

/** The push for a hub event, if it gets one. */
export function payloadFor(e: HubEvent): PushPayload | null {
  const d = (e.data ?? {}) as Record<string, unknown>;
  const str = (v: unknown) => (typeof v === 'string' ? v : '');
  const hostName = getHost(e.hostId)?.name ?? 'host';
  switch (e.type) {
    case 'approval.requested': {
      const requestId = str(d.requestId);
      if (!requestId) return null;
      const sessionName = `${str(d.sessionName) || 'Session'} · ${hostName}`;
      requests.set(requestId, { sessionId: str(d.sessionId), sessionName, at: e.at });
      for (const [id, r] of requests) if (e.at - r.at > FORGET_AFTER_MS) requests.delete(id);
      return {
        type: 'approval', requestId, title: str(d.title) || str(d.toolName), summary: str(d.summary),
        toolName: str(d.toolName), sessionId: str(d.sessionId), sessionName,
      };
    }
    case 'approval.resolved': {
      const requestId = str(d.requestId);
      const known = requests.get(requestId);
      if (!known) return null;
      requests.delete(requestId);
      return { type: 'approval_resolved', requestId, allow: d.allow === true, via: str(d.via), sessionId: known.sessionId, sessionName: known.sessionName };
    }
    case 'approval.exec': {
      if (d.status !== 'pending') return null;
      return {
        type: 'notify', title: `Command waiting for your signature · ${hostName}`, text: `$ ${str(d.cmd)}${str(d.cwd) ? `\nin ${str(d.cwd)}` : ''}`,
        priority: 'urgent', sessionId: '', sessionName: hostName, quiet: false,
      };
    }
    case 'turn.complete': {
      const preview = str(d.preview).trim();
      if (!preview) return null;
      return {
        type: 'notify', title: `${str(d.sessionName) || 'Session'} · ${hostName} finished`, text: preview,
        priority: 'low', sessionId: str(d.sessionId), sessionName: str(d.sessionName), quiet: false,
      };
    }
    default:
      return null;
  }
}

/** At boot: push what hosts report. */
export function startHubPush(): () => void {
  if (serviceAccount()) log(`[hub-push] Firebase project ${account!.projectId}`);
  return onHubEvent((e) => {
    const payload = payloadFor(e);
    if (payload) void pushToHubDevices(payload, e.hostId).catch((err) => logError(`[hub-push] ${err}`));
  });
}
