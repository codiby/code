/**
 * This bridge's link to a hub (docs/hub.md): its status, enrolling with a
 * host code, dropping it and the permissions the hub gets. Changes are for
 * the owner on this machine; they are `local`, so never reachable through
 * the hub itself.
 */

import { corsHeaders } from '../../config/config';
import { LinkError, hubLinkState, linkToHub, refreshTrustedDevices, unlinkFromHub, updateHubPermissions } from '../../link/manager';
import { runSignedExec } from '../../link/run-exec';
import { loadNodeConfig } from '../../config/node';
import { ownerOnly } from '../access';
import { createRouter, jsonObject, type Router } from '../router';
import type { HostPermissions } from '../scope';

const json = (body: unknown, status = 200) => Response.json(body, { status, headers: corsHeaders });

export function createHubLinkRouter(): Router {
  const router = createRouter();

  router.get('/hub', () => json(hubLinkState()));

  router.post('/hub/link', ownerOnly, async (c) => {
    const body = await jsonObject<{ hubUrl?: string; code?: string; name?: string; permissions?: Partial<HostPermissions> }>(c);
    if (!body?.hubUrl || !body.code) return json({ error: 'hubUrl and code are required' }, 400);
    try {
      return json(await linkToHub({ hubUrl: body.hubUrl, code: body.code, name: body.name, permissions: body.permissions }));
    } catch (err) {
      if (err instanceof LinkError) return json({ error: err.message }, err.status);
      throw err;
    }
  });

  router.post('/hub/unlink', ownerOnly, () => json(unlinkFromHub()));

  router.post('/hub/permissions/update', ownerOnly, async (c) => {
    const body = await jsonObject<Partial<HostPermissions>>(c);
    if (!body) return json({ error: 'Body must be an object' }, 400);
    const patch: Partial<HostPermissions> = {};
    for (const k of ['read', 'write', 'control', 'exec', 'terminals'] as const) if (typeof body[k] === 'boolean') patch[k] = body[k];
    return json(updateHubPermissions(patch));
  });

  // Signed exec: whoever delivers it (normally the hub's queue), it runs only
  // with a trusted device's signature (link/run-exec.ts).
  router.post('/hub/exec', async (c) => {
    const result = await runSignedExec(await c.req.json().catch(() => null));
    return result.ok ? json(result) : json({ ok: false, error: result.error }, result.status);
  });

  router.get('/hub/trust', () => json({ devices: loadNodeConfig().trustedDevices }));

  router.post('/hub/trust/refresh', ownerOnly, async () => {
    try {
      return json({ devices: await refreshTrustedDevices() });
    } catch (err) {
      if (err instanceof LinkError) return json({ error: err.message }, err.status);
      throw err;
    }
  });

  return router;
}
