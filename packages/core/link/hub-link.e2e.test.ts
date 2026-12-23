/**
 * Phase 1 of docs/hub.md end to end: a hub and two real host bridges in
 * temporary homes. Enroll a device and both hosts, link them, reach each
 * host's `GET /sessions` and `/ws` through the hub, respect each host's
 * permissions, and see a host go offline when it stops.
 */

import { afterAll, beforeAll, describe, expect, test } from 'bun:test';
import { readFileSync } from 'fs';
import { join } from 'path';
import { startTestBridge, type TestBridge } from '../api/test-bridge';

let hub: TestBridge;
let mac: TestBridge;
let win: TestBridge;
let token = '';
const ids: Record<string, string> = {};

const hubGet = (path: string) => fetch(`${hub.base}${path}`, { headers: { authorization: `Bearer ${token}` } });
const hubPost = (path: string, body: unknown = {}) => fetch(`${hub.base}${path}`, {
  method: 'POST', headers: { authorization: `Bearer ${token}`, 'content-type': 'application/json' }, body: JSON.stringify(body),
});

/** A host's own API, as its owner (the bridge token). */
function hostPost(host: TestBridge, path: string, body: unknown) {
  const hostToken = readFileSync(join(host.home, 'data', 'ui-mobile-token'), 'utf8').trim();
  return fetch(`${host.base}${path}`, {
    method: 'POST', headers: { authorization: `Bearer ${hostToken}`, 'content-type': 'application/json' }, body: JSON.stringify(body),
  });
}

async function linkHost(host: TestBridge, name: string) {
  const { code } = await (await hubPost('/hub/codes', { kind: 'host' })).json() as any;
  const res = await hostPost(host, '/hub/link', { hubUrl: hub.base, code, name });
  expect(res.status).toBe(200);
  const state = await res.json() as any;
  ids[name] = state.hostId;
  for (let i = 0; i < 50; i++) {
    const h = await (await hubGet(`/hosts/${state.hostId}`)).json() as any;
    if (h.status === 'online') return;
    await Bun.sleep(100);
  }
  throw new Error(`${name} never came online`);
}

beforeAll(async () => {
  [hub, mac, win] = await Promise.all([startTestBridge({ role: 'hub' }), startTestBridge(), startTestBridge()]);
  const boot = await (await fetch(`${hub.base}/hub/bootstrap`, { method: 'POST' })).json() as any;
  const enrolled = await (await fetch(`${hub.base}/hub/devices/enroll`, {
    method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ code: boot.code, name: 'Pixel', kind: 'android' }),
  })).json() as any;
  token = enrolled.token;
  await Promise.all([linkHost(mac, 'mac'), linkHost(win, 'win')]);
}, 60_000);

afterAll(() => { mac?.stop(); win?.stop(); hub?.stop(); });

describe('hub link, end to end', () => {
  test('the hub lists both hosts online', async () => {
    const { hosts } = await (await hubGet('/hosts')).json() as any;
    expect(hosts.map((h: any) => [h.name, h.status]).sort()).toEqual([['mac', 'online'], ['win', 'online']]);
  });

  test('GET /sessions reaches each host through the hub', async () => {
    for (const name of ['mac', 'win']) {
      const res = await hubGet(`/hosts/${ids[name]}/api/sessions`);
      expect(res.status).toBe(200);
      expect(Array.isArray(await res.json())).toBe(true);
    }
  });

  test('routes that never leave the host are refused through the hub', async () => {
    const res = await hubGet(`/hosts/${ids.mac}/api/mobile/pair`);
    expect(res.status).toBe(403);
    expect(await res.json()).toMatchObject({ scope: 'local' });
    const link = await hubPost(`/hosts/${ids.mac}/api/hub/unlink`);
    expect(link.status).toBe(403);
  });

  test('the host\'s /ws works through the hub', async () => {
    const ws = new WebSocket(`${hub.base.replace('http', 'ws')}/hosts/${ids.mac}/ws?t=${token}`);
    const messages: any[] = [];
    ws.onmessage = (e) => messages.push(JSON.parse(String(e.data)));
    await new Promise((r) => { ws.onopen = r; });
    for (let i = 0; i < 50 && !messages.some((m) => m.type === 'sessions'); i++) await Bun.sleep(50);
    expect(messages[0]?.type).toBe('welcome');
    // The app builds `<base>/ws` from the host's API base; that works too.
    const viaApi = new WebSocket(`${hub.base.replace('http', 'ws')}/hosts/${ids.mac}/api/ws?t=${token}`);
    const first = await new Promise<any>((resolve) => { viaApi.onmessage = (e) => resolve(JSON.parse(String(e.data))); });
    expect(first.type).toBe('welcome');
    viaApi.close();
    ws.send(JSON.stringify({ type: 'get_sessions' }));
    const before = messages.filter((m) => m.type === 'sessions').length;
    for (let i = 0; i < 50 && messages.filter((m) => m.type === 'sessions').length === before; i++) await Bun.sleep(50);
    expect(messages.filter((m) => m.type === 'sessions').length).toBe(before + 1);

    // Local-only messages (like browser_response) never go through the hub.
    ws.send(JSON.stringify({ type: 'browser_response', requestId: 'r1' }));
    for (let i = 0; i < 50 && !messages.some((m) => m.type === 'hub_refused'); i++) await Bun.sleep(50);
    expect(messages.find((m) => m.type === 'hub_refused')).toMatchObject({ messageType: 'browser_response', scope: 'local' });

    // Terminals are allowed by default, and refused when the host turns `terminals` off.
    expect((await hostPost(mac, '/hub/permissions/update', { terminals: false })).status).toBe(200);
    const termDenied = await hubPost(`/hosts/${ids.mac}/api/sessions/nope/terminals`, {});
    expect(termDenied.status).toBe(403);
    expect(await termDenied.json()).toMatchObject({ scope: 'terminals' });
    ws.send(JSON.stringify({ type: 'terminal_input', procId: 'x', data: 'ls\n' }));
    for (let i = 0; i < 50 && !messages.some((m) => m.type === 'hub_refused' && m.messageType === 'terminal_input'); i++) await Bun.sleep(50);
    expect(messages.find((m) => m.type === 'hub_refused' && m.messageType === 'terminal_input')).toMatchObject({ scope: 'terminals' });
    expect((await hostPost(mac, '/hub/permissions/update', { terminals: true })).status).toBe(200);
    ws.close();
  });

  test('the host\'s dictation socket opens through the hub', async () => {
    const ws = new WebSocket(`${hub.base.replace('http', 'ws')}/hosts/${ids.mac}/api/dictation/ws?sample_rate=16000&t=${token}`);
    const first = await new Promise<any>((resolve, reject) => {
      ws.onmessage = (e) => resolve(JSON.parse(String(e.data)));
      ws.onerror = () => reject(new Error('ws failed'));
      setTimeout(() => reject(new Error('no answer')), 5000);
    });
    // The test host has no Deepgram key: the host itself answers that.
    expect(first).toMatchObject({ type: 'error' });
    expect(first.message).toContain('Deepgram');
    ws.close();
  });

  test('a host that takes away write refuses writes from the hub', async () => {
    expect((await hostPost(win, '/hub/permissions/update', { write: false })).status).toBe(200);
    const res = await hubPost(`/hosts/${ids.win}/api/sessions/nope/stop`);
    expect(res.status).toBe(403);
    expect(await res.json()).toMatchObject({ scope: 'write' });
    await Bun.sleep(100);
    const host = await (await hubGet(`/hosts/${ids.win}`)).json() as any;
    expect(host.permissions.write).toBe(false);
    // Reads still go through.
    expect((await hubGet(`/hosts/${ids.win}/api/sessions`)).status).toBe(200);
  });

  test('the hub lists every host\'s sessions and searches them', async () => {
    const created = await (await hubPost(`/hosts/${ids.mac}/api/sessions`, { name: 'agregada', defer_start: true })).json() as any;
    let listed: any[] = [];
    for (let i = 0; i < 50; i++) {
      listed = ((await (await hubGet('/sessions')).json()) as any).sessions;
      if (listed.some((s) => s.id === created.id)) break;
      await Bun.sleep(100);
    }
    expect(listed.find((s) => s.id === created.id)).toMatchObject({ name: 'agregada', hostId: ids.mac, hostName: 'mac', hostStatus: 'online' });
    const search = await hubGet('/search?q=nada-que-encontrar');
    expect(search.status).toBe(200);
    expect(await search.json()).toMatchObject({ results: [], errors: [] });
  });

  test('a host that stops goes offline and the proxy says so', async () => {
    // Follow the hub's event stream while it happens.
    const events: any[] = [];
    const controller = new AbortController();
    const sse = await fetch(`${hub.base}/events?hostId=${ids.win}&t=${token}`, { signal: controller.signal });
    expect(sse.headers.get('content-type')).toContain('text/event-stream');
    const reader = sse.body!.getReader();
    void (async () => {
      let buf = '';
      try {
        for (;;) {
          const { done, value } = await reader.read();
          if (done) return;
          buf += new TextDecoder().decode(value);
          let i;
          while ((i = buf.indexOf('\n\n')) >= 0) {
            const chunk = buf.slice(0, i);
            buf = buf.slice(i + 2);
            const data = chunk.split('\n').find((l) => l.startsWith('data: '));
            if (data) events.push(JSON.parse(data.slice(6)));
          }
        }
      } catch {}
    })();
    await Bun.sleep(100);
    win.stop();
    let status = '';
    for (let i = 0; i < 50 && status !== 'offline'; i++) {
      status = ((await (await hubGet(`/hosts/${ids.win}`)).json()) as any).status;
      if (status !== 'offline') await Bun.sleep(100);
    }
    expect(status).toBe('offline');
    const res = await hubGet(`/hosts/${ids.win}/api/sessions`);
    expect(res.status).toBe(503);
    expect(await res.json()).toMatchObject({ offline: true });
    // The other host is unaffected.
    expect((await hubGet(`/hosts/${ids.mac}/api/sessions`)).status).toBe(200);
    // Its sessions still show, marked offline; the stream said so too.
    const listed = ((await (await hubGet('/sessions')).json()) as any).hosts;
    expect(listed.find((h: any) => h.id === ids.win).status).toBe('offline');
    expect(events.some((e) => e.type === 'host.status' && e.data.status === 'offline')).toBe(true);
    controller.abort();
  });
});
