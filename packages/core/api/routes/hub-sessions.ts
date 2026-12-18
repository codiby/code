/**
 * Managing sessions across hosts from the hub (behind `deviceOnly`): a REST
 * API for scripts and other apps, with an enrolled device's token or an API
 * key (`POST /devices/api-keys`). Each call goes to the session's host over
 * its link, under that host's permissions. While a host is offline, new
 * sessions and messages wait in its queue; everything else answers 503.
 *
 *   GET  /sessions                             every host's sessions (?hostId, ?status, ?q)
 *   GET  /sessions/:host/:id                   one session
 *   GET  /sessions/:host/:id/messages          its latest messages (?limit, ?before)
 *   POST /sessions                             start one: { host, cwd, name?, provider?, model?, permissionMode?, message? }
 *   POST /sessions/:host/:id/messages          send { text, images? }
 *   POST /sessions/:host/:id/stop | resume | archive | unarchive
 *   POST /sessions/:host/:id/rename            { name }
 *   POST /sessions/:host/:id/delete            (?purge=1)
 *
 * `:host` is a host's id or its name (case-insensitive).
 */

import { corsHeaders } from '../../config/config';
import { hostSessions } from '../../hub/events';
import { getLink } from '../../hub/links';
import { enqueue } from '../../hub/queue';
import { audit, enrollDevice, listHosts, type PublicHost } from '../../hub/store';
import { createRouter, jsonObject, type Ctx, type Router } from '../router';

const json = (body: unknown, status = 200) => Response.json(body, { status, headers: corsHeaders });
const actorOf = (c: Ctx) => `device:${c.get('device')?.id ?? 'unknown'}`;
const LATEST = Number.MAX_SAFE_INTEGER;

class ApiError extends Error {
  constructor(message: string, readonly status: number, readonly extra: Record<string, unknown> = {}) { super(message); }
}

function findHost(ref: string): PublicHost {
  const want = decodeURIComponent(ref).toLowerCase();
  const hosts = listHosts();
  const host = hosts.find((h) => h.id === ref || h.name.toLowerCase() === want);
  if (!host) throw new ApiError(`No host "${decodeURIComponent(ref)}"`, 404, { hosts: hosts.map((h) => ({ id: h.id, name: h.name })) });
  return host;
}

/** A request to `host`'s own API over its link; 503 while it is offline. */
async function callHost(host: PublicHost, method: 'GET' | 'POST', path: string, body?: unknown): Promise<{ status: number; body: unknown }> {
  const link = getLink(host.id);
  if (!link || host.status !== 'online') throw new ApiError(`${host.name} is ${host.status}`, 503, { offline: true });
  const [p, q = ''] = path.split('?');
  const res = await link.request({
    method, path: p!, query: q ? `?${q}` : '',
    headers: { accept: 'application/json', ...(body !== undefined ? { 'content-type': 'application/json' } : {}) },
    ...(body !== undefined ? { body: new TextEncoder().encode(JSON.stringify(body)) } : {}),
  });
  const text = await res.text();
  let parsed: unknown = text;
  try { parsed = JSON.parse(text); } catch {}
  return { status: res.status, body: parsed };
}

function fail(err: unknown): Response {
  if (err instanceof ApiError) return json({ error: err.message, ...err.extra }, err.status);
  throw err;
}

/** Answers what the host answered. */
const relay = (r: { status: number; body: unknown }) => json(r.body, r.status);

export function createHubSessionsRouter(): Router {
  const router = createRouter();

  router.post('/devices/api-keys', async (c) => {
    const body = await jsonObject<{ name?: string }>(c);
    const name = body?.name?.trim();
    if (!name) return json({ error: 'name is required' }, 400);
    const { device, token } = enrollDevice({ name, kind: 'api' });
    audit(actorOf(c), 'device.api-key', null, { deviceId: device.id, name });
    return json({ deviceId: device.id, token, note: 'Shown once. Send it as Authorization: Bearer <token>; revoke with POST /devices/:id/revoke.' }, 201);
  });

  router.get('/sessions/:host/:id', async (c) => {
    try {
      const host = findHost(c.req.param('host'));
      const id = c.req.param('id');
      if (host.status === 'online') {
        const r = await callHost(host, 'GET', '/sessions');
        const found = Array.isArray(r.body) ? (r.body as { id: string }[]).find((s) => s.id === id) : null;
        return found ? json({ ...found, hostId: host.id, hostName: host.name, hostStatus: host.status }) : json({ error: 'Session not found' }, 404);
      }
      const cached = hostSessions(host.id)?.sessions.find((s) => s.id === id);
      return cached ? json({ ...cached, hostId: host.id, hostName: host.name, hostStatus: host.status, stale: true }) : json({ error: 'Session not found' }, 404);
    } catch (err) { return fail(err); }
  });

  router.get('/sessions/:host/:id/messages', async (c) => {
    try {
      const host = findHost(c.req.param('host'));
      const limit = Math.min(500, Math.max(1, Number(c.req.query('limit')) || 50));
      const before = Number(c.req.query('before')) || LATEST;
      return relay(await callHost(host, 'GET', `/sessions/${encodeURIComponent(c.req.param('id'))}/messages?before_seq=${before}&limit=${limit}`));
    } catch (err) { return fail(err); }
  });

  router.post('/sessions', async (c) => {
    try {
      const body = await jsonObject<{ host?: string; cwd?: string; name?: string; provider?: string; model?: string | null; permissionMode?: string; message?: string }>(c);
      if (!body?.host || !body.cwd) return json({ error: 'host and cwd are required' }, 400);
      const host = findHost(body.host);
      const session = {
        cwd: body.cwd,
        ...(body.name ? { name: body.name } : {}),
        ...(body.provider ? { provider: body.provider } : {}),
        ...(body.model !== undefined ? { model: body.model } : {}),
        ...(body.permissionMode ? { permissionMode: body.permissionMode } : {}),
        defer_start: true,
      };
      if (host.status !== 'online') {
        const item = enqueue(host.id, { kind: 'session.create', session }, actorOf(c));
        return json({ queued: true, item, note: body.message ? 'The first message can be sent once the session exists.' : undefined }, 202);
      }
      const created = await callHost(host, 'POST', '/sessions', session);
      if (created.status >= 300) return relay(created);
      const s = created.body as { id: string };
      if (body.message?.trim()) await callHost(host, 'POST', `/sessions/${s.id}/messages`, { text: body.message });
      audit(actorOf(c), 'session.create', host.id, { id: s.id });
      return json({ ...(created.body as object), hostId: host.id, hostName: host.name }, 201);
    } catch (err) { return fail(err); }
  });

  router.post('/sessions/:host/:id/messages', async (c) => {
    try {
      const host = findHost(c.req.param('host'));
      const id = c.req.param('id');
      const body = await jsonObject<{ text?: string; images?: { media_type: string; data: string }[] }>(c);
      if (!body || (!body.text?.trim() && !body.images?.length)) return json({ error: 'text or images is required' }, 400);
      if (host.status !== 'online') {
        const item = enqueue(host.id, { kind: 'message', sessionId: id, text: body.text, images: body.images }, actorOf(c));
        return json({ ok: true, queued: true, item }, 202);
      }
      return relay(await callHost(host, 'POST', `/sessions/${encodeURIComponent(id)}/messages`, { text: body.text ?? '', ...(body.images ? { images: body.images } : {}) }));
    } catch (err) { return fail(err); }
  });

  const action = (verb: string, path: (id: string, c: Ctx) => string, body?: (c: Ctx) => Promise<unknown> | unknown) =>
    router.post(`/sessions/:host/:id/${verb}`, async (c) => {
      try {
        const host = findHost(c.req.param('host'));
        const id = encodeURIComponent(c.req.param('id'));
        const payload = body ? await body(c) : {};
        const r = await callHost(host, 'POST', path(id, c), payload);
        if (r.status < 300) audit(actorOf(c), `session.${verb}`, host.id, { id: c.req.param('id') });
        return relay(r);
      } catch (err) { return fail(err); }
    });

  action('stop', (id) => `/sessions/${id}/stop`);
  action('resume', (id) => `/sessions/${id}/resume`);
  action('archive', (id) => `/sessions/${id}/update`, () => ({ status: 'archived' }));
  action('unarchive', (id) => `/sessions/${id}/update`, () => ({ status: 'open' }));
  action('rename', (id) => `/sessions/${id}/update`, async (c) => {
    const b = await jsonObject<{ name?: string }>(c);
    if (!b?.name?.trim()) throw new ApiError('name is required', 400);
    return { name: b.name.trim() };
  });
  action('delete', (id, c) => `/sessions/${id}/delete${c.req.query('purge') === '1' ? '?purge=1' : ''}`);

  return router;
}

