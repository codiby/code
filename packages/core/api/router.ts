/**
 * Building blocks for the per-entity routers in api/routes/.
 *
 * Conventions (semi-REST, GET and POST only):
 *   GET  /things                 list
 *   GET  /things/:id             read one;  GET /things/:id/sub  a sub-resource
 *   POST /things                 create
 *   POST /things/:id/<action>    any change: update, delete, rename, stop…
 *
 * `createRouter()` gives a Hono app whose routes get the zod validator their
 * doc asks for (api/validate.ts). `alias()` keeps a route's previous path
 * answering, for clients and remote bridges that haven't moved yet, and marks
 * it deprecated in the spec.
 */

import { Hono, type Context, type MiddlewareHandler } from 'hono';
import { corsHeaders } from '../config/config';
import type { BridgeEnv } from './http';
import { DOC, routeKey, type RouteDoc } from './openapi';
import { routeDocs } from './route-docs';
import { validateRequest, withSchemas } from './validate';

export type Router = Hono<BridgeEnv>;
export type Ctx = Context<BridgeEnv>;

/** A router whose routes are validated against their docs. */
export function createRouter(): Router {
  return withSchemas(new Hono<BridgeEnv>(), routeDocs);
}

type Handler = MiddlewareHandler<BridgeEnv> | ((c: Ctx) => Response | Promise<Response>);

/**
 * Registers `oldKey` ("PATCH /sessions/:id") as a deprecated alias of the
 * route `newKey` ("POST /sessions/:id/update"), running `handlers` (normally
 * the new route's own). Use the new route's parameter names in the old path.
 */
export function alias(router: Router, oldKey: string, newKey: string, ...handlers: Handler[]): void {
  const [method, path] = oldKey.split(' ') as [string, string];
  const doc = routeDocs[newKey];
  const last = handlers[handlers.length - 1]!;
  const wrapped = ((c: Ctx, next: () => Promise<void>) => (last as any)(c, next)) as Handler;
  const aliasDoc: RouteDoc = {
    ...(doc ?? { summary: '' }),
    summary: `Deprecated: use ${newKey}`,
    description: [`Old path of \`${newKey}\`; it answers the same way.`, doc?.description].filter(Boolean).join('\n\n'),
    deprecated: true,
  };
  (wrapped as any)[DOC] = aliasDoc;
  const check = doc ? validateRequest(routeKey(method, path), doc) : null;
  const chain = [...handlers.slice(0, -1), ...(check ? [check] : []), wrapped];
  router.on(method, path, ...(chain as [Handler]));
}

/**
 * The request's JSON body when it is an object, else null: for handlers that
 * read fields off the body, so a missing, malformed, `null` or array body
 * answers 400 (`badBody()`) instead of throwing.
 */
export async function jsonObject<T extends object = Record<string, unknown>>(c: Ctx): Promise<T | null> {
  try {
    const body = await c.req.raw.json();
    return body && typeof body === 'object' && !Array.isArray(body) ? body as T : null;
  } catch {
    return null;
  }
}

export const badBody = () => Response.json({ error: 'A JSON object body is required' }, { status: 400, headers: corsHeaders });

/** `Response.json` with the bridge's CORS headers. */
export function json(body: unknown, status = 200): Response {
  return Response.json(body, { status, headers: corsHeaders });
}
