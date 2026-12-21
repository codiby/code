/**
 * The desktop app's way to the owner's other machines (docs/hub.md, phase 6).
 * The bridge asks the hub, over its authenticated link, for a device token of
 * its own (kind 'native', one per host, revoked with the host) and keeps it in
 * `<CODIBY_DIR>/hub-desktop.json`. network/hub-remotes.ts then lists the
 * hub's other hosts as remotes reachable through local proxies, so the app
 * opens them like any other remote.
 */

import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'fs';
import { hostname } from 'os';
import { join } from 'path';
import { CODIBY_DIR } from '../config/config';
import { loadNodeConfig } from '../config/node';
import { log } from '../lib/logger';
import { generateKeyPair, type KeyPair } from './keys';

export interface DesktopDevice {
  hubUrl: string;
  token: string;
  deviceId: string;
  publicKey?: string;
  privateKeyPem?: string;
}

const FILE = join(CODIBY_DIR, 'hub-desktop.json');
let cached: DesktopDevice | null | undefined;
let pendingKey: KeyPair | null = null;
const listeners = new Set<() => void>();

export function desktopDevice(): DesktopDevice | null {
  if (cached === undefined) {
    try { cached = existsSync(FILE) ? JSON.parse(readFileSync(FILE, 'utf8')) as DesktopDevice : null; } catch { cached = null; }
  }
  const hub = loadNodeConfig().hub;
  // A token from another hub (the host was linked elsewhere since) is useless.
  return cached && hub && cached.hubUrl === hub.url ? cached : null;
}

export function onDesktopDevice(fn: () => void): () => void {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

/** On every link: ask for a token + Ed25519 key enrollment if missing or legacy (no key). */
export function desktopRequest(): { t: 'device.request'; name: string; publicKey: string } | null {
  const existing = desktopDevice();
  if (existing?.publicKey && existing.privateKeyPem) return null;
  pendingKey ??= generateKeyPair();
  return { t: 'device.request', name: `Desktop · ${hostname()}`, publicKey: pendingKey.publicKey };
}

export function saveDesktopDevice(token: string, deviceId: string): void {
  const hub = loadNodeConfig().hub;
  if (!hub) return;
  const key = pendingKey;
  pendingKey = null;
  cached = {
    hubUrl: hub.url,
    token,
    deviceId,
    ...(key ? { publicKey: key.publicKey, privateKeyPem: key.privateKeyPem } : {}),
  };
  mkdirSync(CODIBY_DIR, { recursive: true });
  writeFileSync(FILE, JSON.stringify(cached), { mode: 0o600 });
  log('[hub-link] the desktop app can reach the other hosts through the hub');
  for (const fn of listeners) { try { fn(); } catch {} }
}
