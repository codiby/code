/**
 * What this node is and how it reaches the hub: `<CODIBY_DIR>/config.json`,
 * written by `codiby --setup` (scripts/setup.ts) and the `/hub` routes.
 *
 *   { role, providers, hub: { url, hostId }, permissions }
 *
 * `CODIBY_ROLE` overrides the file's role (the hub's Docker image sets it).
 * The host's link key lives next to it in `hub-key.pem` (0600), out of the
 * JSON so the config can be shown without leaking it.
 */

import { chmodSync, existsSync, mkdirSync, readFileSync, renameSync, writeFileSync } from 'fs';
import { join } from 'path';
import { z } from 'zod';
import { DEFAULT_HOST_PERMISSIONS, type HostPermissions } from '../api/scope';
import { generateKeyPair, publicKeyOf, type KeyPair } from '../link/keys';
import { CODIBY_DIR } from './config';

export type NodeRole = 'host' | 'hub';

export const PROVIDER_IDS = ['claude', 'codex', 'opencode', 'antigravity'] as const;
export type ProviderId = typeof PROVIDER_IDS[number];

const permissionsSchema = z.object({
  read: z.boolean(),
  write: z.boolean(),
  control: z.boolean(),
  exec: z.boolean(),
  terminals: z.boolean().default(true),
});

const nodeConfigSchema = z.object({
  role: z.enum(['host', 'hub']).default('host'),
  /** Agents the bridge offers; absent means every installed one (the old behaviour). */
  providers: z.array(z.enum(PROVIDER_IDS)).optional(),
  hub: z.object({ url: z.string().url(), hostId: z.string() }).optional(),
  permissions: permissionsSchema.default(DEFAULT_HOST_PERMISSIONS),
  /**
   * Devices whose signature this host accepts for `exec` (docs/hub.md, "Signed
   * exec"): taken at enrollment, refreshed only by the owner on this machine.
   */
  trustedDevices: z.array(z.object({ id: z.string(), name: z.string(), publicKey: z.string() })).default([]),
  /** Hub only: the address devices and hosts reach it at (for the bootstrap QR). */
  publicUrl: z.string().url().optional(),
});

export type NodeConfig = z.infer<typeof nodeConfigSchema>;

export const NODE_CONFIG_FILE = join(CODIBY_DIR, 'config.json');
export const HUB_KEY_FILE = join(CODIBY_DIR, 'hub-key.pem');

/** The config on disk, with defaults filled in. A missing or broken file reads as the defaults. */
export function loadNodeConfig(): NodeConfig {
  let raw: unknown = {};
  try {
    if (existsSync(NODE_CONFIG_FILE)) raw = JSON.parse(readFileSync(NODE_CONFIG_FILE, 'utf8'));
  } catch {}
  const parsed = nodeConfigSchema.safeParse(raw);
  return parsed.success ? parsed.data : nodeConfigSchema.parse({});
}

/** Merges `patch` into the file (atomic write, 0600) and returns the result. `hub: null` removes the link. */
export function saveNodeConfig(patch: Partial<Omit<NodeConfig, 'hub'>> & { hub?: NodeConfig['hub'] | null }): NodeConfig {
  const { hub, ...rest } = patch;
  const merged: Record<string, unknown> = { ...loadNodeConfig(), ...rest };
  if (hub === null) delete merged.hub;
  else if (hub) merged.hub = hub;
  const next = nodeConfigSchema.parse(merged);
  mkdirSync(CODIBY_DIR, { recursive: true });
  const tmp = `${NODE_CONFIG_FILE}.${process.pid}.tmp`;
  writeFileSync(tmp, JSON.stringify(next, null, 2) + '\n', { mode: 0o600 });
  renameSync(tmp, NODE_CONFIG_FILE);
  return next;
}

/** `CODIBY_ROLE`, else the file's role. */
export function nodeRole(): NodeRole {
  const env = process.env.CODIBY_ROLE;
  if (env === 'hub' || env === 'host') return env;
  return loadNodeConfig().role;
}

export const isHub = () => nodeRole() === 'hub';

/**
 * Agents this bridge offers: config.json's `providers` as `codiby --setup`
 * left it, or every registered one when the file names none.
 */
export function enabledProviders(registered: string[]): string[] {
  const chosen = loadNodeConfig().providers;
  return chosen ? registered.filter((p) => (chosen as string[]).includes(p)) : registered;
}

/** Hub only: `CODIBY_HUB_URL`, else the file's `publicUrl`, without a trailing slash. */
export function hubPublicUrl(): string | null {
  const url = process.env.CODIBY_HUB_URL || loadNodeConfig().publicUrl;
  return url ? url.replace(/\/+$/, '') : null;
}

/** The host's link key pair, created on first use. */
export function loadOrCreateHostKey(): KeyPair {
  try {
    if (existsSync(HUB_KEY_FILE)) {
      const privateKeyPem = readFileSync(HUB_KEY_FILE, 'utf8');
      return { privateKeyPem, publicKey: publicKeyOf(privateKeyPem) };
    }
  } catch {}
  const pair = generateKeyPair();
  mkdirSync(CODIBY_DIR, { recursive: true });
  writeFileSync(HUB_KEY_FILE, pair.privateKeyPem, { mode: 0o600 });
  try { chmodSync(HUB_KEY_FILE, 0o600); } catch {}
  return pair;
}

export type { HostPermissions };
