import { afterAll, beforeEach, describe, expect, test } from 'bun:test';
import { existsSync, rmSync, statSync, writeFileSync } from 'fs';
import { HUB_KEY_FILE, NODE_CONFIG_FILE, loadNodeConfig, loadOrCreateHostKey, nodeRole, saveNodeConfig } from './node';

// test-preload points CODIBY_DATA_DIR at a throwaway folder.
beforeEach(() => {
  rmSync(NODE_CONFIG_FILE, { force: true });
  delete process.env.CODIBY_ROLE;
});
afterAll(() => { rmSync(NODE_CONFIG_FILE, { force: true }); rmSync(HUB_KEY_FILE, { force: true }); });

describe('node config', () => {
  test('defaults to a host with the default permissions', () => {
    expect(loadNodeConfig()).toEqual({ role: 'host', permissions: { read: true, write: true, control: true, exec: false, terminals: true }, trustedDevices: [] });
  });

  test('saves, merges and removes the hub link', () => {
    saveNodeConfig({ providers: ['claude', 'codex'] });
    saveNodeConfig({ hub: { url: 'https://hub.example.com', hostId: 'h1' } });
    expect(loadNodeConfig()).toMatchObject({ providers: ['claude', 'codex'], hub: { hostId: 'h1' } });
    expect(statSync(NODE_CONFIG_FILE).mode & 0o777).toBe(0o600);
    saveNodeConfig({ hub: null });
    expect(loadNodeConfig().hub).toBeUndefined();
    expect(loadNodeConfig().providers).toEqual(['claude', 'codex']);
  });

  test('a broken file reads as the defaults', () => {
    writeFileSync(NODE_CONFIG_FILE, '{ nope');
    expect(loadNodeConfig().role).toBe('host');
  });

  test('CODIBY_ROLE overrides the file', () => {
    saveNodeConfig({ role: 'host' });
    process.env.CODIBY_ROLE = 'hub';
    expect(nodeRole()).toBe('hub');
  });

  test('the host key is created once and kept', () => {
    rmSync(HUB_KEY_FILE, { force: true });
    const a = loadOrCreateHostKey();
    expect(existsSync(HUB_KEY_FILE)).toBe(true);
    expect(loadOrCreateHostKey().publicKey).toBe(a.publicKey);
  });
});
