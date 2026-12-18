/**
 * The hub's own event stream (docs/hub.md, `GET /events`): what the hosts
 * report (`event` frames), hosts going on and off line, and queue changes,
 * each with its `hostId`. Devices follow it as server-sent events; push
 * (hub/push.ts) listens here too.
 */

import { eq } from 'drizzle-orm';
import { database } from '../database';
import { hubHostSessions } from '../database/schema';

export interface HubEvent {
  /** `host.status`, `queue`, or a host's own event (`sessions`, `approval.requested`…). */
  type: string;
  hostId: string;
  data?: unknown;
  at: number;
}

const listeners = new Set<(e: HubEvent) => void>();

export function onHubEvent(fn: (e: HubEvent) => void): () => void {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

export function publish(type: string, hostId: string, data?: unknown): void {
  const event: HubEvent = { type, hostId, data, at: Date.now() };
  for (const fn of listeners) {
    try { fn(event); } catch {}
  }
}

/** A host's `event` frame: kept where it matters, then passed on. */
export function hostEvent(hostId: string, event: string, data: unknown, now = Date.now()): void {
  if (event === 'sessions' && Array.isArray(data)) {
    const sessions = JSON.stringify(data);
    database.insert(hubHostSessions).values({ hostId, sessions, updatedAt: now })
      .onConflictDoUpdate({ target: hubHostSessions.hostId, set: { sessions, updatedAt: now } }).run();
  }
  publish(event, hostId, data);
}

export function hostSessions(hostId: string): { sessions: Record<string, unknown>[]; updatedAt: number } | null {
  const row = database.select().from(hubHostSessions).where(eq(hubHostSessions.hostId, hostId)).get();
  return row ? { sessions: JSON.parse(row.sessions), updatedAt: row.updatedAt } : null;
}

export function forgetHostSessions(hostId: string): void {
  database.delete(hubHostSessions).where(eq(hubHostSessions.hostId, hostId)).run();
}
