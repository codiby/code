/**
 * The offline queue (docs/hub.md, "Offline queue"): orders for a host that
 * has no link are kept here and sent over the link, oldest first, when it
 * comes back.
 *
 * | kind           | becomes on the host     | valid for | rule                                  |
 * |----------------|-------------------------|-----------|---------------------------------------|
 * | message        | POST /sessions/:id/messages | 24 h  | fails if the session no longer exists |
 * | session.create | POST /sessions          | 7 days    | until someone cancels it              |
 * | update         | POST /host/update       | 7 days    | the latest one wins                   |
 *
 * Each order carries its id as `x-codiby-command-id`; the host answers a
 * repeated id from its record instead of running it again
 * (link/commands.ts), so an order cut off mid-delivery is retried safely.
 */

import { randomUUID } from 'crypto';
import { and, asc, desc, eq, inArray, lt } from 'drizzle-orm';
import { database } from '../database';
import { hubQueue, type HubQueueRecord } from '../database/schema';
import { log } from '../lib/logger';
import type { SignedExec } from '../link/exec';
import { publish } from './events';
import type { HostLink } from './links';
import { audit } from './store';

export type QueueKind = 'message' | 'session.create' | 'update' | 'exec';
export type QueueStatus = 'queued' | 'delivering' | 'delivered' | 'failed' | 'expired' | 'cancelled';

export const COMMAND_HEADER = 'x-codiby-command-id';

const HOUR = 3600_000;
const TTL: Record<QueueKind, number> = { message: 24 * HOUR, 'session.create': 7 * 24 * HOUR, update: 7 * 24 * HOUR, exec: HOUR };

export type QueueInput =
  | { kind: 'message'; sessionId: string; text?: string; images?: { media_type: string; data: string }[] }
  | { kind: 'session.create'; session: Record<string, unknown> }
  | { kind: 'update' }
  /** Only from an approved, signed request (hub/approvals.ts); valid until the approval expires. */
  | { kind: 'exec'; signed: SignedExec };

export interface QueueItem {
  id: string;
  hostId: string;
  kind: QueueKind;
  summary: string;
  status: QueueStatus;
  createdBy: string;
  createdAt: number;
  expiresAt: number;
  deliveredAt: number | null;
  result: unknown;
  sessionId?: string;
}

export class QueueError extends Error {
  constructor(message: string, readonly status = 400) { super(message); }
}

function view(row: HubQueueRecord): QueueItem {
  const item: QueueItem = {
    id: row.id, hostId: row.hostId, kind: row.kind as QueueKind, summary: row.summary, status: row.status as QueueStatus,
    createdBy: row.createdBy, createdAt: row.createdAt, expiresAt: row.expiresAt, deliveredAt: row.deliveredAt,
    result: row.result ? JSON.parse(row.result) : null,
  };
  const m = row.path.match(/^\/sessions\/([^/]+)\/messages$/);
  if (m) item.sessionId = decodeURIComponent(m[1]!);
  return item;
}

const clip = (s: string, n: number) => (s.length > n ? `${s.slice(0, n - 1)}…` : s);

/** Listeners for queue changes (the hub's `/events` stream). */
const listeners = new Set<(item: QueueItem) => void>();
export function onQueueChange(fn: (item: QueueItem) => void): () => void {
  listeners.add(fn);
  return () => listeners.delete(fn);
}
function changed(row: HubQueueRecord | undefined): void {
  if (!row) return;
  const item = view(row);
  publish('queue', item.hostId, item);
  for (const fn of listeners) { try { fn(item); } catch {} }
}

function update(id: string, patch: Partial<HubQueueRecord>): HubQueueRecord | undefined {
  const rows = database.update(hubQueue).set(patch).where(eq(hubQueue.id, id)).returning().all();
  changed(rows[0]);
  return rows[0];
}

export function enqueue(hostId: string, input: QueueInput, actor: string, now = Date.now()): QueueItem {
  let path: string;
  let body: unknown;
  let summary: string;
  switch (input.kind) {
    case 'message': {
      const text = input.text?.trim() ?? '';
      if (!input.sessionId) throw new QueueError('sessionId is required');
      if (!text && !input.images?.length) throw new QueueError('A message needs text or an image');
      path = `/sessions/${encodeURIComponent(input.sessionId)}/messages`;
      body = { text: input.text ?? '', ...(input.images?.length ? { images: input.images } : {}) };
      summary = clip(text || `${input.images!.length} image(s)`, 120);
      break;
    }
    case 'session.create':
      path = '/sessions';
      body = input.session ?? {};
      summary = `New session${typeof input.session?.name === 'string' ? `: ${input.session.name}` : ''}`;
      break;
    case 'update':
      path = '/host/update';
      body = {};
      summary = 'Update the bridge';
      // The latest update wins: older ones still waiting are dropped.
      for (const old of database.select().from(hubQueue)
        .where(and(eq(hubQueue.hostId, hostId), eq(hubQueue.kind, 'update'), eq(hubQueue.status, 'queued'))).all()) {
        update(old.id, { status: 'cancelled', result: JSON.stringify({ reason: 'superseded' }) });
      }
      break;
    case 'exec':
      path = '/hub/exec';
      body = input.signed;
      summary = clip(`$ ${input.signed.approval.cmd}`, 120);
      break;
    default:
      throw new QueueError('kind must be message, session.create or update');
  }
  const row: HubQueueRecord = {
    id: randomUUID(), hostId, kind: input.kind, path, body: JSON.stringify(body), summary, status: 'queued',
    createdBy: actor, createdAt: now,
    expiresAt: input.kind === 'exec' ? input.signed.approval.expiresAt : now + TTL[input.kind],
    deliveredAt: null, result: null, attempts: 0,
  };
  database.insert(hubQueue).values(row).run();
  audit(actor, `queue.${input.kind}`, hostId, { id: row.id });
  changed(row);
  return view(row);
}

/** A host's orders, newest first: the waiting ones and the last few settled. */
export function listQueue(hostId: string, limit = 50): QueueItem[] {
  return database.select().from(hubQueue).where(eq(hubQueue.hostId, hostId))
    .orderBy(desc(hubQueue.createdAt)).limit(limit).all().map(view);
}

export function cancelQueued(hostId: string, id: string, actor: string): QueueItem | null {
  const rows = database.update(hubQueue).set({ status: 'cancelled', result: JSON.stringify({ reason: 'cancelled' }) })
    .where(and(eq(hubQueue.id, id), eq(hubQueue.hostId, hostId), eq(hubQueue.status, 'queued'))).returning().all();
  if (!rows[0]) return null;
  audit(actor, 'queue.cancel', hostId, { id });
  changed(rows[0]);
  return view(rows[0]);
}

/** Orders cut off mid-delivery go back to waiting (the host dedupes them). All hosts when no id. */
export function requeueInterrupted(hostId?: string): void {
  const where = hostId ? and(eq(hubQueue.hostId, hostId), eq(hubQueue.status, 'delivering')) : eq(hubQueue.status, 'delivering');
  for (const row of database.select().from(hubQueue).where(where).all()) update(row.id, { status: 'queued' });
}

/** Marks the orders past their validity as expired. */
export function expireOld(now = Date.now()): number {
  const rows = database.update(hubQueue).set({ status: 'expired', result: JSON.stringify({ reason: 'expired' }) })
    .where(and(inArray(hubQueue.status, ['queued']), lt(hubQueue.expiresAt, now))).returning().all();
  rows.forEach(changed);
  return rows.length;
}

/** What the host's answer means for the order: delivered, failed, or try again later. */
async function outcome(res: Response): Promise<{ state: 'delivered' | 'failed' | 'retry'; result: unknown }> {
  const text = await res.text().catch(() => '');
  let body: unknown = text;
  try { body = JSON.parse(text); } catch {}
  // 503/504: the link dropped or the host did not answer; it goes again on reconnect.
  if (res.status === 503 || res.status === 504) return { state: 'retry', result: { status: res.status, body } };
  if (!res.ok) return { state: 'failed', result: { status: res.status, body } };
  // POST /sessions/:id/messages answers 200 with ok:false when the session is gone.
  if (body && typeof body === 'object' && (body as { ok?: unknown }).ok === false) return { state: 'failed', result: { status: res.status, body } };
  return { state: 'delivered', result: { status: res.status, body } };
}

const draining = new Set<string>();

/** Sends a host's waiting orders over its link, oldest first. */
export async function deliverQueue(link: HostLink, now = () => Date.now()): Promise<void> {
  const hostId = link.hostId;
  if (draining.has(hostId)) return;
  draining.add(hostId);
  try {
    expireOld(now());
    for (;;) {
      const next = database.select().from(hubQueue)
        .where(and(eq(hubQueue.hostId, hostId), eq(hubQueue.status, 'queued')))
        .orderBy(asc(hubQueue.createdAt)).limit(1).get();
      if (!next) return;
      if (next.expiresAt < now()) {
        update(next.id, { status: 'expired', result: JSON.stringify({ reason: 'expired' }) });
        continue;
      }
      update(next.id, { status: 'delivering', attempts: next.attempts + 1 });
      const res = await link.request({
        method: 'POST', path: next.path, query: '',
        headers: { 'content-type': 'application/json', [COMMAND_HEADER]: next.id },
        body: new TextEncoder().encode(next.body),
      });
      const { state, result } = await outcome(res);
      if (state === 'retry') {
        update(next.id, { status: 'queued' });
        return;
      }
      update(next.id, { status: state, deliveredAt: now(), result: JSON.stringify(result) });
      log(`[hub] queue ${next.id} (${next.kind}) → ${hostId}: ${state}`);
    }
  } finally {
    draining.delete(hostId);
  }
}

/** Every 10 minutes, the orders past their validity expire even if their host never returns. */
export function startQueueSweeper(): () => void {
  const timer = setInterval(() => { try { expireOld(); } catch {} }, 10 * 60_000);
  return () => clearInterval(timer);
}
