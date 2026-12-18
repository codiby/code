import { describe, expect, test } from 'bun:test';
import { Hono } from 'hono';
import { gate, type BridgeEnv } from './http';
import { generateOpenApi, listEndpoints, openApiPath, withDoc } from './openapi';

const deny = () => new Response('no', { status: 403 });

function sampleApp() {
  const app = new Hono<BridgeEnv>();
  app.get('/health', (c) => c.text('ok'));
  app.use('*', gate('bridge', () => true, deny));
  app.get('/sessions/:id', (c) => c.text('s'));
  app.put('/settings', gate('owner', () => true, deny), (c) => c.text('ok'));
  app.use('/tunnels/*', gate('loopback', () => true, deny));
  app.post('/tunnels/:rid/acquire', (c) => c.text('ok'));
  app.delete('/pairings/:id{[a-f0-9-]+}', (c) => c.text('ok'));
  app.get('/inline', withDoc((c) => c.text('ok'), { summary: 'Inline doc' }));
  app.all('/mcp', (c) => c.text('mcp'));
  app.all('/fallback/*', (c) => c.text('mw'));
  app.options('*', () => new Response(null, { status: 204 }));
  return app;
}

describe('listEndpoints', () => {
  test('reads each route\'s access from the gates registered before it', () => {
    const eps = Object.fromEntries(listEndpoints(sampleApp(), { 'ALL /mcp': { summary: 'MCP' } }).map((e) => [`${e.method} ${e.path}`, e.access]));
    expect(eps).toEqual({
      'GET /health': 'public',
      'GET /sessions/:id': 'bridge',
      'PUT /settings': 'owner',
      'POST /tunnels/:rid/acquire': 'loopback',
      'DELETE /pairings/:id{[a-f0-9-]+}': 'bridge',
      'GET /inline': 'bridge',
      'ALL /mcp': 'bridge',
    });
  });

  test('an ALL route without a doc is middleware, not an endpoint', () => {
    const keys = listEndpoints(sampleApp()).map((e) => `${e.method} ${e.path}`);
    expect(keys).not.toContain('ALL /mcp');
    expect(keys).not.toContain('ALL /fallback/*');
  });
});

describe('openApiPath', () => {
  test('turns Hono params, regex params and wildcards into OpenAPI params', () => {
    expect(openApiPath('/sessions/:id/tasks/:taskId')).toEqual({ path: '/sessions/{id}/tasks/{taskId}', params: ['id', 'taskId'] });
    expect(openApiPath('/pairings/:id{[a-f0-9-]+}')).toEqual({ path: '/pairings/{id}', params: ['id'] });
    expect(openApiPath('/assets/*')).toEqual({ path: '/assets/{path}', params: ['path'] });
  });
});

describe('generateOpenApi', () => {
  const { spec, undocumented, stale } = generateOpenApi(sampleApp(), {
    info: { title: 't', version: '1' },
    docs: { 'GET /health': { summary: 'Health' }, 'ALL /mcp': { summary: 'MCP' }, 'GET /gone': { summary: 'Removed' } },
  });

  test('flags routes without docs and docs without routes', () => {
    expect(undocumented).toContain('GET /sessions/{id}'.replace('{id}', ':id'));
    expect(undocumented).not.toContain('GET /health');
    expect(undocumented).not.toContain('GET /inline');
    expect(stale).toEqual(['GET /gone']);
  });

  test('derives path parameters and security from the route', () => {
    const op = spec.paths['/sessions/{id}'].get;
    expect(op.parameters).toEqual([{ name: 'id', in: 'path', required: true, schema: { type: 'string' } }]);
    expect(op['x-codiby-access']).toBe('bridge');
    expect(spec.paths['/health'].get.security).toEqual([]);
    expect(spec.paths['/settings'].put.security).toEqual([{ bearerAuth: [] }, { tokenQuery: [] }]);
  });

  test('an ALL route is documented under every method', () => {
    expect(Object.keys(spec.paths['/mcp']).sort()).toEqual(['delete', 'get', 'patch', 'post', 'put']);
  });
});
