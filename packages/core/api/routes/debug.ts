/**
 * Debug (CDP): find Chrome DevTools Protocol targets, connect to and
 * disconnect from one, and relay its raw CDP messages over a WebSocket.
 * A session's runtime snapshot (`GET /sessions/:id/debug`) lives with the
 * sessions routes.
 */

import { corsHeaders } from '../../config/config';
import { connectToTarget, disconnectTarget, discoverTargets, getConnection } from '../../handlers/cdp';
import { upgradeWebSocket } from '../http';
import { badBody, createRouter, jsonObject, type Router } from '../router';

export function createDebugRouter(): Router {
  const router = createRouter();

  router.get('/debug/targets', async (c) => {
    const url = new URL(c.req.url);
    const host = url.searchParams.get('host') || '127.0.0.1';
    const port = parseInt(url.searchParams.get('port') || '9229', 10);
    const targets = await discoverTargets(host, port);
    return Response.json(targets, { headers: corsHeaders });
  });

  router.post('/debug/connect', async (c) => {
    // An empty body connects to the default target (127.0.0.1:9229).
    const body = await jsonObject(c) ?? {};
    const host = (body.host as string) || '127.0.0.1';
    const port = (body.port as number) || 9229;
    const targetId = body.targetId as string | undefined;
    const conn = await connectToTarget(host, port, targetId);
    if (!conn) return Response.json({ error: 'Failed to connect' }, { status: 502, headers: corsHeaders });
    return Response.json({ connectionId: conn.id, host: conn.host, port: conn.port, targetId: conn.targetId }, { headers: corsHeaders });
  });

  router.post('/debug/disconnect', async (c) => {
    const body = await jsonObject(c);
    if (!body) return badBody();
    const connectionId = body.connectionId as string;
    if (connectionId) disconnectTarget(connectionId);
    return Response.json({ ok: true }, { headers: corsHeaders });
  });

  // Chrome DevTools Protocol relay.
  router.get('/debug/ws/:connectionId{.+}', (c) => {
    const connectionId = c.req.param('connectionId');
    if (!getConnection(connectionId)) return new Response('Debug connection not found', { status: 404 });
    return upgradeWebSocket(c, { type: 'cdp', connectionId });
  });

  return router;
}
