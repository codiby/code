import { describe, expect, test } from 'bun:test';
import { generateKeyPair } from '../link/keys';
import {
  CODE_TTL_MS, createCode, deviceByToken, enrollDevice, enrollHost, getHost, hasActiveDevices, listHosts,
  normalizeCode, recordHello, redeemCode, revokeDevice,
} from './store';

const perms = { read: true, write: true, control: true, exec: false };

describe('enrollment codes', () => {
  test('look like ABCD-EFGH and avoid ambiguous characters', () => {
    const { code } = createCode('host', null);
    expect(code).toMatch(/^[A-HJ-KM-NP-Z2-9]{4}-[A-HJ-KM-NP-Z2-9]{4}$/);
  });

  test('are single use', () => {
    const { code } = createCode('host', null);
    expect(redeemCode(code, ['host'])).toBe('host');
    expect(redeemCode(code, ['host'])).toBeNull();
  });

  test('ignore case and separators', () => {
    const { code } = createCode('device', null);
    expect(normalizeCode(code.toLowerCase().replace('-', ' '))).toBe(normalizeCode(code));
    expect(redeemCode(code.toLowerCase().replace('-', ''), ['device'])).toBe('device');
  });

  test('expire after ten minutes', () => {
    const now = Date.now();
    const { code } = createCode('host', null, now);
    expect(redeemCode(code, ['host'], now + CODE_TTL_MS + 1)).toBeNull();
  });

  test('only redeem as the kinds asked for', () => {
    const { code } = createCode('host', null);
    expect(redeemCode(code, ['device', 'bootstrap'])).toBeNull();
    expect(redeemCode(code, ['host'])).toBe('host');
  });
});

describe('devices', () => {
  test('a token finds its device until it is revoked', () => {
    const { device, token } = enrollDevice({ name: 'Pixel', kind: 'android', publicKey: generateKeyPair().publicKey });
    expect(hasActiveDevices()).toBe(true);
    expect(deviceByToken(token)?.id).toBe(device.id);
    expect(deviceByToken(token + 'x')).toBeNull();
    expect(revokeDevice(device.id)).toBe(true);
    expect(deviceByToken(token)).toBeNull();
    expect(revokeDevice(device.id)).toBe(false);
  });
});

describe('hosts', () => {
  test('enroll offline and take what hello says', () => {
    const host = enrollHost({ name: 'mac', publicKey: generateKeyPair().publicKey, permissions: perms });
    expect(host.status).toBe('offline');
    recordHello(host.id, { version: '1.2.3', protocolVersion: 1, permissions: { ...perms, write: false }, providers: ['claude'] }, 'online');
    expect(getHost(host.id)).toMatchObject({ status: 'online', version: '1.2.3', providers: ['claude'], permissions: { write: false } });
    expect(listHosts().some((h) => h.id === host.id)).toBe(true);
  });
});
