/**
 * The hub's WhatsApp tools on every host (integrations/comms.ts):
 * this bridge finds the hub's agent bridge, lists its `/comms/tools` and
 * forwards calls to `/comms/call`, through the hub with the host's own
 * device token (link/desktop.ts). The host's agents see them as ordinary
 * codiby-code MCP tools; nothing is installed or logged in on the host.
 */

import type { CallToolResult } from '@modelcontextprotocol/sdk/types.js';
import type { CommsTool } from '../integrations/comms';
import { desktopDevice } from '../link/desktop';
import { log } from '../lib/logger';

interface Remote {
  /** Base URL of the hub agent's API through the hub. */
  base: string;
  token: string;
  tools: CommsTool[];
  reads: Set<string>;
}

const FRESH_MS = 2 * 60_000;
const LIST_TIMEOUT_MS = 2_500;
let cached: { at: number; remote: Remote | null } | null = null;
let inflight: Promise<Remote | null> | null = null;

async function discover(): Promise<Remote | null> {
  const device = desktopDevice();
  if (!device) return null;
  const hub = device.hubUrl.replace(/\/+$/, '');
  const auth = { authorization: `Bearer ${device.token}` };
  const hosts = await fetch(`${hub}/hosts`, { headers: auth, signal: AbortSignal.timeout(LIST_TIMEOUT_MS) }).then(r => (r.ok ? r.json() : null));
  const list = (Array.isArray(hosts) ? hosts : (hosts as { hosts?: unknown[] } | null)?.hosts ?? []) as { id: string; agent?: boolean; status?: string }[];
  const agent = list.find(h => h.agent && h.status === 'online');
  if (!agent) return null;
  const base = `${hub}/hosts/${agent.id}/api`;
  const res = await fetch(`${base}/comms/tools`, { headers: auth, signal: AbortSignal.timeout(LIST_TIMEOUT_MS) });
  if (!res.ok) return null;
  const body = (await res.json()) as { tools?: CommsTool[]; reads?: string[] };
  return { base, token: device.token, tools: body.tools ?? [], reads: new Set(body.reads ?? []) };
}

/** The hub's tools, refreshed every two minutes; the last good list while the hub is slow. */
async function remote(): Promise<Remote | null> {
  if (cached && Date.now() - cached.at < FRESH_MS) return cached.remote;
  inflight ??= discover()
    .then(found => {
      cached = { at: Date.now(), remote: found };
      return found;
    })
    .catch(err => {
      log(`[hub-comms] could not list the hub's tools: ${err instanceof Error ? err.message : err}`);
      cached = { at: Date.now() - FRESH_MS + 20_000, remote: cached?.remote ?? null };
      return cached.remote;
    })
    .finally(() => { inflight = null; });
  return inflight;
}

export async function hubCommsTools(): Promise<CommsTool[]> {
  return (await remote())?.tools ?? [];
}

/** Reads among the hub's tools: they skip the approval card here too. */
export function isHubCommsRead(name: string): boolean {
  return cached?.remote?.reads.has(name) ?? false;
}

export async function callHubCommsTool(name: string, args: Record<string, unknown>): Promise<CallToolResult> {
  const target = await remote();
  if (!target || !target.tools.some(t => t.name === name)) {
    return { content: [{ type: 'text', text: `${name} is not available: the hub's agent is offline or has no ${name.split('_')[0]} set up.` }], isError: true };
  }
  return post(target, name, args);
}

async function post(target: Remote, name: string, payload: Record<string, unknown>): Promise<CallToolResult> {
  const res = await fetch(`${target.base}/comms/call`, {
    method: 'POST',
    headers: { authorization: `Bearer ${target.token}`, 'content-type': 'application/json' },
    body: JSON.stringify({ name, args: payload }),
    signal: AbortSignal.timeout(60_000),
  });
  const body = (await res.json().catch(() => null)) as CallToolResult | { error?: string } | null;
  if (!res.ok || !body || !('content' in body)) {
    return { content: [{ type: 'text', text: (body as { error?: string } | null)?.error ?? `The hub answered ${res.status}` }], isError: true };
  }
  return body;
}

/** Tests only. */
export function resetHubCommsForTest(): void {
  cached = null;
  inflight = null;
}
