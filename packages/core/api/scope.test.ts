import { describe, expect, test } from 'bun:test';
import { Hono } from 'hono';
import { gate, type BridgeEnv } from './http';
import { routeScope } from './openapi';
import { DEFAULT_HOST_PERMISSIONS, hostAllows, scopeLookup } from './scope';

const deny = () => new Response('no', { status: 403 });

function sampleApp() {
  const app = new Hono<BridgeEnv>();
  app.get('/health', (c) => c.text('ok'));
  app.use('*', gate('bridge', () => true, deny));
  app.get('/sessions/:id', (c) => c.text('s'));
  app.post('/sessions/:id/stop', (c) => c.text('ok'));
  app.post('/host/update', (c) => c.text('ok'));
  app.post('/sessions/:id/terminals', (c) => c.text('ok'));
  app.get('/mobile/pair', gate('local-ui', () => true, deny), (c) => c.text('t'));
  app.all('/mcp', (c) => c.text('mcp'));
  return app;
}

const docs = {
  'POST /host/update': { summary: 'Update', scope: 'control' as const },
  'POST /sessions/:id/terminals': { summary: 'Terminal', scope: 'exec' as const },
  'ALL /mcp': { summary: 'MCP', scope: 'local' as const },
};

describe('routeScope', () => {
  test('defaults to read for GET and write for the rest', () => {
    expect(routeScope('GET', undefined)).toBe('read');
    expect(routeScope('POST', undefined)).toBe('write');
    expect(routeScope('POST', { summary: '', scope: 'control' })).toBe('control');
  });
});

describe('scopeLookup', () => {
  const lookup = scopeLookup(sampleApp(), docs);

  test('finds the scope of the route a request reaches', () => {
    expect(lookup('GET', '/sessions/abc')).toBe('read');
    expect(lookup('HEAD', '/sessions/abc')).toBe('read');
    expect(lookup('POST', '/sessions/abc/stop')).toBe('write');
    expect(lookup('POST', '/host/update')).toBe('control');
    expect(lookup('POST', '/sessions/abc/terminals')).toBe('exec');
    expect(lookup('POST', '/mcp')).toBe('local');
  });

  test('routes only reachable from this machine are local', () => {
    expect(lookup('GET', '/mobile/pair')).toBe('local');
  });

  test('a path no route answers has no scope', () => {
    expect(lookup('GET', '/nope')).toBeNull();
    expect(lookup('POST', '/sessions/abc')).toBeNull();
  });
});

describe('hostAllows', () => {
  test('the defaults allow read, write, control and terminals, but not exec', () => {
    expect(hostAllows(DEFAULT_HOST_PERMISSIONS, 'read')).toBe(true);
    expect(hostAllows(DEFAULT_HOST_PERMISSIONS, 'write')).toBe(true);
    expect(hostAllows(DEFAULT_HOST_PERMISSIONS, 'control')).toBe(true);
    expect(hostAllows(DEFAULT_HOST_PERMISSIONS, 'terminals')).toBe(true);
    expect(hostAllows(DEFAULT_HOST_PERMISSIONS, 'exec')).toBe(false);
  });

  test('a host can disable terminals explicitly while legacy configs default to true', () => {
    expect(hostAllows({ read: true, write: true, control: true, exec: false, terminals: false }, 'terminals')).toBe(false);
    expect(hostAllows({ read: true, write: true, control: true, exec: false }, 'terminals')).toBe(true);
  });

  test('local is never allowed, whatever the host grants', () => {
    expect(hostAllows({ read: true, write: true, control: true, exec: true, terminals: true }, 'local')).toBe(false);
  });

  test('a read-only host refuses writes', () => {
    expect(hostAllows({ read: true, write: false, control: false, exec: false, terminals: false }, 'write')).toBe(false);
  });
});
