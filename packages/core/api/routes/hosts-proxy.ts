/**
 * The hub's proxy to its hosts (docs/hub.md, "Hub API → Proxy"): a device's
 * `GET|POST /hosts/:id/api/<path>` runs as `<path>` on that host, and
 * `/hosts/:id/ws` is the host's `/ws`, both over the host's link. The host
 * checks every request against the permissions it grants (link/client.ts).
 * Behind `deviceOnly` (hub/server.ts).
 */

import { corsHeaders } from '../../config/config';
import { getLink } from '../../hub/links';
import { enqueue } from '../../hub/queue';
import { iceServersFor } from '../../hub/ice';
import { getHost } from '../../hub/store';
import { requestHeaders } from '../../link/protocol';
import { upgradeWebSocket } from '../http';
import { createRouter, type Ctx, type Router } from '../router';

/** 503 `{ offline: true }` while the host has no link; null when it does. */
function unavailable(hostId: string): Response | null {
  const host = getHost(hostId);
  if (!host) return Response.json({ error: 'Host not found' }, { status: 404, headers: corsHeaders });
  if (host.status === 'needs_update') return Response.json({ error: 'Host needs an update', needsUpdate: true }, { status: 503, headers: corsHeaders });
  if (!getLink(hostId)) return Response.json({ error: 'Host offline', offline: true }, { status: 503, headers: corsHeaders });
  return null;
}

/** The query string without the device's token. */
function forwardedQuery(url: URL): string {
  const params = new URLSearchParams(url.search);
  params.delete('t');
  const q = params.toString();
  return q ? `?${q}` : '';
}

export function createHostsProxyRouter(): Router {
  const router = createRouter();

  const socket = (c: Ctx) => {
    const hostId = c.req.param('id')!;
    const blocked = unavailable(hostId);
    if (blocked) return blocked;
    return upgradeWebSocket(c, { type: 'hub-proxy', hostId, path: '/ws', query: forwardedQuery(new URL(c.req.url)) });
  };
  router.get('/hosts/:id/ws', socket);

  // Signalling for a direct WebRTC channel to the host (link/p2p.ts).
  router.get('/hosts/:id/rtc', (c) => {
    const hostId = c.req.param('id');
    const blocked = unavailable(hostId);
    if (blocked) return blocked;
    return upgradeWebSocket(c, { type: 'hub-rtc', hostId, deviceId: c.get('device')!.id });
  });

  router.get('/hub/ice', (c) => Response.json({ iceServers: iceServersFor(c.get('device')!.id) }, { headers: corsHeaders }));
  // Clients that build `${base}/ws` from a host's API base land here.
  router.get('/hosts/:id/api/ws', socket);
  // Composer dictation on the host (Deepgram, integrations/dictation.ts).
  router.get('/hosts/:id/api/dictation/ws', (c) => {
    const hostId = c.req.param('id');
    const blocked = unavailable(hostId);
    if (blocked) return blocked;
    return upgradeWebSocket(c, { type: 'hub-proxy', hostId, path: '/dictation/ws', query: forwardedQuery(new URL(c.req.url)) });
  });
  // Phone access: the phone dials each host so its agents can read and drive
  // it (integrations/phone.ts).
  router.get('/hosts/:id/api/phone/ws', (c) => {
    const hostId = c.req.param('id');
    const blocked = unavailable(hostId);
    if (blocked) return blocked;
    return upgradeWebSocket(c, { type: 'hub-proxy', hostId, path: '/phone/ws', query: '' });
  });
  // Raw TCP port forward to loopback on the host (network/hub-tcp-tunnel.ts).
  router.get('/hosts/:id/tcp', (c) => {
    const hostId = c.req.param('id')!;
    const blocked = unavailable(hostId);
    if (blocked) return blocked;
    const port = Number(c.req.query('port'));
    if (!Number.isInteger(port) || port < 1 || port > 65535) {
      return Response.json({ error: 'port must be an integer between 1 and 65535' }, { status: 400, headers: corsHeaders });
    }
    return upgradeWebSocket(c, { type: 'hub-proxy', hostId, path: '/tcp/ws', query: `?port=${port}` });
  });
  // Ephemeral remote shell / command exec on the host (network/remote-shell.ts).
  router.get('/hosts/:id/shell', (c) => {
    const hostId = c.req.param('id')!;
    const blocked = unavailable(hostId);
    if (blocked) return blocked;
    return upgradeWebSocket(c, { type: 'hub-proxy', hostId, path: '/shell/ws', query: forwardedQuery(new URL(c.req.url)) });
  });
  // Streaming file transfer / sync on the host (network/remote-xfer.ts).
  router.get('/hosts/:id/xfer', (c) => {
    const hostId = c.req.param('id')!;
    const blocked = unavailable(hostId);
    if (blocked) return blocked;
    return upgradeWebSocket(c, { type: 'hub-proxy', hostId, path: '/xfer/ws', query: '' });
  });

  const proxy = async (c: Ctx) => {
    const hostId = c.req.param('id')!;
    const url = new URL(c.req.url);
    const prefix = `/hosts/${hostId}/api`;
    const path = url.pathname.slice(prefix.length) || '/';
    const blocked = unavailable(hostId);
    if (blocked) {
      // A message to an offline host waits in its queue instead of failing.
      const message = c.req.method === 'POST' && blocked.status === 503 && path.match(/^\/sessions\/([^/]+)\/messages$/);
      if (!message) return blocked;
      const body = await c.req.json().catch(() => null) as { text?: string; images?: { media_type: string; data: string }[] } | null;
      if (!body) return blocked;
      try {
        const item = enqueue(hostId, { kind: 'message', sessionId: decodeURIComponent(message[1]!), text: body.text, images: body.images }, `device:${c.get('device')?.id ?? 'unknown'}`);
        return Response.json({ ok: true, queued: true, item }, { status: 202, headers: corsHeaders });
      } catch {
        return blocked;
      }
    }
    const body = c.req.method === 'POST' ? new Uint8Array(await c.req.arrayBuffer()) : undefined;
    const res = await getLink(hostId)!.request({
      method: c.req.method, path, query: forwardedQuery(url), headers: requestHeaders(c.req.raw.headers), body,
    });
    const headers = new Headers(res.headers);
    for (const [k, v] of Object.entries(corsHeaders)) headers.set(k, v);
    return new Response(res.body, { status: res.status, headers });
  };
  router.get('/hosts/:id/api/*', proxy);
  router.post('/hosts/:id/api/*', proxy);

  return router;
}
