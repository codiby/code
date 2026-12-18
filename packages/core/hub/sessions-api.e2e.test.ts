/**
 * The hub's session REST API against a real host: an API key, then start,
 * message, rename, archive, read and delete a session by host name; and a
 * message to an offline host is queued.
 */

import { afterAll, beforeAll, describe, expect, test } from 'bun:test';
import { readFileSync } from 'fs';
import { join } from 'path';
import { startTestBridge, type TestBridge } from '../api/test-bridge';

let hub: TestBridge;
let host: TestBridge;
let key = '';

const localCode = async (kind: string) => ((await (await fetch(`${hub.base}/hub/local/codes`, { method: 'POST', body: JSON.stringify({ kind }), headers: { 'content-type': 'application/json' } })).json()) as { code: string }).code;
const api = (path: string, body?: unknown) => fetch(`${hub.base}${path}`, {
  method: body === undefined ? 'GET' : 'POST',
  headers: { authorization: `Bearer ${key}`, 'content-type': 'application/json' },
  body: body === undefined ? undefined : JSON.stringify(body),
});

beforeAll(async () => {
  [hub, host] = await Promise.all([startTestBridge({ role: 'hub' }), startTestBridge()]);
  const phone = await (await fetch(`${hub.base}/hub/devices/enroll`, {
    method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ code: await localCode('device'), name: 'Pixel', kind: 'android' }),
  })).json() as { token: string };
  const res = await fetch(`${hub.base}/devices/api-keys`, { method: 'POST', headers: { authorization: `Bearer ${phone.token}`, 'content-type': 'application/json' }, body: JSON.stringify({ name: 'script' }) });
  expect(res.status).toBe(201);
  key = ((await res.json()) as { token: string }).token;
  const hostToken = readFileSync(join(host.home, 'data', 'ui-mobile-token'), 'utf8').trim();
  await fetch(`${host.base}/hub/link`, {
    method: 'POST', headers: { authorization: `Bearer ${hostToken}`, 'content-type': 'application/json' },
    body: JSON.stringify({ hubUrl: hub.base, code: await localCode('host'), name: 'Mac' }),
  });
  for (let i = 0; i < 50; i++) {
    const { hosts } = await (await api('/hosts')).json() as { hosts: { status: string }[] };
    if (hosts[0]?.status === 'online') break;
    await Bun.sleep(100);
  }
}, 60_000);

afterAll(() => { host?.stop(); hub?.stop(); });

describe('hub session API', () => {
  let id = '';

  test('start a session on a host by name', async () => {
    const res = await api('/sessions', { host: 'mac', cwd: host.home, name: 'desde la API' });
    expect(res.status).toBe(201);
    const s = await res.json() as { id: string; name: string; hostName: string };
    expect(s).toMatchObject({ name: 'desde la API', hostName: 'Mac' });
    id = s.id;
  });

  test('read, rename, archive and list it', async () => {
    expect(((await (await api(`/sessions/Mac/${id}`)).json()) as { name: string }).name).toBe('desde la API');
    expect((await api(`/sessions/Mac/${id}/rename`, { name: 'renombrada' })).status).toBe(200);
    expect((await api(`/sessions/Mac/${id}/archive`, {})).status).toBe(200);
    expect(((await (await api(`/sessions/Mac/${id}`)).json()) as { name: string; status: string })).toMatchObject({ name: 'renombrada', status: 'archived' });
    expect((await api(`/sessions/Mac/${id}/unarchive`, {})).status).toBe(200);
    let listed: { id: string }[] = [];
    for (let i = 0; i < 50 && !listed.some((s) => s.id === id); i++) {
      listed = ((await (await api('/sessions?hostId=Mac&q=renom')).json()) as { sessions: { id: string }[] }).sessions;
      if (!listed.some((s) => s.id === id)) await Bun.sleep(100);
    }
    expect(listed.map((s) => s.id)).toContain(id);
    const page = await api(`/sessions/Mac/${id}/messages?limit=5`);
    expect(page.status).toBe(200);
  });

  test('an unknown host lists the known ones', async () => {
    const res = await api('/sessions/ryzen/x/messages');
    expect(res.status).toBe(404);
    expect(await res.json()).toMatchObject({ hosts: [expect.objectContaining({ name: 'Mac' })] });
  });

  test('delete it', async () => {
    expect((await api(`/sessions/Mac/${id}/delete`, {})).status).toBe(200);
    expect((await api(`/sessions/Mac/${id}`)).status).toBe(404);
  });

  test('a message to an offline host is queued', async () => {
    await host.kill();
    for (let i = 0; i < 50; i++) {
      const { hosts } = await (await api('/hosts')).json() as { hosts: { status: string }[] };
      if (hosts[0]?.status === 'offline') break;
      await Bun.sleep(100);
    }
    const res = await api('/sessions/Mac/abc/messages', { text: 'luego' });
    expect(res.status).toBe(202);
    expect(await res.json()).toMatchObject({ queued: true });
    expect((await api('/sessions/Mac/abc/stop', {})).status).toBe(503);
  });
});
