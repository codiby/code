/**
 * Boots the real bridge in a throwaway home and checks the OpenAPI document it
 * generates: every registered route has docs, every doc has a route, and the
 * access each route declares is the one its gates enforce.
 */

import { afterAll, beforeAll, describe, expect, test } from 'bun:test';
import { mkdtempSync, readFileSync, rmSync } from 'fs';
import { tmpdir } from 'os';
import { join } from 'path';
import { routeDocs } from './route-docs';

const ENTRY = join(import.meta.dir, '..', 'index.ts');
const home = mkdtempSync(join(tmpdir(), 'codiby-api-'));
const portFile = join(home, 'server.port');
let proc: ReturnType<typeof Bun.spawn> | null = null;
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
  const env: Record<string, string> = {
    ...process.env as Record<string, string>,
    HOME: home,
    CODIBY_DATA_DIR: join(home, 'data'),
    CODIBY_DATABASE_FILE: join(home, 'data', 'database.sqlite'),
    CLAUDE_UI_PORT: '0',
    CLAUDE_UI_HOST: '127.0.0.1',
    CODIBY_CODE_PORT_FILE: portFile,
  };
  delete env.NODE_ENV;
  proc = Bun.spawn(['bun', ENTRY, '--spawned-by=service'], { env, stdout: 'ignore', stderr: 'ignore' });
  for (let i = 0; i < 150 && !base; i++) {
    try { base = `http://127.0.0.1:${readFileSync(portFile, 'utf8').trim()}`; } catch { await Bun.sleep(100); }
  }
  if (!base) throw new Error('bridge did not start');
  spec = await (await fetch(`${base}/docs/openapi.json`)).json();
}, 30_000);

afterAll(() => {
  proc?.kill();
  rmSync(home, { recursive: true, force: true });
});

describe('generated OpenAPI document', () => {
  test('every route has docs', () => {
    const undocumented = Object.entries(operations()).filter(([, op]) => op['x-undocumented']).map(([key]) => key);
    expect(undocumented).toEqual([]);
  });

  test('every entry in route-docs.ts names a registered route', () => {
    const registered = new Set(Object.keys(operations()));
    expect(Object.keys(routeDocs).filter((key) => !registered.has(key))).toEqual([]);
  });

  test('access matches the gates', () => {
    const ops = operations();
    const access = (key: string) => ops[key]?.['x-codiby-access'];
    expect(access('GET /health')).toBe('public');
    expect(access('GET /assets/*')).toBe('public');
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
