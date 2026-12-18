/**
 * How the Codiby Agent reaches the hub (docs/hub.md, phase 3). On the hub the
 * agent runs in its own bridge next to the hub process (docker/hub/start.sh)
 * and talks to it as an enrolled device: `<CODIBY_DIR>/hub-device.json`
 * holds `{ url, token, deviceId }`. With `CODIBY_HUB_AGENT=1` the bridge
 * enrolls itself at boot through the hub's loopback-only code route, and also
 * links as a host so the phone can chat with the agent through the hub.
 */

import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'fs';
import { hostname } from 'os';
import { join } from 'path';
import { CODIBY_DIR } from '../../config/config';
import { loadNodeConfig } from '../../config/node';
import { log, logError } from '../../lib/logger';
import { generateKeyPair } from '../../link/keys';
import { linkToHub } from '../../link/manager';

export interface HubDevice {
  url: string;
  token: string;
  deviceId: string;
}

const FILE = join(CODIBY_DIR, 'hub-device.json');
let cached: HubDevice | null | undefined;

export function hubDevice(): HubDevice | null {
  if (cached !== undefined) return cached;
  try {
    cached = existsSync(FILE) ? JSON.parse(readFileSync(FILE, 'utf8')) as HubDevice : null;
  } catch {
    cached = null;
  }
  return cached;
}

/** Tests only. */
export function _setHubDeviceForTest(device: HubDevice | null | undefined): void {
  cached = device;
}

export class HubApiError extends Error {
  constructor(message: string, readonly status: number) { super(message); }
}

/** A request to the hub as this device; JSON in and out. */
export async function hubApi<T = unknown>(path: string, init: { method?: 'GET' | 'POST'; body?: unknown; timeoutMs?: number } = {}): Promise<T> {
  const device = hubDevice();
  if (!device) throw new HubApiError('This bridge is not connected to a hub as the agent', 503);
  const res = await fetch(`${device.url}${path}`, {
    method: init.method ?? 'GET',
    headers: { authorization: `Bearer ${device.token}`, ...(init.body !== undefined ? { 'content-type': 'application/json' } : {}) },
    body: init.body === undefined ? undefined : JSON.stringify(init.body),
    signal: AbortSignal.timeout(init.timeoutMs ?? 20_000),
  });
  const text = await res.text();
  let body: unknown = text;
  try { body = JSON.parse(text); } catch {}
  if (!res.ok && res.status !== 202) {
    const message = (body as { error?: string })?.error ?? `HTTP ${res.status}`;
    throw new HubApiError(message, res.status);
  }
  return body as T;
}

async function localCode(hubUrl: string, kind: 'device' | 'host'): Promise<string> {
  const res = await fetch(`${hubUrl}/hub/local/codes`, {
    method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ kind }),
  });
  if (!res.ok) throw new Error(`the hub refused a ${kind} code (${res.status})`);
  return ((await res.json()) as { code: string }).code;
}

/**
 * On the hub (`CODIBY_HUB_AGENT=1`, `CODIBY_HUB_LOCAL_URL` = the hub process
 * on this machine): enroll as a device for the host tools and link as a host,
 * once. Retries quietly until the hub answers.
 */
export async function ensureHubAgentEnrollment(): Promise<void> {
  const hubUrl = process.env.CODIBY_HUB_LOCAL_URL;
  if (process.env.CODIBY_HUB_AGENT !== '1' || !hubUrl) return;
  for (let attempt = 0; attempt < 30; attempt++) {
    try {
      if (!hubDevice()) {
        const code = await localCode(hubUrl, 'device');
        const res = await fetch(`${hubUrl}/hub/devices/enroll`, {
          method: 'POST', headers: { 'content-type': 'application/json' },
          body: JSON.stringify({ code, name: 'Codiby Agent', kind: 'agent', publicKey: generateKeyPair().publicKey }),
        });
        if (!res.ok) throw new Error(`enroll answered ${res.status}`);
        const { token, deviceId } = await res.json() as { token: string; deviceId: string };
        mkdirSync(CODIBY_DIR, { recursive: true });
        writeFileSync(FILE, JSON.stringify({ url: hubUrl, token, deviceId }), { mode: 0o600 });
        cached = { url: hubUrl, token, deviceId };
        log('[agent-hosts] enrolled with the hub as the agent');
      }
      if (!loadNodeConfig().hub) {
        await linkToHub({ hubUrl, code: await localCode(hubUrl, 'host'), name: process.env.CODIBY_HUB_AGENT_NAME || `Hub agent (${hostname()})` });
        log('[agent-hosts] linked to the hub as a host');
      }
      return;
    } catch (err) {
      if (attempt === 0) logError(`[agent-hosts] waiting for the hub: ${err instanceof Error ? err.message : err}`);
      await Bun.sleep(2_000);
    }
  }
}
