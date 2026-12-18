/**
 * The phone asks for open sessions only: what the bridge pushes to it leaves
 * the archived ones out, on its own socket and through the hub, while every
 * other client still gets them all and the archived ones stay one request away.
 */

import { afterAll, beforeAll, expect, test } from 'bun:test';
import { readFileSync } from 'fs';
import { join } from 'path';
import { startTestBridge, type TestBridge } from './test-bridge';

let hub: TestBridge;
let host: TestBridge;
let headers: Record<string, string>;
let phoneToken = '';
let hostId = '';
let openId = '';
let archivedId = '';
const sockets: WebSocket[] = [];

const json = { 'content-type': 'application/json' };
const ids = (list: { id: string }[]) => list.map(s => s.id).sort();

async function until<T>(get: () => T | Promise<T>): Promise<NonNullable<T>> {
  for (let i = 0; i < 150; i++) {
    const value = await Promise.resolve().then(get).catch(() => null);
    if (value) return value as NonNullable<T>;
    await Bun.sleep(100);
  }
  throw new Error('never happened');
}

/** Every session list a socket receives, oldest first. */
function lists(url: string): { id: string }[][] {
  const got: { id: string }[][] = [];
  const ws = new WebSocket(url.replace(/^http/, 'ws'));
  sockets.push(ws);
  ws.onmessage = (e) => {
    const msg = JSON.parse(String(e.data));
    if (msg.type === 'sessions') got.push(msg.sessions);
  };
  return got;
}

const create = async (name: string) =>
  ((await (await fetch(`${host.base}/sessions`, { method: 'POST', headers, body: JSON.stringify({ cwd: host.home, name }) })).json()) as { id: string }).id;
const setStatus = (id: string, status: string) =>
  fetch(`${host.base}/sessions/${id}/update`, { method: 'POST', headers, body: JSON.stringify({ status }) });
const get = async (path: string) => (await fetch(`${host.base}${path}`, { headers })).json() as Promise<any>;

beforeAll(async () => {
  [hub, host] = await Promise.all([startTestBridge({ role: 'hub' }), startTestBridge()]);
  const code = async (kind: string) =>
    ((await (await fetch(`${hub.base}/hub/local/codes`, { method: 'POST', headers: json, body: JSON.stringify({ kind }) })).json()) as { code: string }).code;
  headers = { ...json, authorization: `Bearer ${readFileSync(join(host.home, 'data', 'ui-mobile-token'), 'utf8').trim()}` };
  hostId = ((await (await fetch(`${host.base}/hub/link`, { method: 'POST', headers, body: JSON.stringify({ hubUrl: hub.base, code: await code('host'), name: 'Mac' }) })).json()) as { hostId: string }).hostId;
  phoneToken = ((await (await fetch(`${hub.base}/hub/devices/enroll`, { method: 'POST', headers: json, body: JSON.stringify({ code: await code('device'), name: 'Pixel', kind: 'android' }) })).json()) as { token: string }).token;
  await until(async () => ((await (await fetch(`${hub.base}/hosts/${hostId}`, { headers: { authorization: `Bearer ${phoneToken}` } })).json()) as { status: string }).status === 'online');
  openId = await create('open one');
  archivedId = await create('old one');
  await setStatus(archivedId, 'archived');
}, 90_000);

afterAll(() => {
  for (const ws of sockets) ws.close();
  for (const b of [host, hub]) b?.stop();
});

test('a socket that asks for open sessions never gets the archived ones', async () => {
  const token = headers.authorization!.slice('Bearer '.length);
  const phone = lists(`${host.base}/ws?sessions=open&t=${token}`);
  const desktop = lists(`${host.base}/ws?t=${token}`);
  const viaHub = lists(`${hub.base}/hosts/${hostId}/ws?sessions=open&t=${phoneToken}`);
  await until(() => phone.length && desktop.length && viaHub.length);
  expect(ids(phone[0]!)).toEqual([openId]);
  expect(ids(viaHub[0]!)).toEqual([openId]);
  expect(ids(desktop[0]!)).toEqual([openId, archivedId].sort());

  // And on every change after that: archived goes away, unarchived comes back.
  await setStatus(openId, 'archived');
  await until(() => [phone, viaHub].every(l => l.at(-1)!.length === 0));
  expect(desktop.at(-1)!.length).toBe(2);
  await setStatus(openId, 'open');
  await until(() => [phone, viaHub].every(l => l.at(-1)!.length === 1));
}, 60_000);

test('archived sessions are one request away', async () => {
  expect(ids(await get('/sessions?status=open'))).toEqual([openId]);
  expect(ids(await get('/sessions?status=archived'))).toEqual([archivedId]);
  expect((await get('/sessions')).length).toBe(2);

  const home = await get('/mobile/home?sessions=open');
  expect(ids(home.sessions)).toEqual([openId]);
  expect(home.archivedCount).toBe(1);
  expect(ids((await get('/mobile/home?sessions=archived')).sessions)).toEqual([archivedId]);
  expect((await get('/mobile/home')).sessions.length).toBe(2);
});

test('a list bigger than the flow-control window gets through the hub, and so does what follows', async () => {
  for (let i = 0; i < 6; i++) {
    const id = await create(`big ${i} `.padEnd(60_000, 'x'));
    expect(id).toBeTruthy();
  }
  const viaHub = lists(`${hub.base}/hosts/${hostId}/ws?t=${phoneToken}`);
  await until(() => viaHub.length);
  expect(JSON.stringify(viaHub[0]).length).toBeGreaterThan(256 * 1024);
  await create('after the big one');
  await until(() => viaHub.at(-1)!.length === viaHub[0]!.length + 1);
}, 60_000);
