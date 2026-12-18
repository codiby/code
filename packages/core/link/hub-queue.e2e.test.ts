/**
 * Phase 2 of docs/hub.md, "done when": a message to a powered-off host is
 * delivered when it comes back. A hub and one real host in a temporary home.
 */

import { afterAll, beforeAll, describe, expect, test } from 'bun:test';
import { readFileSync } from 'fs';
import { join } from 'path';
import { startTestBridge, type TestBridge } from '../api/test-bridge';

let hub: TestBridge;
let host: TestBridge;
let token = '';
let hostId = '';
let sessionId = '';

const auth = () => ({ authorization: `Bearer ${token}`, 'content-type': 'application/json' });
const hubGet = (path: string) => fetch(`${hub.base}${path}`, { headers: auth() });
const hubPost = (path: string, body: unknown = {}) => fetch(`${hub.base}${path}`, { method: 'POST', headers: auth(), body: JSON.stringify(body) });

async function hostStatus(): Promise<string> {
  return ((await (await hubGet(`/hosts/${hostId}`)).json()) as { status: string }).status;
}

async function waitFor(check: () => Promise<boolean>, what: string, ms = 10_000): Promise<void> {
  const until = Date.now() + ms;
  while (Date.now() < until) {
    if (await check()) return;
    await Bun.sleep(100);
  }
  throw new Error(`timed out waiting for ${what}`);
}

beforeAll(async () => {
  [hub, host] = await Promise.all([startTestBridge({ role: 'hub' }), startTestBridge()]);
  const boot = await (await fetch(`${hub.base}/hub/bootstrap`, { method: 'POST' })).json() as { code: string };
  token = ((await (await fetch(`${hub.base}/hub/devices/enroll`, {
    method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ code: boot.code, name: 'Pixel', kind: 'android' }),
  })).json()) as { token: string }).token;
  const { code } = await (await hubPost('/hub/codes', { kind: 'host' })).json() as { code: string };
  const hostToken = readFileSync(join(host.home, 'data', 'ui-mobile-token'), 'utf8').trim();
  const linked = await (await fetch(`${host.base}/hub/link`, {
    method: 'POST', headers: { authorization: `Bearer ${hostToken}`, 'content-type': 'application/json' },
    body: JSON.stringify({ hubUrl: hub.base, code, name: 'mac' }),
  })).json() as { hostId: string };
  hostId = linked.hostId;
  await waitFor(async () => (await hostStatus()) === 'online', 'the host to link');
  const created = await (await hubPost(`/hosts/${hostId}/api/sessions`, { name: 'queued', defer_start: true })).json() as { id: string };
  sessionId = created.id;
}, 60_000);

afterAll(() => { host?.stop(); hub?.stop(); });

describe('offline queue, end to end', () => {
  test('a message to a powered-off host is delivered when it comes back', async () => {
    const sessionNow = async () => ((await (await hubGet(`/hosts/${hostId}/api/sessions`)).json()) as { id: string; last_sent_at: number }[])
      .find((x) => x.id === sessionId)!;
    const before = (await sessionNow()).last_sent_at;
    await host.kill();
    await waitFor(async () => (await hostStatus()) === 'offline', 'the host to go offline');

    // The app sends as usual; the hub keeps it.
    const res = await hubPost(`/hosts/${hostId}/api/sessions/${sessionId}/messages`, { text: 'hola desde la cola' });
    expect(res.status).toBe(202);
    const { item } = await res.json() as { item: { id: string; status: string; sessionId: string } };
    expect(item).toMatchObject({ status: 'queued', sessionId });

    // An order nobody wants any more can be cancelled while it waits.
    const extra = await (await hubPost(`/hosts/${hostId}/queue`, { kind: 'message', sessionId, text: 'no mandar' })).json() as { id: string };
    expect((await hubPost(`/hosts/${hostId}/queue/${extra.id}/cancel`)).status).toBe(200);

    host = await startTestBridge({ home: host.home });
    await waitFor(async () => (await hostStatus()) === 'online', 'the host to come back', 20_000);
    await waitFor(async () => {
      const { items } = await (await hubGet(`/hosts/${hostId}/queue`)).json() as { items: { id: string; status: string }[] };
      return items.find((i) => i.id === item.id)?.status === 'delivered';
    }, 'the queued message to be delivered', 20_000);

    const { items } = await (await hubGet(`/hosts/${hostId}/queue`)).json() as { items: { id: string; status: string }[] };
    expect(items.find((i) => i.id === extra.id)?.status).toBe('cancelled');

    // It reached the session: the host started a turn with it (the history
    // itself comes from Claude's transcript, which a test home has no login for).
    expect((await sessionNow()).last_sent_at).toBeGreaterThan(before);
    // The host keeps the order's answer, so a retry would not send it twice.
    const record = readFileSync(join(host.home, 'data', 'hub-commands.json'), 'utf8');
    expect(record).toContain(item.id);
    expect(record).not.toContain(extra.id);
  }, 60_000);

  test('a message to a session that no longer exists fails instead of waiting forever', async () => {
    const item = await (await hubPost(`/hosts/${hostId}/queue`, { kind: 'message', sessionId: 'gone', text: 'x' })).json() as { id: string };
    await waitFor(async () => {
      const { items } = await (await hubGet(`/hosts/${hostId}/queue`)).json() as { items: { id: string; status: string }[] };
      return items.find((i) => i.id === item.id)?.status === 'failed';
    }, 'the order to fail');
  });
});
