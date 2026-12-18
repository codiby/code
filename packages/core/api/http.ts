/**
 * Shared Hono plumbing for the bridge's HTTP API.
 *
 * Every HTTP and WebSocket route of the bridge is a Hono route (index.ts
 * builds the app; the agent, the remote tunnels and the docs add sub-apps).
 * Access rules are middleware made with `gate()`, which also tags them so the
 * OpenAPI generator (api/openapi.ts) can tell, for every route, who may call
 * it without a hand-written list that could drift.
 */

import type { Context, MiddlewareHandler } from 'hono';
import type { Server } from 'bun';

/** What `Bun.serve`'s fetch passes on: `app.fetch(req, { server })`. */
export type BridgeBindings = {
  server?: Server<unknown>;
  /** Set only by the hub link (link/client.ts), which calls `app.fetch` in-process. */
  viaHub?: boolean;
};

/** Set once per request by the bridge's first middleware (index.ts). */
export type BridgeVariables = {
  /** Passed the bridge's normal auth: localhost trust or the bearer token. */
  authenticated: boolean;
  /** The bearer token, or the bridge's own UI page — never a bare localhost CLI. */
  ownerVerified: boolean;
  /** Hub only: the enrolled device the request's token belongs to (`deviceOnly`). */
  device?: { id: string; name: string; kind: string };
  /** Host only: the request came over the hub link (link/client.ts), not a socket. */
  viaHub?: boolean;
};

export type BridgeEnv = { Bindings: BridgeBindings; Variables: BridgeVariables };

/**
 * Who may call a route, weakest first:
 * - `public`    anyone (the route authenticates itself, if it needs to)
 * - `bridge`    localhost trust or the bearer token
 * - `owner`     the bearer token or the bridge's own UI page
 * - `local-ui`  the bridge's own UI page on this machine
 * - `loopback`  a socket connected from this machine (local or SSH tunnel)
 * - `device`    hub only: an enrolled device's token
 */
export type AccessTier = 'public' | 'bridge' | 'owner' | 'local-ui' | 'loopback' | 'device';

export const ACCESS_ORDER: AccessTier[] = ['public', 'bridge', 'owner', 'local-ui', 'loopback', 'device'];

/** Tags a gate middleware with its tier; read by the OpenAPI generator. */
export const ACCESS = Symbol.for('codiby.api.access');

export type GateMiddleware = MiddlewareHandler<BridgeEnv> & { [ACCESS]: AccessTier };

/**
 * A middleware that lets the request through when `allow(c)` holds and
 * answers `deny(c)` otherwise.
 */
export function gate(
  tier: AccessTier,
  allow: (c: Context<BridgeEnv>) => boolean,
  deny: (c: Context<BridgeEnv>) => Response,
): GateMiddleware {
  const mw = (async (c, next) => {
    if (!allow(c)) return deny(c);
    await next();
  }) as GateMiddleware;
  mw[ACCESS] = tier;
  return mw;
}

/** The socket's real peer address, which localhost trust is decided on. */
export function peerAddress(c: Context<BridgeEnv>): string | undefined {
  return c.env?.server?.requestIP(c.req.raw)?.address;
}

/**
 * Hands a WebSocket upgrade to Bun. After a successful `server.upgrade` Bun
 * ignores the response, so an empty one ends the Hono chain (the same thing
 * hono/bun's `upgradeWebSocket` does).
 */
export function upgradeWebSocket(c: Context<BridgeEnv>, data: Record<string, unknown>): Response {
  const server = c.env?.server;
  if (server?.upgrade(c.req.raw, { data })) return new Response(null);
  return new Response('WebSocket upgrade failed', { status: 500 });
}
