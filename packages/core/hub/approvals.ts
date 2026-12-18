/**
 * Signed exec on the hub (docs/hub.md, "Signed exec"): a request to run a
 * command on a host waits here until one of the owner's devices signs it.
 * The hub checks the signature against the key the device enrolled with,
 * then queues it for the host, which checks it again against the devices it
 * trusts and only then runs it.
 */

import { randomBytes, randomUUID } from 'crypto';
import { and, desc, eq, lt } from 'drizzle-orm';
import { database } from '../database';
import { hubApprovals, type HubApprovalRecord } from '../database/schema';
import { EXEC_TTL_MS, execMessage, type ExecApproval } from '../link/exec';
import { verifyMessage } from '../link/keys';
import { publish } from './events';
import { getLink } from './links';
import { deliverQueue, enqueue } from './queue';
import { audit, devicePublicKey, getHost } from './store';

export class ApprovalError extends Error {
  constructor(message: string, readonly status = 400) { super(message); }
}

export interface ApprovalView {
  id: string;
  hostId: string;
  hostName: string | null;
  cmd: string;
  cwd: string;
  status: string;
  requestedBy: string;
  createdAt: number;
  expiresAt: number;
  decidedAt: number | null;
  queueId: string | null;
  /** The exact fields a device signs, and the text it signs. */
  approval: ExecApproval;
  message: string;
}

function view(r: HubApprovalRecord): ApprovalView {
  const approval: ExecApproval = { hostId: r.hostId, cmd: r.cmd, cwd: r.cwd, expiresAt: r.expiresAt, nonce: r.nonce };
  return {
    id: r.id, hostId: r.hostId, hostName: getHost(r.hostId)?.name ?? null, cmd: r.cmd, cwd: r.cwd, status: r.status,
    requestedBy: r.requestedBy, createdAt: r.createdAt, expiresAt: r.expiresAt, decidedAt: r.decidedAt, queueId: r.queueId,
    approval, message: execMessage(approval),
  };
}

function changed(r: HubApprovalRecord | undefined): ApprovalView | null {
  if (!r) return null;
  const v = view(r);
  publish('approval.exec', r.hostId, v);
  return v;
}

export function requestExec(input: { hostId: string; cmd: string; cwd?: string | null }, actor: string, now = Date.now()): ApprovalView {
  if (!getHost(input.hostId)) throw new ApprovalError('Host not found', 404);
  const cmd = input.cmd?.trim();
  if (!cmd) throw new ApprovalError('cmd is required');
  if (cmd.length > 4_000) throw new ApprovalError('cmd is too long');
  const row: HubApprovalRecord = {
    id: randomUUID(), hostId: input.hostId, cmd, cwd: input.cwd?.trim() ?? '', nonce: randomBytes(16).toString('base64url'),
    status: 'pending', requestedBy: actor, createdAt: now, expiresAt: now + EXEC_TTL_MS,
    decidedAt: null, deviceId: null, signature: null, queueId: null,
  };
  database.insert(hubApprovals).values(row).run();
  audit(actor, 'exec.request', input.hostId, { id: row.id, cmd });
  return changed(row)!;
}

export function expireApprovals(now = Date.now()): void {
  database.update(hubApprovals).set({ status: 'expired' })
    .where(and(eq(hubApprovals.status, 'pending'), lt(hubApprovals.expiresAt, now))).run();
}

export function listApprovals(limit = 50): ApprovalView[] {
  expireApprovals();
  return database.select().from(hubApprovals).orderBy(desc(hubApprovals.createdAt)).limit(limit).all().map(view);
}

function pending(id: string, now: number): HubApprovalRecord {
  expireApprovals(now);
  const row = database.select().from(hubApprovals).where(eq(hubApprovals.id, id)).get();
  if (!row) throw new ApprovalError('Approval not found', 404);
  if (row.status !== 'pending') throw new ApprovalError(`Already ${row.status}`, 409);
  return row;
}

/** A device's signature: checked against its enrolled key, then queued for the host. */
export function approveExec(id: string, deviceId: string, signature: string, now = Date.now()): ApprovalView {
  const row = pending(id, now);
  const key = devicePublicKey(deviceId);
  if (!key) throw new ApprovalError('This device has no signing key; enroll it again', 403);
  const approval: ExecApproval = { hostId: row.hostId, cmd: row.cmd, cwd: row.cwd, expiresAt: row.expiresAt, nonce: row.nonce };
  if (!verifyMessage(key, execMessage(approval), signature)) throw new ApprovalError('Bad signature', 403);
  const item = enqueue(row.hostId, { kind: 'exec', signed: { approval, deviceId, signature } }, `device:${deviceId}`);
  const updated = database.update(hubApprovals).set({ status: 'approved', decidedAt: now, deviceId, signature, queueId: item.id })
    .where(eq(hubApprovals.id, id)).returning().all();
  audit(`device:${deviceId}`, 'exec.approve', row.hostId, { id });
  const link = getLink(row.hostId);
  if (link) void deliverQueue(link).catch(() => {});
  return changed(updated[0])!;
}

export function denyExec(id: string, deviceId: string, now = Date.now()): ApprovalView {
  pending(id, now);
  const updated = database.update(hubApprovals).set({ status: 'denied', decidedAt: now, deviceId })
    .where(eq(hubApprovals.id, id)).returning().all();
  audit(`device:${deviceId}`, 'exec.deny', updated[0]!.hostId, { id });
  return changed(updated[0])!;
}
