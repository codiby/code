/**
 * The hub's own API (CODIBY_ROLE=hub, docs/hub.md "Hub API"): enrolling
 * devices and hosts, the hosts' link socket, codes, devices and hosts.
 * Mounted by hub/server.ts, never by a host bridge.
 *
 * - `createHubPublicRouter`: before the device gate. Enrollment authenticates
 *   with a one-time code, the link with the host's signature, and the
 *   bootstrap code is only for a shell on the hub itself.
 * - `createHubRouter`: behind `deviceOnly`.
 */

import { corsHeaders } from '../../config/config';
import { EnrollError, bootstrapBanner, enrollDeviceWithCode, enrollHostWithCode, issueCode } from '../../hub/enrollment';
import { newLinkState } from '../../hub/links';
import { audit, deviceKeys, getHost, listDevices, listHosts, removeHost, renameHost, revokeDevice } from '../../hub/store';
import { getLink } from '../../hub/links';
import { forgetHostSessions } from '../../hub/events';
import { DEFAULT_HOST_PERMISSIONS } from '../scope';
import { loopbackOnly } from '../access';
import { upgradeWebSocket } from '../http';
import { createRouter, jsonObject, type Ctx, type Router } from '../router';

const json = (body: unknown, status = 200) => Response.json(body, { status, headers: corsHeaders });

function enrollFailure(err: unknown): Response {
  if (err instanceof EnrollError) return json({ error: err.message }, err.status);
  throw err;
}

const actorOf = (c: Ctx) => `device:${c.get('device')?.id ?? 'unknown'}`;

export function createHubPublicRouter(): Router {
  const router = createRouter();

  router.post('/hub/devices/enroll', async (c) => {
    const body = await jsonObject<{ code?: string; name?: string; kind?: 'android' | 'ios' | 'native' | 'agent'; publicKey?: string }>(c);
    if (!body?.code || !body.name || !body.kind) return json({ error: 'code, name and kind are required' }, 400);
    try {
      const { device, token } = enrollDeviceWithCode({ code: body.code, name: body.name, kind: body.kind, publicKey: body.publicKey });
      return json({ deviceId: device.id, token });
    } catch (err) { return enrollFailure(err); }
  });

  router.post('/hub/enroll', async (c) => {
    const body = await jsonObject<{ code?: string; name?: string; publicKey?: string; permissions?: typeof DEFAULT_HOST_PERMISSIONS }>(c);
    if (!body?.code || !body.name || !body.publicKey) return json({ error: 'code, name and publicKey are required' }, 400);
    try {
      const host = enrollHostWithCode({ code: body.code, name: body.name, publicKey: body.publicKey, permissions: body.permissions ?? DEFAULT_HOST_PERMISSIONS });
      // The keys the host will trust for signed exec, as of enrollment.
      return json({ hostId: host.id, devices: deviceKeys() });
    } catch (err) { return enrollFailure(err); }
  });

  router.get('/hub/link', (c) => upgradeWebSocket(c, newLinkState() as unknown as Record<string, unknown>));

  // A shell on the hub can enroll hosts and devices without a phone at hand.
  router.post('/hub/local/codes', loopbackOnly('Only from a shell on the hub'), async (c) => {
    const body = await jsonObject<{ kind?: 'device' | 'host' }>(c);
    if (body?.kind !== 'device' && body?.kind !== 'host') return json({ error: 'kind must be device or host' }, 400);
    return json(issueCode(body.kind, 'local'));
  });

  router.post('/hub/bootstrap', loopbackOnly('Only from a shell on the hub'), async () => {
    const { issued, text } = await bootstrapBanner('local');
    return json({ ...issued, text });
  });

  return router;
}

export function createHubRouter(): Router {
  const router = createRouter();

  router.post('/hub/codes', async (c) => {
    const body = await jsonObject<{ kind?: 'device' | 'host' }>(c);
    if (body?.kind !== 'device' && body?.kind !== 'host') return json({ error: 'kind must be device or host' }, 400);
    return json(issueCode(body.kind, actorOf(c)));
  });

  router.get('/devices', () => json({ devices: listDevices() }));
  router.post('/devices/:id/revoke', (c) => {
    const id = c.req.param('id');
    if (!revokeDevice(id)) return json({ error: 'Device not found or already revoked' }, 404);
    audit(actorOf(c), 'device.revoke', null, { deviceId: id });
    return json({ ok: true });
  });

  router.get('/hosts', () => json({ hosts: listHosts() }));
  router.get('/hosts/:id', (c) => {
    const host = getHost(c.req.param('id'));
    return host ? json(host) : json({ error: 'Host not found' }, 404);
  });
  router.post('/hosts/:id/rename', async (c) => {
    const body = await jsonObject<{ name?: string }>(c);
    const name = body?.name?.trim();
    if (!name) return json({ error: 'name is required' }, 400);
    const host = renameHost(c.req.param('id'), name);
    if (!host) return json({ error: 'Host not found' }, 404);
    audit(actorOf(c), 'host.rename', host.id, { name });
    return json(host);
  });
  router.post('/hosts/:id/remove', (c) => {
    const id = c.req.param('id');
    getLink(id)?.close(4410, 'removed');
    if (!removeHost(id)) return json({ error: 'Host not found' }, 404);
    forgetHostSessions(id);
    audit(actorOf(c), 'host.remove', id);
    return json({ ok: true });
  });

  return router;
}
