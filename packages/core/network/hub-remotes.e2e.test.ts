/**
 * Phase 6 of docs/hub.md: the desktop app reaches the other hosts through the
 * hub. Host A gets a desktop device over its link, lists host B as a remote,
 * and opens it through a local proxy like an SSH tunnel.
 */

import { afterAll, beforeAll, describe, expect, test } from 'bun:test';
import { existsSync, readFileSync } from 'fs';
import { join } from 'path';
import { startTestBridge, type TestBridge } from '../api/test-bridge';

let hub: TestBridge;
let a: TestBridge;
let b: TestBridge;
let bHostId = '';

const localCode = async (kind: string) => ((await (await fetch(`${hub.base}/hub/local/codes`, { method: 'POST', body: JSON.stringify({ kind }), headers: { 'content-type': 'application/json' } })).json()) as { code: string }).code;
async function link(host: TestBridge, name: string): Promise<string> {
  const token = readFileSync(join(host.home, 'data', 'ui-mobile-token'), 'utf8').trim();
  const res = await fetch(`${host.base}/hub/link`, {
    method: 'POST', headers: { authorization: `Bearer ${token}`, 'content-type': 'application/json' },
    body: JSON.stringify({ hubUrl: hub.base, code: await localCode('host'), name }),
  });
  return ((await res.json()) as { hostId: string }).hostId;
}
async function waitFor<T>(fn: () => Promise<T | null | undefined | false>, what: string, ms = 15_000): Promise<T> {
  const until = Date.now() + ms;
  for (;;) {
    const v = await fn().catch(() => null);
    if (v) return v as T;
    if (Date.now() > until) throw new Error(`timed out: ${what}`);
    await Bun.sleep(150);
  }
}

beforeAll(async () => {
  [hub, a, b] = await Promise.all([startTestBridge({ role: 'hub' }), startTestBridge(), startTestBridge()]);
  await link(a, 'Mac');
  bHostId = await link(b, 'Windows');
}, 60_000);

afterAll(() => { a?.stop(); b?.stop(); hub?.stop(); });

describe('hub hosts as desktop remotes', () => {
  test('the host gets its own desktop access over the link', async () => {
    await waitFor(async () => existsSync(join(a.home, 'data', 'hub-desktop.json')), 'the desktop token');
    const devices = await (await fetch(`${a.base}/remotes`)).json();
    void devices;
  });

  test('the other host shows up as a remote and opens through a local proxy', async () => {
    const remote = await waitFor(async () => {
      const list = await (await fetch(`${a.base}/remotes`)).json() as { id: string; name: string; hub?: unknown }[];
      return list.find((r) => r.id === `hub_${bHostId}`);
    }, 'the hub remote', 40_000);
    expect(remote).toMatchObject({ name: 'Windows' });

    const { port } = await (await fetch(`${a.base}/remote-tunnels/hub_${bHostId}/acquire`, { method: 'POST' })).json() as { port: number };
    expect(port).toBeGreaterThan(0);
    const sessions = await (await fetch(`http://127.0.0.1:${port}/sessions`)).json();
    expect(Array.isArray(sessions)).toBe(true);
    const host = await (await fetch(`http://127.0.0.1:${port}/host`)).json() as { hostId: string };
    const bIdentity = await (await fetch(`${b.base}/host`)).json() as { hostId: string };
    expect(host.hostId).toBe(bIdentity.hostId);

    const ws = new WebSocket(`ws://127.0.0.1:${port}/ws`);
    const first = await new Promise<{ type: string }>((resolve, reject) => {
      ws.onmessage = (e) => resolve(JSON.parse(String(e.data)));
      ws.onerror = () => reject(new Error('ws failed'));
    });
    expect(first.type).toBe('welcome');
    ws.close();
  }, 60_000);
});
