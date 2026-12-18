/**
 * Enrolling devices and hosts with codes (docs/hub.md, "Identities").
 *
 * - The first hub start (and `codiby --setup` on the hub) issues a bootstrap
 *   code; the first device redeems it.
 * - An enrolled device creates `device` codes for more devices and `host`
 *   codes for bridges; `codiby --setup` / `codiby --link` on a host redeems one
 *   with the host's public key and gets its `hostId`.
 */

import QRCode from 'qrcode';
import type { HostPermissions } from '../api/scope';
import { hubPublicUrl } from '../config/node';
import { audit, createCode, enrollDevice, enrollHost, hasActiveDevices, redeemCode, type DeviceKind } from './store';

export class EnrollError extends Error {
  constructor(message: string, readonly status = 403) { super(message); }
}

const BAD_CODE = 'Invalid, used or expired code';

/** `codiby://hub?url=…&code=…`: what the bootstrap QR holds and the Android app reads. */
export function enrollmentLink(code: string, url = hubPublicUrl()): string | null {
  if (!url) return null;
  return `codiby://hub?url=${encodeURIComponent(url)}&code=${encodeURIComponent(code)}`;
}

export interface IssuedCode {
  code: string;
  expiresAt: number;
  /** The QR's content, when the hub knows its public URL. */
  link: string | null;
}

export function issueCode(kind: 'bootstrap' | 'device' | 'host', actor: string): IssuedCode {
  const issued = createCode(kind, actor);
  audit(actor, `code.${kind}`);
  return { ...issued, link: kind === 'host' ? null : enrollmentLink(issued.code) };
}

/** The bootstrap code with a QR for the terminal. */
export async function bootstrapBanner(actor = 'hub'): Promise<{ issued: IssuedCode; text: string }> {
  const issued = issueCode('bootstrap', actor);
  const lines = [
    '',
    'Codiby hub: scan this with the Codiby app to enroll your first device,',
    `or type the code ${issued.code} with the hub's address. It works once and expires in 10 minutes.`,
  ];
  if (issued.link) lines.push('', await QRCode.toString(issued.link, { type: 'terminal', small: true }));
  else lines.push('(Set CODIBY_HUB_URL, or publicUrl in config.json, to get a QR.)');
  return { issued, text: lines.join('\n') };
}

/** At boot: a hub with no device yet prints a fresh bootstrap code. */
export async function printBootstrapIfNeeded(print: (text: string) => void): Promise<void> {
  if (hasActiveDevices()) return;
  print((await bootstrapBanner()).text);
}

export function enrollDeviceWithCode(input: { code: string; name: string; kind: DeviceKind; publicKey?: string }) {
  const kind = redeemCode(input.code, ['bootstrap', 'device']);
  if (!kind) throw new EnrollError(BAD_CODE);
  const result = enrollDevice(input);
  audit(`device:${result.device.id}`, 'device.enroll', null, { name: input.name, kind: input.kind, via: kind });
  return result;
}

export function enrollHostWithCode(input: { code: string; name: string; publicKey: string; permissions: HostPermissions }) {
  if (!redeemCode(input.code, ['host'])) throw new EnrollError(BAD_CODE);
  const host = enrollHost(input);
  audit(`host:${host.id}`, 'host.enroll', host.id, { name: input.name });
  return host;
}
