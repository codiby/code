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
  test('the host gets its own desktop access with Ed25519 keys over the link', async () => {
    const file = join(a.home, 'data', 'hub-desktop.json');
    await waitFor(async () => existsSync(file), 'the desktop token');
    const desktop = JSON.parse(readFileSync(file, 'utf8')) as {
      token?: string;
      deviceId?: string;
      publicKey?: string;
      privateKeyPem?: string;
    };
    expect(desktop.token).toBeTruthy();
    expect(desktop.deviceId).toBeTruthy();
    expect(desktop.publicKey).toBeTruthy();
    expect(desktop.privateKeyPem).toContain('BEGIN PRIVATE KEY');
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

  test('upgrades the remote proxy and TCP port forwards to direct P2P', async () => {
    // Ensure host B trusts host A's desktop Ed25519 key (handles any link ordering).
    const bToken = readFileSync(join(b.home, 'data', 'ui-mobile-token'), 'utf8').trim();
    const trustRes = await fetch(`${b.base}/hub/trust/refresh`, {
      method: 'POST',
      headers: { authorization: `Bearer ${bToken}` },
    });
    expect(trustRes.status).toBe(200);

    const { port } = await (await fetch(`${a.base}/remote-tunnels/hub_${bHostId}/acquire`, { method: 'POST' })).json() as { port: number };

    // Poll until background WebRTC negotiation upgrades HTTP requests to direct P2P.
    const transport = await waitFor(async () => {
      const res = await fetch(`http://127.0.0.1:${port}/health`);
      return res.headers.get('x-codiby-transport') === 'p2p' ? 'p2p' : null;
    }, 'direct P2P upgrade', 20_000);
    expect(transport).toBe('p2p');

    // /ws now opens directly over the P2P DataChannel.
    const ws = new WebSocket(`ws://127.0.0.1:${port}/ws`);
    const welcome = await new Promise<{ type: string }>((resolve, reject) => {
      ws.onmessage = (e) => resolve(JSON.parse(String(e.data)));
      ws.onerror = () => reject(new Error('p2p ws failed'));
    });
    expect(welcome.type).toBe('welcome');
    ws.close();
  }, 60_000);

  test('forwards a TCP port on host B to localhost on host A through the hub', async () => {
    const bigPayload = 'x'.repeat(350_000);
    const target = Bun.serve({
      hostname: '127.0.0.1',
      port: 0,
      fetch(req) {
        const url = new URL(req.url);
        if (url.pathname === '/big') return new Response(bigPayload);
        return Response.json({ ok: true, path: url.pathname });
      },
    });
    try {
      const remotePort = target.port!;
      const fwdRes = await fetch(`${a.base}/remote-tunnels/hub_${bHostId}/forwards`, {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ remotePort, label: 'dev-server' }),
      });
      expect(fwdRes.status).toBe(200);
      const { localPort } = (await fwdRes.json()) as { localPort: number };
      expect(localPort).toBeGreaterThan(0);

      // Small JSON request over the hub TCP tunnel.
      const small = await (await fetch(`http://127.0.0.1:${localPort}/hello`)).json();
      expect(small).toEqual({ ok: true, path: '/hello' });

      // Large (> CREDIT_WINDOW) payload verifies credit flow control + clean EOF.
      const big = await (await fetch(`http://127.0.0.1:${localPort}/big`)).text();
      expect(big.length).toBe(bigPayload.length);
      expect(big).toBe(bigPayload);

      // Listed in active forwards, then removed cleanly.
      const list = await (await fetch(`${a.base}/remote-tunnels/hub_${bHostId}/forwards`)).json() as { localPort: number; remotePort: number; label?: string }[];
      expect(list).toContainEqual({ localPort, remotePort, label: 'dev-server' });

      const rm = await fetch(`${a.base}/remote-tunnels/hub_${bHostId}/forwards/remove?localPort=${localPort}&remotePort=${remotePort}`, { method: 'POST' });
      expect(rm.status).toBe(200);
      const after = await (await fetch(`${a.base}/remote-tunnels/hub_${bHostId}/forwards`)).json() as unknown[];
      expect(after).toEqual([]);
    } finally {
      target.stop(true);
    }
  }, 60_000);
});
