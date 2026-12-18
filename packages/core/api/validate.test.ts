import { describe, expect, test } from 'bun:test';
import { Hono } from 'hono';
import { z } from 'zod';
import { gate, type BridgeEnv } from './http';
import { generateOpenApi, listEndpoints } from './openapi';
import { withSchemas } from './validate';

const docs = {
  'POST /items': { summary: 'Create', body: z.object({ name: z.string(), size: z.number().optional() }) },
  'POST /strict': { summary: 'Strict', body: z.object({ name: z.string() }), validate: 'enforce' as const },
  'GET /items': { summary: 'List', query: z.object({ limit: z.coerce.number().int().optional() }) },
  'PUT /owned': { summary: 'Owned', body: z.object({ v: z.string() }), validate: 'enforce' as const },
};

function app() {
  const a = withSchemas(new Hono<BridgeEnv>(), docs);
  a.post('/items', async (c) => c.json({ got: await c.req.json() }));
  a.post('/strict', (c) => c.text('ran'));
  a.get('/items', (c) => c.json({ limit: c.req.query('limit') ?? null }));
  a.put('/owned', gate('owner', () => false, () => new Response('no', { status: 403 })), (c) => c.text('ran'));
  return a;
}

const post = (path: string, body: unknown, method = 'POST') =>
  app().request(path, { method, body: JSON.stringify(body), headers: { 'content-type': 'application/json' } });

describe('withSchemas', () => {
  test('a matching request reaches the handler with its body intact', async () => {
    const res = await post('/items', { name: 'a', size: 2 });
    expect(await res.json()).toEqual({ got: { name: 'a', size: 2 } });
  });

  test('warn mode lets a mismatching request through', async () => {
    const res = await post('/items', { name: 5 });
    expect(res.status).toBe(200);
  });

  test('enforce mode answers 400 with the issues', async () => {
    const res = await post('/strict', { name: 5 });
    expect(res.status).toBe(400);
    const body = await res.json() as any;
    expect(body.issues[0]).toMatchObject({ in: 'body', path: 'name' });
  });

  test('the validator runs after inline gates', async () => {
    const res = await post('/owned', {}, 'PUT');
    expect(res.status).toBe(403);
  });

  test('query schemas see the query string', async () => {
    expect((await app().request('/items?limit=3')).status).toBe(200);
  });

  test('validators are middleware, not endpoints, and feed the spec', () => {
    const a = app();
    expect(listEndpoints(a, docs).map((e) => `${e.method} ${e.path}`).sort())
      .toEqual(['GET /items', 'POST /items', 'POST /strict', 'PUT /owned']);
    const { spec } = generateOpenApi(a, { docs, info: { title: 't', version: '1' } });
    const create = spec.paths['/items'].post;
    expect(create.requestBody.content['application/json'].schema.required).toEqual(['name']);
    expect(create['x-codiby-validation']).toBe('warn');
    expect(spec.paths['/items'].get.parameters[0]).toMatchObject({ name: 'limit', in: 'query', required: false });
    expect(spec.paths['/strict'].post['x-codiby-validation']).toBe('enforce');
  });
});
