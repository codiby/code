/**
 * This bridge's one hub link: started at boot when config.json names a hub,
 * and created, dropped or re-permissioned by the `/hub` routes and
 * `codiby --setup`.
 */

import { hostname } from 'os';
import type { HostPermissions } from '../api/scope';
import { loadNodeConfig, loadOrCreateHostKey, saveNodeConfig } from '../config/node';
import { log } from '../lib/logger';
import { onApproval } from '../agent/registry';
import { HubLinkClient, type LinkedBridge } from './client';
import { P2PHost } from './p2p';
import { desktopRequest, saveDesktopDevice } from './desktop';
import { emitHostEvent } from './events';
import type { TrustedDevice } from './exec';

let bridge: LinkedBridge | null = null;
let client: HubLinkClient | null = null;
let p2p: P2PHost | null = null;

export class LinkError extends Error {
  constructor(message: string, readonly status = 502) { super(message); }
}

export interface HubLinkState {
  linked: boolean;
  connected: boolean;
  hubUrl: string | null;
  hostId: string | null;
  permissions: HostPermissions;
  lastError: string | null;
}

export function hubLinkState(): HubLinkState {
  const config = loadNodeConfig();
  return {
    linked: !!config.hub,
    connected: client?.status.connected ?? false,
    hubUrl: config.hub?.url ?? null,
    hostId: config.hub?.hostId ?? null,
    permissions: config.permissions,
    lastError: client?.status.lastError ?? null,
  };
}

function startClient(): void {
  client?.stop();
  client = null;
  const config = loadNodeConfig();
  if (!bridge || !config.hub) return;
  client = new HubLinkClient(bridge, {
    hubUrl: config.hub.url,
    hostId: config.hub.hostId,
    privateKeyPem: loadOrCreateHostKey().privateKeyPem,
    permissions: config.permissions,
  });
  // Direct channels: the hub only relays their signalling over this link.
  const link = client;
  p2p?.closeAll();
  p2p = new P2PHost(bridge, (frame) => link.send(frame));
  const host = p2p;
  client.onSignal = (frame) => {
    if (frame.t === 'device.issued') return saveDesktopDevice(frame.token, frame.deviceId);
    void host.handle(frame);
  };
  client.onWelcome = () => {
    const ask = desktopRequest();
    if (ask) link.send(ask);
  };
  client.start();
}

/** At boot (index.ts): remember the bridge and link if a hub is configured. */
export function startHubLink(linked: LinkedBridge): void {
  bridge = linked;
  // Every session's permission requests reach the hub (and from there, the phone).
  onApproval({
    onRequested: (e) => emitHostEvent('approval.requested', {
      requestId: e.requestId, sessionId: e.sessionId, sessionName: e.sessionName,
      toolName: e.toolName, title: e.title, summary: e.summary,
    }),
    onResolved: (e) => emitHostEvent('approval.resolved', { requestId: e.requestId, allow: e.allow, via: e.via }),
  });
  if (loadNodeConfig().hub) {
    log(`[hub-link] connecting to ${loadNodeConfig().hub!.url}`);
    startClient();
  }
}

/** Redeems a host code at `hubUrl` and links to it. */
export async function linkToHub(input: { hubUrl: string; code: string; name?: string; permissions?: Partial<HostPermissions> }): Promise<HubLinkState> {
  const hubUrl = input.hubUrl.replace(/\/+$/, '');
  const config = loadNodeConfig();
  const permissions = { ...config.permissions, ...input.permissions };
  const key = loadOrCreateHostKey();
  let res: Response;
  try {
    res = await fetch(`${hubUrl}/hub/enroll`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ code: input.code, name: input.name || hostname(), publicKey: key.publicKey, permissions }),
      signal: AbortSignal.timeout(15_000),
    });
  } catch (err) {
    throw new LinkError(`Cannot reach the hub at ${hubUrl}: ${err instanceof Error ? err.message : err}`);
  }
  const body = await res.json().catch(() => ({})) as { hostId?: string; error?: string; devices?: TrustedDevice[] };
  if (!res.ok || !body.hostId) throw new LinkError(body.error || `The hub answered ${res.status}`);
  saveNodeConfig({ hub: { url: hubUrl, hostId: body.hostId }, permissions, trustedDevices: body.devices ?? [] });
  startClient();
  return hubLinkState();
}

export function unlinkFromHub(): HubLinkState {
  p2p?.closeAll();
  p2p = null;
  client?.stop();
  client = null;
  saveNodeConfig({ hub: null });
  return hubLinkState();
}

export function updateHubPermissions(patch: Partial<HostPermissions>): HubLinkState {
  const permissions = { ...loadNodeConfig().permissions, ...patch };
  saveNodeConfig({ permissions });
  client?.setPermissions(permissions);
  return hubLinkState();
}

/** Waits until the link is up (tests, `codiby --setup`'s check). */
export async function waitForHubLink(timeoutMs = 10_000): Promise<boolean> {
  const until = Date.now() + timeoutMs;
  while (Date.now() < until) {
    if (client?.status.connected) return true;
    await Bun.sleep(100);
  }
  return false;
}

/** The hub's current device keys become the ones this host trusts (the owner asks, on this machine). */
export async function refreshTrustedDevices(): Promise<TrustedDevice[]> {
  const hub = loadNodeConfig().hub;
  if (!hub) throw new LinkError('Not linked to a hub', 409);
  const res = await fetch(`${hub.url}/hub/device-keys`, { signal: AbortSignal.timeout(15_000) }).catch(() => null);
  if (!res?.ok) throw new LinkError(`Cannot read the hub's device keys`);
  const { devices } = await res.json() as { devices: TrustedDevice[] };
  saveNodeConfig({ trustedDevices: devices });
  return devices;
}
