/**
 * Ed25519 keys for hosts and devices (docs/hub.md, "Identities").
 *
 * Keys travel as base64url of their raw 32 bytes, the form the Android app
 * (@noble/curves) produces too. The private key is stored as PKCS#8 PEM.
 */

import { createPrivateKey, createPublicKey, generateKeyPairSync, randomBytes, sign, verify, type KeyObject } from 'crypto';

/** DER prefix of an Ed25519 SubjectPublicKeyInfo; the raw key follows it. */
const SPKI_PREFIX = Buffer.from('302a300506032b6570032100', 'hex');

export interface KeyPair {
  /** Raw public key, base64url. */
  publicKey: string;
  /** PKCS#8 PEM. */
  privateKeyPem: string;
}

export function generateKeyPair(): KeyPair {
  const { publicKey, privateKey } = generateKeyPairSync('ed25519');
  return {
    publicKey: rawPublicKey(publicKey),
    privateKeyPem: privateKey.export({ type: 'pkcs8', format: 'pem' }).toString(),
  };
}

function rawPublicKey(key: KeyObject): string {
  const der = key.export({ type: 'spki', format: 'der' });
  return der.subarray(SPKI_PREFIX.length).toString('base64url');
}

/** The raw public key (base64url) of a PEM private key. */
export function publicKeyOf(privateKeyPem: string): string {
  return rawPublicKey(createPublicKey(createPrivateKey(privateKeyPem)));
}

function publicKeyObject(raw: string): KeyObject | null {
  const bytes = Buffer.from(raw, 'base64url');
  if (bytes.length !== 32) return null;
  return createPublicKey({ key: Buffer.concat([SPKI_PREFIX, bytes]), format: 'der', type: 'spki' });
}

/** Signature of `message` (UTF-8), base64url. */
export function signMessage(privateKeyPem: string, message: string): string {
  return sign(null, Buffer.from(message), createPrivateKey(privateKeyPem)).toString('base64url');
}

/** Whether `sig` is `publicKey`'s signature of `message`. Never throws. */
export function verifyMessage(publicKey: string, message: string, sig: string): boolean {
  try {
    const key = publicKeyObject(publicKey);
    if (!key) return false;
    const bytes = Buffer.from(sig, 'base64url');
    if (bytes.length !== 64) return false;
    return verify(null, Buffer.from(message), key, bytes);
  } catch {
    return false;
  }
}

/** A random value for challenges and ids, base64url. */
export function randomToken(bytes = 32): string {
  return randomBytes(bytes).toString('base64url');
}
