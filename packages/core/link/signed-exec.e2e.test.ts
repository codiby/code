/**
 * Phase 4 of docs/hub.md, "done when": an exec without a valid phone
 * signature is refused by the host even when it comes from the hub.
 */

import { afterAll, beforeAll, describe, expect, test } from 'bun:test';
import { readFileSync } from 'fs';
import { join } from 'path';
import { startTestBridge, type TestBridge } from '../api/test-bridge';
import { generateKeyPair, signMessage } from './keys';

let hub: TestBridge;
let host: TestBridge;
let hostId = '';
const phone = generateKeyPair();
let phoneToken = '';
let phoneId = '';
const stranger = generateKeyPair();
let strangerToken = '';

const call = (token: string, path: string, body?: unknown) => fetch(`${hub.base}${path}`, {
  method: body === undefined ? 'GET' : 'POST',
  headers: { authorization: `Bearer ${token}`, 'content-type': 'application/json' },
  body: body === undefined ? undefined : JSON.stringify(body),
});
const localCode = async (kind: string) => ((await (await fetch(`${hub.base}/hub/local/codes`, { method: 'POST', body: JSON.stringify({ kind }), headers: { 'content-type': 'application/json' } })).json()) as { code: string }).code;
async function enroll(name: string, publicKey: string) {
  return (await (await fetch(`${hub.base}/hub/devices/enroll`, {
    method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ code: await localCode('device'), name, kind: 'android', publicKey }),
  })).json()) as { token: string; deviceId: string };
}

async function waitQueueItem(id: string, ms = 15_000): Promise<any> {
  const until = Date.now() + ms;
  for (;;) {
    const { items } = await (await call(phoneToken, `/hosts/${hostId}/queue`)).json() as any;
    const item = items.find((i: any) => i.id === id);
    if (item && ['delivered', 'failed', 'expired'].includes(item.status)) return item;
    if (Date.now() > until) throw new Error(`queue item ${id} stuck at ${item?.status}`);
    await Bun.sleep(100);
  }
}

async function requestAndSign(token: string, key: { privateKeyPem: string }, cmd: string) {
  const created = await (await call(token, '/approvals', { hostId, cmd, cwd: host.home })).json() as any;
  const signature = signMessage(key.privateKeyPem, created.message);
  const approved = await (await call(token, `/approvals/${created.id}/approve`, { signature })).json() as any;
  return { created, approved, signature };
}

beforeAll(async () => {
  [hub, host] = await Promise.all([startTestBridge({ role: 'hub' }), startTestBridge()]);
  ({ token: phoneToken, deviceId: phoneId } = await enroll('Pixel', phone.publicKey));
  const hostToken = readFileSync(join(host.home, 'data', 'ui-mobile-token'), 'utf8').trim();
  const linked = await (await fetch(`${host.base}/hub/link`, {
    method: 'POST', headers: { authorization: `Bearer ${hostToken}`, 'content-type': 'application/json' },
    body: JSON.stringify({ hubUrl: hub.base, code: await localCode('host'), name: 'mac', permissions: { exec: true } }),
  })).json() as any;
  hostId = linked.hostId;
  // Enrolled after the host linked: the hub knows it, the host does not trust it.
  ({ token: strangerToken } = await enroll('Unknown', stranger.publicKey));
  for (let i = 0; i < 50; i++) {
    if (((await (await call(phoneToken, `/hosts/${hostId}`)).json()) as any).status === 'online') break;
    await Bun.sleep(100);
  }
}, 60_000);

afterAll(() => { host?.stop(); hub?.stop(); });

describe('signed exec', () => {
  test('the host trusts the devices that existed when it enrolled', async () => {
    const { devices } = await (await call(phoneToken, `/hosts/${hostId}/api/hub/trust`)).json() as any;
    expect(devices.map((d: any) => d.id)).toEqual([phoneId]);
  });

  test('a command signed on a trusted phone runs, and its output comes back', async () => {
    const { approved } = await requestAndSign(phoneToken, phone, 'echo hola-exec && pwd');
    expect(approved.status).toBe('approved');
    const item = await waitQueueItem(approved.queueId);
    expect(item.status).toBe('delivered');
    expect(item.result.body).toMatchObject({ ok: true, exitCode: 0 });
    expect(item.result.body.stdout).toContain('hola-exec');
    expect(item.result.body.stdout).toContain(host.home.split('/').pop());
  });

  test('the hub refuses a signature that is not the device\'s', async () => {
    const created = await (await call(phoneToken, '/approvals', { hostId, cmd: 'echo x' })).json() as any;
    const res = await call(phoneToken, `/approvals/${created.id}/approve`, { signature: signMessage(stranger.privateKeyPem, created.message) });
    expect(res.status).toBe(403);
  });

  test('a device the host does not trust is refused by the host, even through the hub', async () => {
    const { approved } = await requestAndSign(strangerToken, stranger, 'echo should-not-run');
    expect(approved.status).toBe('approved'); // the hub has no say
    const item = await waitQueueItem(approved.queueId);
    expect(item.status).toBe('failed');
    expect(item.result.status).toBe(403);
    expect(JSON.stringify(item.result.body)).toContain('does not trust');
  });

  test('an unsigned or replayed exec sent straight through the proxy is refused', async () => {
    const forged = { approval: { hostId, cmd: 'echo forged', cwd: '', expiresAt: Date.now() + 60_000, nonce: 'n1' }, deviceId: phoneId, signature: 'AAAA' };
    const res = await call(phoneToken, `/hosts/${hostId}/api/hub/exec`, forged);
    expect(res.status).toBe(403);
    expect(((await res.json()) as any).error).toBe('Bad signature');

    const { created, signature } = await requestAndSign(phoneToken, phone, 'echo once');
    await waitQueueItem(created.queueId ?? (await (await call(phoneToken, '/approvals')).json() as any).approvals.find((a: any) => a.id === created.id).queueId);
    const replay = await call(phoneToken, `/hosts/${hostId}/api/hub/exec`, { approval: created.approval, deviceId: phoneId, signature });
    expect(replay.status).toBe(403);
    expect(((await replay.json()) as any).error).toBe('Approval already used');
  });

  test('a host that does not allow exec refuses even a good signature', async () => {
    const hostToken = readFileSync(join(host.home, 'data', 'ui-mobile-token'), 'utf8').trim();
    await fetch(`${host.base}/hub/permissions/update`, { method: 'POST', headers: { authorization: `Bearer ${hostToken}`, 'content-type': 'application/json' }, body: JSON.stringify({ exec: false }) });
    const { created, signature } = await requestAndSign(phoneToken, phone, 'echo off');
    const direct = await fetch(`${host.base}/hub/exec`, { method: 'POST', headers: { authorization: `Bearer ${hostToken}`, 'content-type': 'application/json' }, body: JSON.stringify({ approval: created.approval, deviceId: phoneId, signature }) });
    expect(direct.status).toBe(403);
  });
});
