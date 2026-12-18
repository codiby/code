/**
 * Who may call the bridge: the auth decisions and the gates built on them.
 *
 * - `requestContext` runs first on every request and records whether the
 *   caller passed the bridge's auth and whether it is owner-verified.
 * - The gates (`requireAuth`, `ownerOnly`, `loopbackOnly`, `localUiOnly`) are
 *   tagged middleware (api/http.ts `gate()`), so the OpenAPI spec can say who
 *   may call each route.
 *
 * The rules themselves (Host, socket peer, Origin, proxy headers, the token)
 * live in network/local-trust.ts.
 */

import type { MiddlewareHandler } from 'hono';
import { corsHeaders, loadOrCreateMobileToken } from '../config/config';
import { deviceByToken } from '../hub/store';
import {
  OWNER_VERIFICATION_ERROR, callerInput, isLocalUiRequest, isLocalhostRequest as isLocalhostCaller,
  isOwnerVerifiedRequest, isProxiedRequest, presentedTokens, presentsToken,
} from '../network/local-trust';
import { isLoopback } from '../network/peer-protocol';
import { gate, peerAddress, type BridgeEnv } from './http';

/**
 * Treat the request as trusted if it comes from localhost: the desktop app
 * always does, so it needs no setup, while any LAN client brings the token.
 */
export function isLocalhostRequest(req: Request, peer: string | null | undefined): boolean {
  const h = req.headers;
  return isLocalhostCaller({ host: h.get('host'), peer, origin: h.get('origin'), proxied: isProxiedRequest(h) });
}

/**
 * The bearer token, or the bridge's own UI on this machine — never a bare
 * localhost CLI. Gates owner changes the agent's own shell must not make with
 * a `curl localhost:…` (see network/local-trust.ts and agent/routes.ts).
 */
export function isOwnerVerified(req: Request, url: URL, peer: string | null | undefined): boolean {
  return isOwnerVerifiedRequest(callerInput(req, url, peer), loadOrCreateMobileToken());
}

/** The desktop UI on this machine (not a CLI): what may read or rotate the phone token. */
export function isLocalUiPage(req: Request, peer: string | null | undefined): boolean {
  return isLocalhostRequest(req, peer) && isLocalUiRequest(req.headers.get('origin'), req.headers.get('sec-fetch-site'));
}

/** Paths that stay reachable without the token. */
export function isPublicRoute(pathname: string): boolean {
  return pathname === '/health';
}

/** Localhost trust, a public path, or the token (Bearer, `?t=` or the WS protocol). */
export function authCheck(req: Request, url: URL, peer: string | null | undefined): boolean {
  if (isLocalhostRequest(req, peer)) return true;
  if (isPublicRoute(url.pathname)) return true;
  // Read live, so a rotated token takes effect without a restart.
  return presentsToken(callerInput(req, url, peer), loadOrCreateMobileToken());
}

/** First middleware of every request: records the auth flags the gates read. */
export const requestContext: MiddlewareHandler<BridgeEnv> = async (c, next) => {
  // The hub link runs requests in-process after checking them against the
  // host's permissions (link/client.ts); no socket can set this binding.
  if (c.env?.viaHub === true) {
    c.set('authenticated', true);
    c.set('ownerVerified', true);
    c.set('viaHub', true);
    return next();
  }
  const req = c.req.raw;
  const url = new URL(req.url);
  const peer = peerAddress(c);
  c.set('authenticated', authCheck(req, url, peer));
  c.set('ownerVerified', isOwnerVerified(req, url, peer));
  await next();
};

/** Localhost trust or the token: in front of the whole API. */
export const requireAuth = gate(
  'bridge',
  (c) => c.get('authenticated'),
  () => new Response('Unauthorized', { status: 401, headers: corsHeaders }),
);

/** Owner changes: the token or the bridge's own UI, not a bare localhost CLI. */
export const ownerOnly = gate(
  'owner',
  (c) => c.get('ownerVerified'),
  () => Response.json({ error: OWNER_VERIFICATION_ERROR }, { status: 403, headers: corsHeaders }),
);

/** A real loopback (or SSH-tunnelled) socket: not merely a localhost Host header or the token. */
export const loopbackOnly = (error: string) => gate(
  'loopback',
  (c) => isLoopback(peerAddress(c)),
  () => Response.json({ error }, { status: 403, headers: corsHeaders }),
);

/** The desktop UI page on this machine (not a CLI): what may read or rotate the phone token. */
export const localUiOnly = gate(
  'local-ui',
  (c) => isLocalUiPage(c.req.raw, peerAddress(c)),
  () => new Response('Forbidden', { status: 403, headers: corsHeaders }),
);

/**
 * Hub only: the request carries an enrolled, unrevoked device's token
 * (Bearer, `?t=` or the WebSocket protocol). Sets `device` for the handlers.
 */
export const deviceOnly = gate(
  'device',
  (c) => {
    const url = new URL(c.req.url);
    for (const token of presentedTokens(callerInput(c.req.raw, url, null))) {
      const device = deviceByToken(token);
      if (device) {
        c.set('device', { id: device.id, name: device.name, kind: device.kind });
        return true;
      }
    }
    return false;
  },
  () => Response.json({ error: 'Unknown or revoked device' }, { status: 401, headers: corsHeaders }),
);
