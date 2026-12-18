/**
 * Boots the real bridge in a throwaway home and checks the OpenAPI document it
 * generates: every registered route has docs, every doc has a route, and the
 * access each route declares is the one its gates enforce.
 */

import { afterAll, beforeAll, describe, expect, test } from 'bun:test';
import { hubDocs, routeDocs } from './route-docs';
import { startTestBridge, type TestBridge } from './test-bridge';

let bridge: TestBridge;
let base = '';
let spec: any;

/** Every operation in the spec, keyed by the route it was generated from. */
function operations(): Record<string, any> {
  const ops: Record<string, any> = {};
  for (const methods of Object.values<any>(spec.paths)) {
    for (const op of Object.values<any>(methods)) ops[op['x-codiby-route']] = op;
  }
  return ops;
}

beforeAll(async () => {
  bridge = await startTestBridge();
  base = bridge.base;
  spec = await (await fetch(`${base}/docs/openapi.json`)).json();
}, 30_000);

afterAll(() => bridge?.stop());

describe('generated OpenAPI document', () => {
  test('every route has docs', () => {
    const undocumented = Object.entries(operations()).filter(([, op]) => op['x-undocumented']).map(([key]) => key);
    expect(undocumented).toEqual([]);
  });

  test('every entry in route-docs.ts names a registered route', () => {
    const registered = new Set(Object.keys(operations()));
    expect(Object.keys(routeDocs).filter((key) => !registered.has(key) && !(key in hubDocs))).toEqual([]);
  });

  test('access matches the gates', () => {
    const ops = operations();
    const access = (key: string) => ops[key]?.['x-codiby-access'];
    expect(access('GET /health')).toBe('public');
    expect(access('POST /agent/channels/:id/inbound')).toBe('public');
    expect(access('GET /sessions')).toBe('bridge');
    expect(access('ALL /mcp')).toBe('bridge');
    expect(access('GET /ws')).toBe('bridge');
    expect(access('PUT /telegram/settings')).toBe('owner');
    expect(access('PUT /agent/config')).toBe('owner');
    expect(access('GET /mobile/pair')).toBe('local-ui');
    expect(access('POST /remote-tunnels/:rid/acquire')).toBe('loopback');
    expect(access('POST /peer/pair/:step{prepare|configure|commit|cancel}')).toBe('loopback');
  });

  test('every route has a hub scope', () => {
    const missing = Object.entries(operations()).filter(([, op]) => !op['x-codiby-scope']).map(([key]) => key);
    expect(missing).toEqual([]);
  });

  test('scopes match what the hub may do on a host', () => {
    const ops = operations();
    const scope = (key: string) => ops[key]?.['x-codiby-scope'];
    expect(scope('GET /sessions')).toBe('read');
    expect(scope('POST /sessions')).toBe('write');
    expect(scope('GET /ws')).toBe('read');
    expect(scope('POST /host/update')).toBe('control');
    expect(scope('POST /sessions/:id/terminals')).toBe('local');
    expect(scope('POST /hub/exec')).toBe('exec');
    expect(scope('ALL /mcp')).toBe('local');
    expect(scope('GET /mobile/pair')).toBe('local');
    expect(scope('POST /remote-tunnels/:rid/acquire')).toBe('local');
    expect(scope('POST /agent/channels/:id/inbound')).toBe('local');
    expect(scope('GET /agent/secrets')).toBe('local');
  });
});

describe('gates over HTTP', () => {
  // A Host header that isn't loopback makes a local socket count as remote.
  const remote = { host: 'bridge.example.com' };

  test('public routes answer without a token', async () => {
    expect((await fetch(`${base}/health`, { headers: remote })).status).toBe(200);
  });

  test('the API wants the token from a remote caller', async () => {
    expect((await fetch(`${base}/sessions`, { headers: remote })).status).toBe(401);
    expect((await fetch(`${base}/sessions`)).status).toBe(200);
  });

  test('the CORS preflight is always allowed', async () => {
    expect((await fetch(`${base}/sessions`, { method: 'OPTIONS', headers: remote })).status).toBe(204);
  });

  test('owner routes refuse a bare localhost caller', async () => {
    const res = await fetch(`${base}/telegram/settings`, { method: 'PUT', body: '{}' });
    expect(res.status).toBe(403);
  });

  test('the pairing token is only for the bridge\'s own UI page', async () => {
    expect((await fetch(`${base}/mobile/pair`)).status).toBe(403);
  });

  test('unknown agent paths answer JSON 404 before the token check', async () => {
    const res = await fetch(`${base}/agent/nope`, { headers: remote });
    expect(res.status).toBe(404);
    expect(await res.json()).toEqual({ error: 'Not found' });
  });

  test('/ws upgrades to a WebSocket and says welcome', async () => {
    const ws = new WebSocket(`${base.replace('http', 'ws')}/ws`);
    const first = await new Promise<any>((resolve, reject) => {
      ws.onmessage = (e) => resolve(JSON.parse(String(e.data)));
      ws.onerror = reject;
    });
    ws.close();
    expect(first.type).toBe('welcome');
  });
});
