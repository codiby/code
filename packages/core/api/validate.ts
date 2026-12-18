/**
 * Request validation from the zod schemas in a route's doc.
 *
 * A `RouteDoc` (api/openapi.ts) may carry zod schemas: `query`, `body` and
 * `response`. The same schemas feed the OpenAPI spec and, through
 * `validateRequest()`, check every request before the handler runs. So the
 * docs and the checks cannot disagree.
 *
 * A mismatch is logged and the request goes on, unless the doc says
 * `validate: 'enforce'`, which answers 400 with the zod issues instead. Warn
 * first, enforce once the log is quiet: a schema that is stricter than the
 * desktop or mobile client would otherwise break them.
 *
 * `withSchemas(app, docs)` makes every route registered on `app` from then on
 * get its validator, looked up by `"METHOD /path"`, placed right before the
 * handler (after any inline gate, so a refused caller gets 401/403, not 400).
 */

import type { Context, Hono, MiddlewareHandler } from 'hono';
import type { ZodType } from 'zod';
import { log } from '../lib/logger';
import { corsHeaders } from '../config/config';
import { routeKey, type RouteDoc, type RouteDocs } from './openapi';

/** Tags middleware the OpenAPI generator must not mistake for a handler. */
export const MIDDLEWARE = Symbol.for('codiby.api.middleware');

interface Issue { in: 'query' | 'body'; path: string; message: string }

function issuesOf(where: Issue['in'], schema: ZodType, value: unknown): Issue[] {
  const result = schema.safeParse(value);
  if (result.success) return [];
  return result.error.issues.map((i) => ({ in: where, path: i.path.join('.'), message: i.message }));
}

/** The JSON body, `{}` when empty, or `undefined` when it isn't JSON. */
async function jsonBody(c: Context): Promise<unknown> {
  const type = c.req.header('content-type') ?? '';
  if (type && !type.includes('json') && !type.startsWith('text/plain')) return undefined;
  const text = await c.req.raw.clone().text();
  if (!text.trim()) return {};
  try { return JSON.parse(text); } catch { return undefined; }
}

/** Only log each route's mismatch once per distinct message, so a chatty client can't flood the log. */
const logged = new Set<string>();

/** Checks query and body against the doc's schemas; null when it has none. */
export function validateRequest(key: string, doc: Pick<RouteDoc, 'query' | 'body' | 'validate'>): MiddlewareHandler | null {
  if (!doc.query && !doc.body) return null;
  const mw = (async (c, next) => {
    const issues: Issue[] = [];
    if (doc.query) issues.push(...issuesOf('query', doc.query, c.req.query()));
    if (doc.body && c.req.method !== 'GET') {
      const body = await jsonBody(c);
      // A non-JSON body (multipart upload, raw file) is the handler's to read.
      if (body !== undefined || (c.req.header('content-type') ?? '').includes('json')) {
        issues.push(...issuesOf('body', doc.body, body));
      }
    }
    if (issues.length) {
      if (doc.validate === 'enforce') {
        return Response.json({ error: 'Invalid request', issues }, { status: 400, headers: corsHeaders });
      }
      const text = issues.map((i) => `${i.in}${i.path ? `.${i.path}` : ''}: ${i.message}`).join('; ');
      if (!logged.has(`${key} ${text}`)) {
        logged.add(`${key} ${text}`);
        log(`[api] ${key} does not match its schema: ${text}`);
      }
    }
    await next();
  }) as MiddlewareHandler & { [MIDDLEWARE]: true };
  mw[MIDDLEWARE] = true;
  return mw;
}

const METHODS = ['get', 'post', 'put', 'patch', 'delete', 'all'] as const;

/**
 * Wraps `app`'s registration methods so each route registered afterwards
 * gets the validator its doc asks for. Returns the same app.
 */
export function withSchemas<T extends Hono<any>>(app: T, docs: RouteDocs): T {
  for (const name of METHODS) {
    const register = (app as any)[name].bind(app);
    (app as any)[name] = (path: unknown, ...handlers: unknown[]) => {
      if (typeof path === 'string' && handlers.length) {
        const doc = docs[routeKey(name === 'all' ? 'ALL' : name.toUpperCase(), path)];
        const check = doc && validateRequest(routeKey(name.toUpperCase(), path), doc);
        if (check) handlers.splice(handlers.length - 1, 0, check);
      }
      return register(path, ...handlers);
    };
  }
  return app;
}
