/**
 * The hub's records (docs/hub.md, "Identities"): enrolled hosts and devices,
 * one-time enrollment codes and the audit log, in the bridge's SQLite.
 *
 * Secrets are never stored as given: codes and device tokens are kept as
 * SHA-256 hashes, so a copy of the database cannot enroll or impersonate.
 */

import { createHash, randomBytes, randomInt, randomUUID } from 'crypto';
import { and, desc, eq, gt, inArray, isNull } from 'drizzle-orm';
import type { HostPermissions } from '../api/scope';
import { database } from '../database';
import { hubAudit, hubCodes, hubDevices, hubHosts, type HubDeviceRecord, type HubHostRecord } from '../database/schema';

export const CODE_TTL_MS = 10 * 60_000;
/** No 0/O, 1/I/L: codes are read off a screen and typed. */
const CODE_ALPHABET = 'ABCDEFGHJKMNPQRSTUVWXYZ23456789';

export type CodeKind = 'bootstrap' | 'device' | 'host';
export type DeviceKind = 'android' | 'ios' | 'native' | 'agent' | 'api';
export type HostStatus = 'online' | 'offline' | 'needs_update';

const sha256 = (value: string) => createHash('sha256').update(value).digest('hex');

/** `abcd-efgh`, `ABCDEFGH` and `ABCD EFGH` are the same code. */
export function normalizeCode(code: string): string {
  return code.toUpperCase().replace(/[^A-Z0-9]/g, '');
}

function newCode(): string {
  let raw = '';
  for (let i = 0; i < 8; i++) raw += CODE_ALPHABET[randomInt(CODE_ALPHABET.length)];
  return `${raw.slice(0, 4)}-${raw.slice(4)}`;
}

// ---------------------------------------------------------------------------
// Codes
// ---------------------------------------------------------------------------

export function createCode(kind: CodeKind, createdBy: string | null, now = Date.now()): { code: string; expiresAt: number } {
  const code = newCode();
  const expiresAt = now + CODE_TTL_MS;
  database.insert(hubCodes).values({ codeHash: sha256(normalizeCode(code)), kind, createdBy, expiresAt }).run();
  return { code, expiresAt };
}

/**
 * Uses up `code` if it is unused, unexpired and one of `kinds`; returns its
 * kind, or null. A single UPDATE, so two redeemers cannot both win.
 */
export function redeemCode(code: string, kinds: CodeKind[], now = Date.now()): CodeKind | null {
  const rows = database.update(hubCodes)
    .set({ usedAt: now })
    .where(and(
      eq(hubCodes.codeHash, sha256(normalizeCode(code))),
      isNull(hubCodes.usedAt),
      gt(hubCodes.expiresAt, now),
      inArray(hubCodes.kind, kinds),
    ))
    .returning({ kind: hubCodes.kind })
    .all();
  return (rows[0]?.kind as CodeKind | undefined) ?? null;
}

// ---------------------------------------------------------------------------
// Devices
// ---------------------------------------------------------------------------

export interface PublicDevice {
  id: string;
  name: string;
  kind: string;
  hasKey: boolean;
  hasPush: boolean;
  createdAt: number;
  lastSeenAt: number | null;
  revokedAt: number | null;
}

function publicDevice(d: HubDeviceRecord): PublicDevice {
  return { id: d.id, name: d.name, kind: d.kind, hasKey: !!d.publicKey, hasPush: !!d.fcmToken, createdAt: d.createdAt, lastSeenAt: d.lastSeenAt, revokedAt: d.revokedAt };
}

export function enrollDevice(input: { name: string; kind: DeviceKind; publicKey?: string; hostId?: string }, now = Date.now()): { device: PublicDevice; token: string } {
  const token = randomBytes(32).toString('base64url');
  const row = { id: randomUUID(), name: input.name, kind: input.kind, tokenHash: sha256(token), publicKey: input.publicKey ?? null, fcmToken: null, fcmPlatform: null, hostId: input.hostId ?? null, createdAt: now, lastSeenAt: now, revokedAt: null };
  database.insert(hubDevices).values(row).run();
  return { device: publicDevice(row), token };
}

const SEEN_EVERY_MS = 60_000;

/** The live (not revoked) device a token belongs to; notes when it was last seen. */
export function deviceByToken(token: string, now = Date.now()): PublicDevice | null {
  if (!token) return null;
  const row = database.select().from(hubDevices).where(and(eq(hubDevices.tokenHash, sha256(token)), isNull(hubDevices.revokedAt))).get();
  if (!row) return null;
  if (!row.lastSeenAt || now - row.lastSeenAt > SEEN_EVERY_MS) {
    database.update(hubDevices).set({ lastSeenAt: now }).where(eq(hubDevices.id, row.id)).run();
    row.lastSeenAt = now;
  }
  return publicDevice(row);
}

/** Where the hub's pushes go for a device; null clears it. */
export function setDevicePushToken(id: string, token: string | null, platform: 'android' | 'ios' | null): void {
  // A token belongs to one install: drop it from any other device row first.
  if (token) database.update(hubDevices).set({ fcmToken: null, fcmPlatform: null }).where(eq(hubDevices.fcmToken, token)).run();
  database.update(hubDevices).set({ fcmToken: token, fcmPlatform: platform }).where(eq(hubDevices.id, id)).run();
}

/**
 * A host's own desktop app becomes a device (kind 'native', with an Ed25519
 * public key for direct P2P channels when provided): one per host, so asking
 * again revokes the previous one.
 */
export function enrollHostDesktop(hostId: string, name: string, publicKey?: string, now = Date.now()): { device: PublicDevice; token: string } {
  database.update(hubDevices).set({ revokedAt: now })
    .where(and(eq(hubDevices.hostId, hostId), eq(hubDevices.kind, 'native'), isNull(hubDevices.revokedAt))).run();
  return enrollDevice({ name, kind: 'native', hostId, publicKey }, now);
}

/** A live device's Ed25519 public key (signed exec), or null. */
export function devicePublicKey(id: string): string | null {
  return database.select({ k: hubDevices.publicKey }).from(hubDevices)
    .where(and(eq(hubDevices.id, id), isNull(hubDevices.revokedAt))).get()?.k ?? null;
}

/** The keys a host may trust for signed exec: live devices that have one. */
export function deviceKeys(): { id: string; name: string; publicKey: string }[] {
  return database.select({ id: hubDevices.id, name: hubDevices.name, publicKey: hubDevices.publicKey, kind: hubDevices.kind }).from(hubDevices)
    .where(isNull(hubDevices.revokedAt)).all()
    .filter((d): d is { id: string; name: string; publicKey: string; kind: string } => !!d.publicKey && d.kind !== 'agent')
    .map(({ id, name, publicKey }) => ({ id, name, publicKey }));
}

/** Live devices that can get a push. */
export function pushTargets(): { id: string; token: string; platform: string }[] {
  return database.select({ id: hubDevices.id, token: hubDevices.fcmToken, platform: hubDevices.fcmPlatform }).from(hubDevices)
    .where(isNull(hubDevices.revokedAt)).all()
    .filter((d): d is { id: string; token: string; platform: string } => !!d.token)
    .map((d) => ({ id: d.id, token: d.token, platform: d.platform ?? 'android' }));
}

export function listDevices(): PublicDevice[] {
  return database.select().from(hubDevices).orderBy(hubDevices.createdAt).all().map(publicDevice);
}

export function hasActiveDevices(): boolean {
  return !!database.select({ id: hubDevices.id }).from(hubDevices).where(isNull(hubDevices.revokedAt)).get();
}

export function revokeDevice(id: string, now = Date.now()): boolean {
  const rows = database.update(hubDevices).set({ revokedAt: now })
    .where(and(eq(hubDevices.id, id), isNull(hubDevices.revokedAt))).returning({ id: hubDevices.id }).all();
  return rows.length > 0;
}

// ---------------------------------------------------------------------------
// Hosts
// ---------------------------------------------------------------------------

export interface PublicHost {
  id: string;
  name: string;
  status: HostStatus;
  version: string | null;
  protocolVersion: number | null;
  permissions: HostPermissions;
  providers: string[];
  lastSeenAt: number | null;
  createdAt: number;
  /** Raw Ed25519 public key: devices check the host's signature on direct channels with it. */
  publicKey: string;
  /** The hub's own agent bridge: where the apps' direct chat runs. */
  agent: boolean;
}

function publicHost(h: HubHostRecord): PublicHost {
  return {
    publicKey: h.publicKey,
    agent: !!h.isAgent,
    id: h.id, name: h.name, status: h.status as HostStatus, version: h.version, protocolVersion: h.protocolVersion,
    permissions: JSON.parse(h.permissions), providers: JSON.parse(h.providers), lastSeenAt: h.lastSeenAt, createdAt: h.createdAt,
  };
}

export function enrollHost(input: { name: string; publicKey: string; permissions: HostPermissions }, now = Date.now()): PublicHost {
  const row: HubHostRecord = {
    id: randomUUID(), name: input.name, publicKey: input.publicKey, permissions: JSON.stringify(input.permissions),
    version: null, protocolVersion: null, providers: '[]', status: 'offline', isAgent: false, lastSeenAt: null, createdAt: now,
  };
  database.insert(hubHosts).values(row).run();
  return publicHost(row);
}

export function getHost(id: string): PublicHost | null {
  const row = database.select().from(hubHosts).where(eq(hubHosts.id, id)).get();
  return row ? publicHost(row) : null;
}

export function hostPublicKey(id: string): string | null {
  return database.select({ k: hubHosts.publicKey }).from(hubHosts).where(eq(hubHosts.id, id)).get()?.k ?? null;
}

export function listHosts(): PublicHost[] {
  return database.select().from(hubHosts).orderBy(hubHosts.name).all().map(publicHost);
}

export function renameHost(id: string, name: string): PublicHost | null {
  database.update(hubHosts).set({ name }).where(eq(hubHosts.id, id)).run();
  return getHost(id);
}

export function removeHost(id: string): boolean {
  // Its desktop app loses access with it.
  database.update(hubDevices).set({ revokedAt: Date.now() }).where(and(eq(hubDevices.hostId, id), isNull(hubDevices.revokedAt))).run();
  return database.delete(hubHosts).where(eq(hubHosts.id, id)).returning({ id: hubHosts.id }).all().length > 0;
}

/** What a host said in its `hello`, and that it is now connected. */
export function recordHello(id: string, hello: { version: string; protocolVersion: number; name?: string; agent?: boolean; permissions: HostPermissions; providers: string[] }, status: HostStatus, now = Date.now()): void {
  database.update(hubHosts).set({
    isAgent: hello.agent === true,
    version: hello.version, protocolVersion: hello.protocolVersion, permissions: JSON.stringify(hello.permissions),
    providers: JSON.stringify(hello.providers), status, lastSeenAt: now,
  }).where(eq(hubHosts.id, id)).run();
}

export function setHostPermissions(id: string, permissions: HostPermissions): void {
  database.update(hubHosts).set({ permissions: JSON.stringify(permissions) }).where(eq(hubHosts.id, id)).run();
}

export function setHostStatus(id: string, status: HostStatus, now = Date.now()): void {
  database.update(hubHosts).set({ status, lastSeenAt: now }).where(eq(hubHosts.id, id)).run();
}

/** At boot nothing is linked yet: whatever the last run left as online is not. */
export function markAllHostsOffline(): void {
  database.update(hubHosts).set({ status: 'offline' }).where(eq(hubHosts.status, 'online')).run();
}

// ---------------------------------------------------------------------------
// Audit
// ---------------------------------------------------------------------------

export function audit(actor: string, action: string, hostId: string | null = null, detail?: unknown, now = Date.now()): void {
  database.insert(hubAudit).values({
    at: now, actor, hostId, action, detail: detail === undefined ? null : JSON.stringify(detail),
  }).run();
}

export function recentAudit(limit = 100) {
  return database.select().from(hubAudit).orderBy(desc(hubAudit.at)).limit(limit).all();
}
