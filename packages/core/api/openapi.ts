/**
 * OpenAPI 3.1 generator for the bridge.
 *
 * The paths come from the routes actually registered on the Hono app
 * (`app.routes`), so the spec cannot list a route that doesn't exist or miss
 * one that does. Who may call each route comes from the `gate()` middleware in
 * front of it (api/http.ts). What a route is for (summary, body, responses)
 * comes from a `RouteDoc`: either the `docs` map passed in, keyed
 * `"METHOD /path"` exactly as the route is registered, or a doc attached to
 * the handler with `withDoc()` (the agent's routes do this).
 *
 * api/route-docs.test.ts fails when a route has no doc or a doc has no route.
 */

import type { Hono } from 'hono';
import { z, type ZodObject, type ZodType } from 'zod';
import { ACCESS, ACCESS_ORDER, type AccessTier } from './http';

export interface RouteDoc {
  summary: string;
  description?: string;
  /** Defaults to the first path segment. */
  tags?: string[];
  /** Query and header parameters. Path parameters are derived from the route. */
  parameters?: Record<string, unknown>[];
  requestBody?: Record<string, unknown>;
  responses?: Record<string, unknown>;
  /**
   * Zod schemas: they generate the spec's query parameters, request body and
   * 200 response, and api/validate.ts checks requests against `query` and
   * `body`. They replace `parameters` (query only), `requestBody` and the 200
   * entry of `responses`.
   */
  query?: ZodObject<any>;
  body?: ZodType;
  response?: ZodType;
  /** Status of the success response `response` describes (default 200). */
  status?: number;
  /** `enforce`: answer 400 when a request doesn't match. Default: log it and go on. */
  validate?: 'warn' | 'enforce';
  /** The route upgrades to a WebSocket. */
  websocket?: boolean;
  deprecated?: boolean;
  /**
   * What a request arriving through the hub needs from the host's permissions
   * (docs/hub.md). Defaults to `read` for GET and `write` for anything else;
   * set it on the routes that restart or update the bridge (`control`), run
   * arbitrary commands (`exec`), or must never be reached through the hub
   * (`local`: pairing, tunnels, secrets).
   */
  scope?: HostScope;
}

/**
 * Permission levels a host grants the hub, weakest first. `local` is not a
 * permission: a route with it is refused to any request from the hub.
 */
export type HostScope = 'read' | 'write' | 'control' | 'exec' | 'terminals' | 'local';

export const HOST_SCOPES: HostScope[] = ['read', 'write', 'control', 'exec', 'terminals', 'local'];

/** The scope a route needs: its doc's, or the default for its method. */
export function routeScope(method: string, doc: RouteDoc | undefined): HostScope {
  if (doc?.scope) return doc.scope;
  return method === 'GET' || method === 'HEAD' ? 'read' : 'write';
}

export type RouteDocs = Record<string, RouteDoc>;

/** Tags a handler with its doc, for routes registered outside the docs map. */
export const DOC = Symbol.for('codiby.api.doc');

export function withDoc<T extends object>(handler: T, doc: RouteDoc): T {
  (handler as any)[DOC] = doc;
  return handler;
}

export interface Endpoint {
  method: string;
  /** The path as registered, e.g. `/sessions/:id`. */
  path: string;
  /** The strongest gate in front of the route. */
  access: AccessTier;
  doc?: RouteDoc;
  /** What a request through the hub needs (`routeScope`). */
  scope: HostScope;
}

/** Same symbol as api/validate.ts's (kept apart to avoid an import cycle). */
const MIDDLEWARE = Symbol.for('codiby.api.middleware');

/** A zod schema as JSON Schema 2020-12, which OpenAPI 3.1 uses as is. */
export function jsonSchema(schema: ZodType, io: 'input' | 'output'): Record<string, unknown> {
  const { $schema: _, ...rest } = z.toJSONSchema(schema, { io, unrepresentable: 'any' }) as Record<string, unknown>;
  return rest;
}

/** Query parameters from a zod object, one per key. */
function queryParams(query: ZodObject<any>): Record<string, unknown>[] {
  return Object.entries(query.shape as Record<string, ZodType>).map(([name, field]) => ({
    name,
    in: 'query',
    required: !field.safeParse(undefined).success,
    schema: jsonSchema(field, 'input'),
    ...(field.description ? { description: field.description } : {}),
  }));
}

const HTTP_METHODS = new Set(['GET', 'POST', 'PUT', 'PATCH', 'DELETE', 'HEAD', 'OPTIONS']);

export function routeKey(method: string, path: string): string {
  return `${method} ${path}`;
}

/** Hono path pattern → RegExp over another registered path. */
export function patternRegex(pattern: string): RegExp {
  let re = '';
  for (let i = 0; i < pattern.length; i++) {
    const ch = pattern[i]!;
    if (ch === '*') { re += '.*'; continue; }
    if (ch === ':') {
      // `:name`, `:name{regex}` or `:name?` — any one path segment.
      let j = i + 1;
      while (j < pattern.length && /[\w-]/.test(pattern[j]!)) j++;
      if (pattern[j] === '{') {
        let depth = 0;
        for (; j < pattern.length; j++) {
          if (pattern[j] === '{') depth++;
          else if (pattern[j] === '}' && --depth === 0) { j++; break; }
        }
      }
      if (pattern[j] === '?') j++;
      re += '[^/]+';
      i = j - 1;
      continue;
    }
    re += ch.replace(/[.+?^${}()|[\]\\]/g, '\\$&');
  }
  return new RegExp(`^${re}/?$`);
}

/**
 * Every endpoint of `app`, in registration order. A route registered with
 * method ALL counts as an endpoint only when it has a doc (`app.all('/mcp')`);
 * otherwise it is middleware (`app.use`).
 */
export function listEndpoints(app: Hono<any>, docs: RouteDocs = {}): Endpoint[] {
  const routes = app.routes;
  const seen = new Set<string>();
  const endpoints: Endpoint[] = [];
  routes.forEach((route, index) => {
    const handler = route.handler as any;
    if (handler[ACCESS] || handler[MIDDLEWARE]) return; // a gate or a validator, not a handler
    const method = route.method;
    const key = routeKey(method, route.path);
    const doc: RouteDoc | undefined = handler[DOC] ?? docs[key];
    if (method === 'ALL' ? !doc : !HTTP_METHODS.has(method)) return;
    if (method === 'OPTIONS') return; // the CORS preflight, answered for every path
    if (seen.has(key)) return;
    seen.add(key);

    let access: AccessTier = 'public';
    for (let j = 0; j < index; j++) {
      const before = routes[j]!;
      const tier = (before.handler as any)[ACCESS] as AccessTier | undefined;
      if (!tier) continue;
      if (before.method !== 'ALL' && before.method !== method) continue;
      if (!patternRegex(before.path).test(route.path)) continue;
      if (ACCESS_ORDER.indexOf(tier) > ACCESS_ORDER.indexOf(access)) access = tier;
    }
    endpoints.push({ method, path: route.path, access, doc, scope: endpointScope(method, access, doc) });
  });
  return endpoints;
}

/**
 * A route behind the `local-ui` or `loopback` gate can only be reached from
 * this machine, so it is `local` whatever its doc says.
 */
function endpointScope(method: string, access: AccessTier, doc: RouteDoc | undefined): HostScope {
  if (access === 'local-ui' || access === 'loopback') return 'local';
  return routeScope(method === 'ALL' ? 'POST' : method, doc);
}

/** `/sessions/:id{[a-f0-9-]+}` → `/sessions/{id}`; a trailing `*` → `{path}`. */
export function openApiPath(path: string): { path: string; params: string[] } {
  const params: string[] = [];
  const segments = path.split('/').map((seg) => {
    if (seg === '*') { params.push('path'); return '{path}'; }
    const m = seg.match(/^:([\w-]+)/);
    if (!m) return seg;
    params.push(m[1]!);
    return `{${m[1]}}`;
  });
  return { path: segments.join('/') || '/', params };
}

const ACCESS_TEXT: Record<AccessTier, string> = {
  public: 'Public: no token needed.',
  bridge: 'Localhost callers need no token; everyone else sends the bearer token.',
  owner: 'Needs the bearer token or the bridge\'s own UI page; a bare localhost caller (curl, a script, an agent\'s shell) is refused.',
  'local-ui': 'Only the bridge\'s own UI page on this machine.',
  loopback: 'Only a socket connected from this machine (local or through an SSH tunnel); the bearer token is not enough.',
  device: 'Hub only: an enrolled device\'s token, as `Authorization: Bearer <token>`, `?t=<token>` or the WebSocket protocol.',
};

const SECURITY: Record<AccessTier, unknown[]> = {
  public: [],
  bridge: [{}, { bearerAuth: [] }, { tokenQuery: [] }],
  owner: [{ bearerAuth: [] }, { tokenQuery: [] }],
  'local-ui': [],
  loopback: [],
  device: [{ bearerAuth: [] }, { tokenQuery: [] }],
};

export interface GenerateOptions {
  docs?: RouteDocs;
  info: Record<string, unknown>;
  servers?: Record<string, unknown>[];
  components?: Record<string, unknown>;
}

export interface GeneratedSpec {
  spec: Record<string, any>;
  /** Endpoints with no doc: still in the spec, flagged `x-undocumented`. */
  undocumented: string[];
  /** Docs map entries that match no registered route. */
  stale: string[];
}

export function generateOpenApi(app: Hono<any>, options: GenerateOptions): GeneratedSpec {
  const docs = options.docs ?? {};
  const endpoints = listEndpoints(app, docs);
  const paths: Record<string, Record<string, unknown>> = {};
  const undocumented: string[] = [];
  const tagNames = new Set<string>();

  for (const ep of endpoints) {
    const { path, params } = openApiPath(ep.path);
    const doc = ep.doc;
    if (!doc) undocumented.push(routeKey(ep.method, ep.path));
    const tags = doc?.tags ?? [ep.path.split('/')[1]?.replace(/^:.*/, '') || 'root'];
    tags.forEach((t) => tagNames.add(t));

    const docParams = doc?.query
      ? [...(doc.parameters ?? []).filter((p) => p.in !== 'query'), ...queryParams(doc.query)]
      : doc?.parameters ?? [];
    const parameters = [
      ...params
        .filter((name) => !docParams.some((p) => p.name === name && p.in === 'path'))
        .map((name) => ({ name, in: 'path', required: true, schema: { type: 'string' } })),
      ...docParams,
    ];

    const description = [doc?.description, `**Access:** ${ACCESS_TEXT[ep.access]}`]
      .filter(Boolean).join('\n\n');

    const operation: Record<string, unknown> = {
      tags,
      summary: doc?.summary ?? `${ep.method} ${ep.path}`,
      description,
      ...(parameters.length ? { parameters } : {}),
      ...(doc?.body
        ? { requestBody: { required: !doc.body.safeParse(undefined).success, content: { 'application/json': { schema: jsonSchema(doc.body, 'input') } } } }
        : doc?.requestBody ? { requestBody: doc.requestBody } : {}),
      responses: {
        ...(doc?.responses ?? (doc?.websocket
          ? { 101: { description: 'Switching Protocols (WebSocket)' } }
          : { 200: { description: 'OK' } })),
        ...(doc?.response
          ? { [doc.status ?? 200]: { description: 'OK', content: { 'application/json': { schema: jsonSchema(doc.response, 'output') } } } }
          : {}),
      },
      security: SECURITY[ep.access],
      'x-codiby-access': ep.access,
      'x-codiby-route': routeKey(ep.method, ep.path),
      'x-codiby-scope': ep.scope,
      ...(doc?.websocket ? { 'x-websocket': true } : {}),
      ...(doc?.deprecated ? { deprecated: true } : {}),
      ...(doc ? {} : { 'x-undocumented': true }),
      ...(doc?.query || doc?.body ? { 'x-codiby-validation': doc.validate ?? 'warn' } : {}),
    };

    const methods = ep.method === 'ALL' ? ['get', 'post', 'put', 'patch', 'delete'] : [ep.method.toLowerCase()];
    paths[path] ??= {};
    for (const m of methods) {
      if (!paths[path]![m]) paths[path]![m] = operation;
    }
  }

  const registered = new Set(endpoints.map((ep) => routeKey(ep.method, ep.path)));
  const stale = Object.keys(docs).filter((key) => !registered.has(key));

  const components = options.components ?? {};
  const spec = {
    openapi: '3.1.0',
    info: options.info,
    ...(options.servers ? { servers: options.servers } : {}),
    tags: [...tagNames].sort().map((name) => ({ name })),
    paths: Object.fromEntries(Object.entries(paths).sort(([a], [b]) => a.localeCompare(b))),
    components: {
      ...components,
      securitySchemes: {
        bearerAuth: { type: 'http', scheme: 'bearer', description: 'The bridge token (Settings → Mobile pairing).' },
        tokenQuery: { type: 'apiKey', in: 'query', name: 't', description: 'The same token as a query parameter, for links and WebSockets.' },
        ...((components as any).securitySchemes ?? {}),
      },
    },
  };
  return { spec, undocumented, stale };
}
