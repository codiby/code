/**
 * The host's side of signed exec (docs/hub.md, "Signed exec"): verify, then
 * run. A command runs only if the approval names this host, is unexpired,
 * was not used before and carries the signature of a device this host trusts
 * (config.json `trustedDevices`) — whoever delivered it, hub included.
 */

import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'fs';
import { homedir } from 'os';
import { join } from 'path';
import { CODIBY_DIR } from '../config/config';
import { loadNodeConfig } from '../config/node';
import { log } from '../lib/logger';
import { checkSignedExec, type SignedExec } from './exec';

const NONCES = join(CODIBY_DIR, 'hub-exec-nonces.json');
const MAX_OUTPUT = 64 * 1024;
const TIMEOUT_MS = 10 * 60_000;

function usedNonces(): Record<string, number> {
  try { return existsSync(NONCES) ? JSON.parse(readFileSync(NONCES, 'utf8')) : {}; } catch { return {}; }
}

function rememberNonce(nonce: string, now: number): void {
  const all = usedNonces();
  all[nonce] = now;
  // Approvals live an hour; a day of nonces is plenty.
  for (const [n, at] of Object.entries(all)) if (now - at > 24 * 3600_000) delete all[n];
  mkdirSync(CODIBY_DIR, { recursive: true });
  writeFileSync(NONCES, JSON.stringify(all), { mode: 0o600 });
}

const clip = (s: string) => (s.length > MAX_OUTPUT ? `${s.slice(0, MAX_OUTPUT)}\n… (cut)` : s);

export type ExecOutcome =
  | { ok: true; exitCode: number | null; stdout: string; stderr: string; timedOut: boolean }
  | { ok: false; status: number; error: string };

export async function runSignedExec(signed: unknown, now = Date.now()): Promise<ExecOutcome> {
  const config = loadNodeConfig();
  if (!config.hub) return { ok: false, status: 409, error: 'This host is not linked to a hub' };
  if (!config.permissions.exec) return { ok: false, status: 403, error: 'This host does not allow commands (exec is off in codiby --setup)' };
  const check = checkSignedExec(signed, config.hub.hostId, config.trustedDevices, (n) => n in usedNonces(), now);
  if (!check.ok) {
    const why = { shape: 'Malformed approval', host: 'Approval is for another host', expired: 'Approval expired', device: 'Signed by a device this host does not trust', signature: 'Bad signature', replay: 'Approval already used' }[check.reason];
    log(`[hub-exec] refused: ${why}`);
    return { ok: false, status: 403, error: why };
  }
  const { approval } = signed as SignedExec;
  rememberNonce(approval.nonce, now);
  log(`[hub-exec] running for ${check.device.name}: ${approval.cmd.slice(0, 200)}`);
  const proc = Bun.spawn(['bash', '-lc', approval.cmd], { cwd: approval.cwd || homedir(), stdout: 'pipe', stderr: 'pipe' });
  let timedOut = false;
  const timer = setTimeout(() => { timedOut = true; proc.kill(); }, TIMEOUT_MS);
  const [stdout, stderr, exitCode] = await Promise.all([new Response(proc.stdout).text(), new Response(proc.stderr).text(), proc.exited]);
  clearTimeout(timer);
  return { ok: true, exitCode, stdout: clip(stdout), stderr: clip(stderr), timedOut };
}
