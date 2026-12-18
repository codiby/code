/**
 * Configured remote workstations.
 *
 * A "remote" is a named pointer to a Host entry in the user's ~/.ssh/config
 * (the alias) plus the port where a bun bridge server is running on that
 * machine. The actual SSH user, IdentityFile, ProxyJump, etc. all come from
 * ~/.ssh/config — we never re-implement them in the UI.
 *
 * Persistence: ~/.codiby/ui-remotes.json (mirrors ui-sessions.json naming).
 */

import { readFileSync, writeFileSync, mkdirSync, renameSync } from 'fs';
import { join } from 'path';
import { randomUUID } from 'crypto';
import { log, logError } from '../lib/logger';
import { clearRemoteCache } from './remote-sessions-cache';
import { clearRemoteGroups } from './remote-groups-cache';
import { hubRemotes, isHubRemote, pinHubRemote } from './hub-remotes';
import { CODIBY_DIR } from '../config/config';
import type { Remote } from '../types';

export const REMOTES_FILE = join(CODIBY_DIR, 'ui-remotes.json');

/** Palette used when the user picks "Auto" for the color of a new remote.
 *  Kept in sync with GROUP_COLORS in server/mcp.ts and ChatApp.tsx. */
const REMOTE_COLORS = ['blue', 'green', 'amber', 'violet', 'red', 'pink'] as const;

export const remotes = new Map<string, Remote>();

export function loadRemotes() {
  try {
    const data: Remote[] = JSON.parse(readFileSync(REMOTES_FILE, 'utf-8'));
    for (const r of data) {
      remotes.set(r.id, {
        id: r.id,
        name: r.name,
        alias: r.alias,
        bunPort: r.bunPort,
        color: r.color,
        createdAt: r.createdAt,
        hostId: r.hostId,
        serverAlias: r.serverAlias,
        coordination: r.coordination ?? 'off',
        pairingId: r.pairingId,
        ssh: r.ssh,
        wsl: r.wsl,
      });
    }
    log(`[remotes] Loaded ${data.length} remotes`);
  } catch {
    // No file yet — start empty.
  }
}

export function saveRemotes() {
  try {
    mkdirSync(CODIBY_DIR, { recursive: true });
    const temporary = `${REMOTES_FILE}.tmp`;
    writeFileSync(temporary, JSON.stringify([...remotes.values()], null, 2), { mode: 0o600 });
    renameSync(temporary, REMOTES_FILE);
  } catch (e) {
    logError(`[remotes] Failed to save: ${e}`);
    throw e;
  }
}

/** Pick a palette color that isn't already in use, falling back to a hash. */
function pickAutoColor(): string {
  const used = new Set([...remotes.values()].map(r => r.color));
  for (const c of REMOTE_COLORS) {
    if (!used.has(c)) return c;
  }
  // All in use — cycle by count.
  return REMOTE_COLORS[remotes.size % REMOTE_COLORS.length];
}

export type AddRemoteInput = {
  name: string;
  alias: string;
  bunPort?: number;
  color?: string | 'auto';
  serverAlias?: string;
  coordination?: 'off' | 'read' | 'write';
};

export type RemoteValidationError = {
  field: 'name' | 'alias' | 'bunPort' | 'serverAlias' | 'coordination';
  message: string;
};

export function validateRemoteInput(
  input: Partial<AddRemoteInput>,
  ignoreId?: string,
): RemoteValidationError | null {
  if (typeof input.name !== 'string' || !input.name.trim()) {
    return { field: 'name', message: 'Display name is required.' };
  }
  if (typeof input.alias !== 'string' || !input.alias.trim()) {
    return { field: 'alias', message: 'SSH alias is required.' };
  }
  for (const field of ['alias', 'serverAlias'] as const) {
    const alias = input[field];
    if (alias !== undefined && (typeof alias !== 'string' || (alias !== '' && !/^[a-zA-Z0-9_][a-zA-Z0-9_.@:-]*$/.test(alias)))) {
      return { field, message: 'Use a single SSH host alias or user@hostname, without spaces or options.' };
    }
  }
  if (input.coordination !== undefined && !['off', 'read', 'write'].includes(input.coordination)) {
    return { field: 'coordination', message: 'Invalid coordination permission.' };
  }
  if (input.bunPort != null) {
    const p = Number(input.bunPort);
    if (!Number.isInteger(p) || p < 1 || p > 65535) {
      return { field: 'bunPort', message: 'Port must be between 1 and 65535.' };
    }
  }
  for (const existing of remotes.values()) {
    if (ignoreId && existing.id === ignoreId) continue;
    if (existing.name.trim().toLowerCase() === input.name.trim().toLowerCase()) {
      return { field: 'name', message: `Another remote already uses the name "${existing.name}".` };
    }
    if (existing.alias.trim() === input.alias.trim()) {
      return { field: 'alias', message: `Another remote already uses the alias "${existing.alias}".` };
    }
  }
  return null;
}

export function addRemote(input: AddRemoteInput): Remote {
  const err = validateRemoteInput(input);
  if (err) throw new Error(err.message);
  const color = !input.color || input.color === 'auto' ? pickAutoColor() : input.color;
  const remote: Remote = {
    id: `rmt_${randomUUID()}`,
    name: input.name.trim(),
    alias: input.alias.trim(),
    bunPort: Number(input.bunPort ?? 3111),
    color,
    createdAt: Date.now(),
    serverAlias: input.serverAlias || undefined,
    coordination: input.coordination ?? 'off',
  };
  remotes.set(remote.id, remote);
  try { saveRemotes(); } catch (error) { remotes.delete(remote.id); throw error; }
  log(`[remotes] Added ${remote.name} (${remote.alias})`);
  return remote;
}

export function updateRemote(id: string, patch: Partial<AddRemoteInput>): Remote {
  const cur = remotes.get(id);
  if (!cur) throw new Error(`Remote ${id} not found`);
  // A WSL remote's route is baked into its installed start script; reinstall to change it.
  if (cur.wsl) patch = { ...patch, alias: undefined, bunPort: undefined, serverAlias: undefined };
  const merged: AddRemoteInput = {
    name: patch.name ?? cur.name,
    alias: patch.alias ?? cur.alias,
    bunPort: patch.bunPort ?? cur.bunPort,
    color: patch.color ?? cur.color,
    serverAlias: patch.serverAlias ?? cur.serverAlias,
    coordination: patch.coordination ?? cur.coordination,
  };
  const err = validateRemoteInput(merged, id);
  if (err) throw new Error(err.message);
  // Compared as numbers: a client may send the port as a string ("3111"), and
  // that must not count as a change that unpins the remote's identity.
  const bunPort = Number(merged.bunPort ?? cur.bunPort);
  const next: Remote = {
    ...cur,
    name: merged.name.trim(),
    alias: merged.alias.trim(),
    bunPort,
    serverAlias: merged.serverAlias || undefined,
    coordination: merged.coordination ?? 'off',
    hostId: merged.alias !== cur.alias || bunPort !== Number(cur.bunPort) || (merged.serverAlias || undefined) !== cur.serverAlias ? undefined : cur.hostId,
    color: !merged.color || merged.color === 'auto' ? cur.color : merged.color,
  };
  remotes.set(id, next);
  try { saveRemotes(); } catch (error) { remotes.set(id, cur); throw error; }
  log(`[remotes] Updated ${next.name} (${next.alias})`);
  return next;
}

export function removeRemote(id: string): Remote | null {
  const cur = remotes.get(id);
  if (!cur) return null;
  remotes.delete(id);
  try { saveRemotes(); } catch (error) { remotes.set(id, cur); throw error; }
  // Drop the cached session list for this remote — sessions on the remote
  // itself are untouched, but locally we've forgotten about them.
  clearRemoteCache(id);
  clearRemoteGroups(id);
  log(`[remotes] Removed ${cur.name} (${cur.alias})`);
  return cur;
}

export function getRemote(id: string): Remote | null {
  if (isHubRemote(id)) return hubRemotes().find((r) => r.id === id) ?? null;
  return remotes.get(id) ?? null;
}

/** Configured remotes, then the hub's other hosts (network/hub-remotes.ts). */
export function listRemotes(): Remote[] {
  return [...[...remotes.values()].sort((a, b) => a.createdAt - b.createdAt), ...hubRemotes()];
}

/** Bind a configured route to the host actually reached through authenticated SSH. */
export function pinRemoteHost(id: string, hostId: string) {
  if (isHubRemote(id)) return pinHubRemote(id, hostId);
  const remote = remotes.get(id);
  if (!remote) throw new Error('Remote was removed');
  if (remote.hostId && remote.hostId !== hostId) throw new Error('Remote host identity changed; verify and reconfigure the remote');
  if (remote.hostId === hostId) return;
  remote.hostId = hostId;
  try { saveRemotes(); } catch (error) { delete remote.hostId; throw error; }
}

/** Create or refresh the remote for a WSL distro after installing its bridge. One remote per distro. */
export function putWslRemote(input: { distro: string; name: string; bunPort: number; color?: string | 'auto' }): Remote {
  const existing = [...remotes.values()].find(r => r.wsl?.distro === input.distro);
  const draft = { name: input.name, alias: input.distro, bunPort: input.bunPort };
  const err = validateRemoteInput(draft, existing?.id);
  if (err) throw new Error(err.message);
  const remote: Remote = {
    id: existing?.id ?? `rmt_${randomUUID()}`,
    name: input.name.trim(),
    alias: input.distro,
    bunPort: input.bunPort,
    color: !input.color || input.color === 'auto' ? existing?.color ?? pickAutoColor() : input.color,
    createdAt: existing?.createdAt ?? Date.now(),
    // A new port can mean a different bridge; let the next connection pin it again.
    hostId: existing?.bunPort === input.bunPort ? existing.hostId : undefined,
    coordination: existing?.coordination ?? 'off',
    wsl: { distro: input.distro },
  };
  remotes.set(remote.id, remote);
  try { saveRemotes(); } catch (error) {
    if (existing) remotes.set(existing.id, existing); else remotes.delete(remote.id);
    throw error;
  }
  log(`[remotes] ${existing ? 'Updated' : 'Added'} WSL remote ${remote.name} (${input.distro})`);
  return remote;
}

/** Internal pairing transaction; transport paths are generated locally, never accepted from CRUD input. */
export function putPairedRemote(remote: Remote) {
  const previous = remotes.get(remote.id);
  remotes.set(remote.id, remote);
  try { saveRemotes(); } catch (error) {
    if (previous) remotes.set(remote.id, previous); else remotes.delete(remote.id);
    throw error;
  }
}
