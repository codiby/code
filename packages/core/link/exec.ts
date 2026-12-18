/**
 * Signed `exec` (docs/hub.md, "Signed exec"). A command runs on a host only
 * with an approval signed by one of the owner's devices that the host trusts;
 * the hub carries it but cannot make one, so a compromised hub cannot run
 * commands.
 *
 * The signed message is a fixed text, the command last (it may hold
 * newlines):
 *
 *   codiby-exec:v1\n<hostId>\n<cwd>\n<expiresAt>\n<nonce>\n<cmd>
 *
 * The Android app builds the same text (packages/mobile/src/config/hub.ts).
 */

import { verifyMessage } from './keys';

export interface ExecApproval {
  hostId: string;
  cmd: string;
  /** Absolute folder; empty for the host's home. */
  cwd: string;
  expiresAt: number;
  nonce: string;
}

export interface SignedExec {
  approval: ExecApproval;
  deviceId: string;
  /** Ed25519 over `execMessage(approval)`, base64url. */
  signature: string;
}

export const EXEC_TTL_MS = 3600_000;

export function execMessage(a: ExecApproval): string {
  return `codiby-exec:v1\n${a.hostId}\n${a.cwd}\n${a.expiresAt}\n${a.nonce}\n${a.cmd}`;
}

export interface TrustedDevice {
  id: string;
  name: string;
  publicKey: string;
}

export type ExecCheck =
  | { ok: true; device: TrustedDevice }
  | { ok: false; reason: 'host' | 'expired' | 'device' | 'signature' | 'replay' | 'shape' };

/** Whether `signed` may run on host `hostId` now, against the devices it trusts. */
export function checkSignedExec(
  signed: unknown,
  hostId: string,
  trusted: TrustedDevice[],
  usedNonce: (nonce: string) => boolean,
  now = Date.now(),
): ExecCheck {
  const s = signed as SignedExec;
  const a = s?.approval;
  if (!a || typeof a.cmd !== 'string' || typeof a.hostId !== 'string' || typeof a.nonce !== 'string'
    || typeof a.cwd !== 'string' || typeof a.expiresAt !== 'number' || typeof s.signature !== 'string' || typeof s.deviceId !== 'string') {
    return { ok: false, reason: 'shape' };
  }
  if (a.hostId !== hostId) return { ok: false, reason: 'host' };
  if (a.expiresAt < now || a.expiresAt > now + EXEC_TTL_MS + 60_000) return { ok: false, reason: 'expired' };
  const device = trusted.find((d) => d.id === s.deviceId);
  if (!device) return { ok: false, reason: 'device' };
  if (!verifyMessage(device.publicKey, execMessage(a), s.signature)) return { ok: false, reason: 'signature' };
  if (usedNonce(a.nonce)) return { ok: false, reason: 'replay' };
  return { ok: true, device };
}
