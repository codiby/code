/**
 * Which configured server a push came from, and how to reach it without the
 * React tree — an Approve tapped on a notification runs in a headless task,
 * with no ServerConfigProvider and no live route probes.
 *
 * FCM gives the phone one token for every host, so the bridge names itself
 * in each push (`host`) and the phone remembers, per server, the host label
 * it registered with.
 */

import AsyncStorage from '@react-native-async-storage/async-storage';

import { loadHubConfig } from '../config/hub';
import { parseServers, type ServerEntry } from '../config/servers';

const REGISTRATIONS_KEY = 'codiby.push.registrations';
/** Written by ServerConfigProvider, without the token (that is in the Keychain). */
const SERVERS_KEY = 'codiby.servers';

export interface HostRegistration {
  readonly serverId: string;
  /** The bridge's host label (`/agent/status` → host). */
  readonly host: string;
  /** This phone's row in the host's device list. */
  readonly deviceId: string;
  /** The FCM token it was registered with — sent as `replacesToken` after a refresh. */
  readonly token: string;
  /** Whether the host had its Firebase key at registration time. */
  readonly configured: boolean;
  readonly at: number;
}

export type Registrations = Readonly<Record<string, HostRegistration>>;

function isRegistration(value: unknown): value is HostRegistration {
  if (typeof value !== 'object' || value === null) {
    return false;
  }
  const r = value as Record<string, unknown>;
  return (
    typeof r.serverId === 'string' &&
    typeof r.host === 'string' &&
    typeof r.deviceId === 'string' &&
    typeof r.token === 'string'
  );
}

export async function loadRegistrations(): Promise<Registrations> {
  try {
    const raw = await AsyncStorage.getItem(REGISTRATIONS_KEY);
    const parsed: unknown = raw === null ? null : JSON.parse(raw);
    if (typeof parsed !== 'object' || parsed === null) {
      return {};
    }
    const out: Record<string, HostRegistration> = {};
    for (const [serverId, value] of Object.entries(parsed)) {
      if (isRegistration(value)) {
        out[serverId] = {
          ...value,
          configured: value.configured === true,
          at: Number(value.at) || 0,
        };
      }
    }
    return out;
  } catch {
    return {};
  }
}

// Registration of several hosts runs in parallel; serialise the
// read-modify-write so two of them never drop each other's entry.
let writing: Promise<unknown> = Promise.resolve();

function mutate(fn: (current: Registrations) => Registrations): Promise<void> {
  const next = writing.then(async () => {
    const current = await loadRegistrations();
    await AsyncStorage.setItem(REGISTRATIONS_KEY, JSON.stringify(fn(current)));
  });
  writing = next.catch(() => undefined);
  return next;
}

export function saveRegistration(
  registration: HostRegistration,
): Promise<void> {
  return mutate(current => ({
    ...current,
    [registration.serverId]: registration,
  }));
}

export function removeRegistration(serverId: string): Promise<void> {
  return mutate(current => {
    const rest: Record<string, HostRegistration> = { ...current };
    delete rest[serverId];
    return rest;
  });
}

/** The hosts the app last saw, with the hub's device token from the Keychain. */
export async function loadServers(): Promise<ServerEntry[]> {
  try {
    const [servers, hub] = await Promise.all([
      AsyncStorage.getItem(SERVERS_KEY).then(parseServers),
      loadHubConfig().catch(() => null),
    ]);
    return (servers ?? []).map(server => ({ ...server, token: hub?.token ?? '' }));
  } catch {
    return [];
  }
}

/** The server id a push from `host` belongs to; with a single agent host, that one. */
export function serverIdForHost(
  host: string,
  registrations: Registrations,
): string | null {
  const all = Object.values(registrations);
  const exact = all.filter(r => r.host === host);
  if (exact.length > 0) {
    return exact[0]!.serverId;
  }
  return all.length === 1 ? all[0]!.serverId : null;
}

export async function serverForHost(host: string): Promise<ServerEntry | null> {
  const [servers, registrations] = await Promise.all([
    loadServers(),
    loadRegistrations(),
  ]);
  // Pushes from the hub name the host by its hostId, which is the server id.
  const direct = servers.find(s => s.id === host);
  if (direct) {
    return direct;
  }
  const serverId = serverIdForHost(host, registrations);
  return servers.find(s => s.id === serverId) ?? null;
}

/** Where to reach the host: through the hub, the only route there is. */
export async function candidateUrls(server: ServerEntry): Promise<string[]> {
  return server.baseUrl ? [server.baseUrl] : [];
}
