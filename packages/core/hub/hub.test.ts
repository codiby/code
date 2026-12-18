/**
 * The hub process over HTTP and WebSockets, with a scripted host on the
 * other end of the link (the real host client is covered in link/).
 */

import { afterAll, beforeAll, describe, expect, test } from 'bun:test';
import { startTestBridge, type TestBridge } from '../api/test-bridge';
import { generateKeyPair } from '../link/keys';
import { PROTOCOL_VERSION, decodeFrame, encodeFrame, signAuth, type Frame } from '../link/protocol';

let hub: TestBridge;
let token = '';
const hostKey = generateKeyPair();
let hostId = '';
const perms = { read: true, write: true, control: true, exec: false };

const post = (path: string, body: unknown, auth = true) => fetch(`${hub.base}${path}`, {
  method: 'POST',
  headers: { 'content-type': 'application/json', ...(auth ? { authorization: `Bearer ${token}` } : {}) },
  body: JSON.stringify(body),
});
const get = (path: string) => fetch(`${hub.base}${path}`, { headers: { authorization: `Bearer ${token}` } });

/** A host that links with `key` and answers requests with `answer`. */
async function scriptedHost(id: string, key = hostKey, answer?: (f: Extract<Frame, { t: 'http.request' }>, send: (f: Frame) => void) => void) {
  const ws = new WebSocket(`${hub.base.replace('http', 'ws')}/hub/link`);
  const frames: Frame[] = [];
  const send = (f: Frame) => ws.send(encodeFrame(f));
  let closed: { code: number } | null = null;
  const welcome = new Promise<Frame | null>((resolve) => {
    ws.onmessage = (e) => {
      const f = decodeFrame(String(e.data));
      frames.push(f);
      if (f.t === 'challenge') {
        send(signAuth(key.privateKeyPem, f.nonce, id));
        send({ t: 'hello', version: 'test', protocolVersion: PROTOCOL_VERSION, permissions: perms, providers: ['claude'] });
      } else if (f.t === 'welcome') resolve(f);
      else if (f.t === 'http.request') answer?.(f, send);
      else if (f.t === 'ping') send({ t: 'pong', at: f.at });
    };
    ws.onclose = (e) => { closed = { code: e.code }; resolve(null); };
  });
  return { ws, frames, send, welcome: await welcome, closed: () => closed };
}

beforeAll(async () => {
  hub = await startTestBridge({ role: 'hub', env: { CODIBY_HUB_URL: 'https://hub.example.com' } });
}, 30_000);
afterAll(() => hub?.stop());

describe('hub', () => {
  test('health says it is a hub', async () => {
    const res = await (await fetch(`${hub.base}/health`)).json() as any;
    expect(res.role).toBe('hub');
  });

  test('every hub route is documented', async () => {
    const spec = await (await fetch(`${hub.base}/docs/openapi.json`)).json() as any;
    const undocumented: string[] = [];
    for (const methods of Object.values<any>(spec.paths)) {
      for (const op of Object.values<any>(methods)) if (op['x-undocumented']) undocumented.push(op['x-codiby-route']);
    }
    expect(undocumented).toEqual([]);
    expect(spec.paths['/hosts'].get['x-codiby-access']).toBe('device');
  });

  test('the API wants a device token', async () => {
    expect((await fetch(`${hub.base}/hosts`)).status).toBe(401);
  });

  test('the first device enrolls with the bootstrap code', async () => {
    const boot = await (await post('/hub/bootstrap', {}, false)).json() as any;
    expect(boot.link).toStartWith('codiby://hub?url=https%3A%2F%2Fhub.example.com&code=');
    const res = await post('/hub/devices/enroll', { code: boot.code, name: 'Pixel', kind: 'android', publicKey: generateKeyPair().publicKey }, false);
    expect(res.status).toBe(200);
    token = ((await res.json()) as any).token;
    expect((await get('/devices')).status).toBe(200);
    // The code works once.
    expect((await post('/hub/devices/enroll', { code: boot.code, name: 'again', kind: 'android' }, false)).status).toBe(403);
  });

  test('a host enrolls with a code a device created', async () => {
    const { code } = await (await post('/hub/codes', { kind: 'host' })).json() as any;
    const res = await post('/hub/enroll', { code, name: 'mac', publicKey: hostKey.publicKey }, false);
    expect(res.status).toBe(200);
    hostId = ((await res.json()) as any).hostId;
    const { hosts } = await (await get('/hosts')).json() as any;
    expect(hosts).toEqual([expect.objectContaining({ id: hostId, name: 'mac', status: 'offline' })]);
  });

  test('a shell on the hub can issue host codes', async () => {
    const res = await post('/hub/local/codes', { kind: 'host' }, false);
    expect(res.status).toBe(200);
    expect(((await res.json()) as any).code).toMatch(/^[A-Z0-9]{4}-[A-Z0-9]{4}$/);
  });

  test('the proxy answers 503 offline while the host has no link', async () => {
    const res = await get(`/hosts/${hostId}/api/sessions`);
    expect(res.status).toBe(503);
    expect(await res.json()).toMatchObject({ offline: true });
  });

  test('a link signed with another key is refused', async () => {
    const host = await scriptedHost(hostId, generateKeyPair());
    expect(host.welcome).toBeNull();
    expect(host.closed()?.code).toBe(4401);
  });

  test('a linked host goes online and answers proxied requests', async () => {
    const host = await scriptedHost(hostId, hostKey, (req, send) => {
      send({ t: 'http.response', id: req.id, status: 200, headers: { 'content-type': 'application/json' } });
      const body = JSON.stringify({ path: req.path, query: req.query, auth: req.headers.authorization ?? null });
      send({ t: 'http.chunk', id: req.id, data: Buffer.from(body).toString('base64'), end: true });
    });
    expect(host.welcome).toMatchObject({ t: 'welcome', hostId });
    expect(((await (await get(`/hosts/${hostId}`)).json()) as any).status).toBe('online');

    const res = await fetch(`${hub.base}/hosts/${hostId}/api/sessions/abc?x=1&t=${token}`);
    expect(res.status).toBe(200);
    // The device's token stays at the hub.
    expect(await res.json()).toEqual({ path: '/sessions/abc', query: '?x=1', auth: null });

    host.ws.close();
    await Bun.sleep(100);
    expect(((await (await get(`/hosts/${hostId}`)).json()) as any).status).toBe('offline');
  });

  test('a host that reconnects stays online', async () => {
    const first = await scriptedHost(hostId);
    expect(first.welcome).toMatchObject({ t: 'welcome' });
    const second = await scriptedHost(hostId);
    expect(second.welcome).toMatchObject({ t: 'welcome' });
    await Bun.sleep(150);
    expect(first.closed()).toMatchObject({ code: 4409 });
    expect(((await (await get(`/hosts/${hostId}`)).json()) as any).status).toBe('online');
    second.ws.close();
    await Bun.sleep(100);
  });

  test('a device that leaves mid-response does not take the hub down', async () => {
    let hostSend: (f: Frame) => void = () => {};
    let requestId = '';
    const host = await scriptedHost(hostId, hostKey, (req, send) => {
      requestId = req.id;
      send({ t: 'http.response', id: req.id, status: 200, headers: { 'content-type': 'text/event-stream' } });
      send({ t: 'http.chunk', id: req.id, data: Buffer.from('data: 1\n\n').toString('base64'), end: false });
    });
    hostSend = host.send;
    const controller = new AbortController();
    const res = await fetch(`${hub.base}/hosts/${hostId}/api/sessions/x/requirements/events?t=${token}`, { signal: controller.signal });
    const reader = res.body!.getReader();
    await reader.read();
    controller.abort();
    await Bun.sleep(100);
    // The host keeps streaming after the device left.
    hostSend({ t: 'http.chunk', id: requestId, data: Buffer.from('data: 2\n\n').toString('base64'), end: false });
    hostSend({ t: 'http.chunk', id: requestId, data: '', end: true });
    await Bun.sleep(100);
    expect(host.frames.some((f) => f.t === 'http.cancel' && f.id === requestId)).toBe(true);
    expect((await fetch(`${hub.base}/health`)).status).toBe(200);
    host.ws.close();
    await Bun.sleep(50);
  });

  test('a device WebSocket is carried to the host and back', async () => {
    let hostSend: (f: Frame) => void = () => {};
    const host = await scriptedHost(hostId);
    hostSend = host.send;
    const device = new WebSocket(`${hub.base.replace('http', 'ws')}/hosts/${hostId}/ws?t=${token}`);
    const echoed = new Promise<string>((resolve) => { device.onmessage = (e) => resolve(String(e.data)); });
    await new Promise((r) => { device.onopen = r; });
    await Bun.sleep(50);
    const open = host.frames.find((f) => f.t === 'ws.open') as any;
    expect(open).toMatchObject({ path: '/ws', query: '' });
    device.send('{"type":"get_sessions"}');
    await Bun.sleep(50);
    const data = host.frames.find((f) => f.t === 'ws.data') as any;
    expect(data).toMatchObject({ ch: open.ch, data: '{"type":"get_sessions"}', binary: false });
    hostSend({ t: 'ws.data', ch: open.ch, data: '{"type":"sessions"}', binary: false });
    expect(await echoed).toBe('{"type":"sessions"}');

    const closed = new Promise<number>((resolve) => { device.onclose = (e) => resolve(e.code); });
    host.ws.close();
    expect(await closed).toBe(4503);
  });

  test('an order cut off mid-delivery goes again, with the same id', async () => {
    const queued = await (await post(`/hosts/${hostId}/queue`, { kind: 'message', sessionId: 's1', text: 'otra vez' })).json() as any;
    expect(queued.status).toBe('queued');
    // First link: takes the order and drops before answering.
    const seen: string[] = [];
    const first = await scriptedHost(hostId, hostKey, (req) => {
      seen.push(req.headers['x-codiby-command-id']!);
      first.ws.close();
    });
    await Bun.sleep(200);
    // Second link: answers it.
    const second = await scriptedHost(hostId, hostKey, (req, send) => {
      seen.push(req.headers['x-codiby-command-id']!);
      send({ t: 'http.response', id: req.id, status: 200, headers: { 'content-type': 'application/json' } });
      send({ t: 'http.chunk', id: req.id, data: Buffer.from('{"ok":true}').toString('base64'), end: true });
    });
    await Bun.sleep(200);
    expect(seen).toEqual([queued.id, queued.id]);
    const { items } = await (await get(`/hosts/${hostId}/queue`)).json() as any;
    expect(items.find((i: any) => i.id === queued.id).status).toBe('delivered');
    second.ws.close();
    await Bun.sleep(50);
  });

  test('what a host reports reaches the event stream and the session list', async () => {
    const sse = await fetch(`${hub.base}/events?t=${token}`);
    const reader = sse.body!.getReader();
    let text = '';
    const host = await scriptedHost(hostId);
    host.send({ t: 'event', event: 'sessions', data: [{ id: 's9', name: 'desde evento', updated_at: 5 }] });
    host.send({ t: 'event', event: 'approval.requested', data: { requestId: 'r1', sessionId: 's9', toolName: 'Bash', title: 'ls' } });
    const until = Date.now() + 3000;
    while (Date.now() < until && !text.includes('approval.requested')) {
      const { value } = await reader.read();
      text += new TextDecoder().decode(value);
    }
    await reader.cancel();
    expect(text).toContain('event: approval.requested');
    expect(text).toContain('"requestId":"r1"');
    const { sessions } = await (await get('/sessions')).json() as any;
    expect(sessions.find((s: any) => s.id === 's9')).toMatchObject({ name: 'desde evento', hostId });
    host.ws.close();
    await Bun.sleep(50);
  });

  test('voice settings are for devices only', async () => {
    expect((await fetch(`${hub.base}/hub/voice`)).status).toBe(401);
    expect(await (await get('/hub/voice')).json()).toEqual({ deepgram: null });
  });

  test('a revoked device is refused at once', async () => {
    const { code } = await (await post('/hub/codes', { kind: 'device' })).json() as any;
    const second = await (await post('/hub/devices/enroll', { code, name: 'tablet', kind: 'android' }, false)).json() as any;
    expect(await post(`/devices/${second.deviceId}/revoke`, {}).then((r) => r.status)).toBe(200);
    expect((await fetch(`${hub.base}/hosts`, { headers: { authorization: `Bearer ${second.token}` } })).status).toBe(401);
  });
});
