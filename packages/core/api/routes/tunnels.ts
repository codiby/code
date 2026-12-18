/**
 * The bridge owns the SSH tunnels to remotes; the window only asks for them.
 *
 * The desktop app used to run its own `ssh` masters from the Electron main
 * process. Now the bridge runs them on its own host, with that host's
 * `~/.ssh/config`, keys and agent — on a WSL base that is the distro, not
 * Windows. A tunnel's local port is bound on the bridge's host; the window
 * connects to `127.0.0.1:<port>` directly (WSL publishes the distro's
 * loopback listeners on Windows' localhost), so traffic takes no extra hop.
 *
 * These routes start processes and open ports, so they only answer a real
 * loopback connection, never a bearer token: the router gates them all.
 *
 *   POST /remote-tunnels/:id/acquire         → { port }
 *   POST /remote-tunnels/:id/release
 *   GET  /remote-tunnels/:id/status          → { status, lastError }
 *   POST /remote-tunnels/:id/disconnect
 *   POST /remote-tunnels/:id/probe           → probeRemoteHealth
 *   GET  /remote-tunnels/:id/forwards        → [{ localPort, remotePort, label? }]
 *   POST /remote-tunnels/:id/forwards        { remotePort, localPort?, label? } → { localPort }
 *   POST /remote-tunnels/:id/forwards/remove ?localPort=&remotePort=
 *   GET  /remote-tunnels/events              → text/event-stream of { remoteId, status, lastError, port }
 */

import { corsHeaders } from '../../config/config';
import {
  acquireTunnel, addPortForward, disconnectTunnel, getTunnelLocalPort, getTunnelStatus,
  listActiveForwards, onTunnelStatus, probeRemoteHealth, releaseTunnel, removePortForward,
} from '../../network/ssh-tunnel';
import { loopbackOnly } from '../access';
import { alias, createRouter, json, type Ctx, type Router } from '../router';

/** One status change as the window consumes it: the port rides along because
 *  it changes whenever an ssh master respawns. */
export interface TunnelStatusEvent { remoteId: string; status: string; lastError: string | null; port: number | null }

function events(req: Request): Response {
  const encoder = new TextEncoder();
  let stop = () => {};
  const stream = new ReadableStream<Uint8Array>({
    start(controller) {
      const send = (chunk: string) => { try { controller.enqueue(encoder.encode(chunk)); } catch { stop(); } };
      const off = onTunnelStatus((remoteId, status, lastError) => {
        const event: TunnelStatusEvent = { remoteId, status, lastError, port: getTunnelLocalPort(remoteId) };
        send(`data: ${JSON.stringify(event)}\n\n`);
      });
      // A comment line every 25 s keeps idle connections from being reaped.
      const ping = setInterval(() => send(': ping\n\n'), 25_000);
      stop = () => { off(); clearInterval(ping); };
      req.signal.addEventListener('abort', () => { stop(); try { controller.close(); } catch {} });
      send(': ok\n\n');
    },
    cancel() { stop(); },
  });
  return new Response(stream, {
    headers: { ...corsHeaders, 'Content-Type': 'text/event-stream', 'Cache-Control': 'no-cache', Connection: 'keep-alive' },
  });
}

/** Runs a tunnel action and turns a thrown error into a 500 with its message. */
function action(run: (remoteId: string, c: Ctx) => Promise<Response> | Response) {
  return async (c: Ctx) => {
    try {
      return await run(c.req.param('rid')!, c);
    } catch (e) {
      return json({ error: (e as Error).message || String(e) }, 500);
    }
  };
}

function portNumber(value: unknown): number | null {
  const n = Number(value);
  return Number.isInteger(n) && n >= 1 && n <= 65535 ? n : null;
}

export function createTunnelsRouter(): Router {
  const router = createRouter();
  router.use('/remote-tunnels/*', loopbackOnly('Tunnels require a local connection'));

  router.get('/remote-tunnels/events', (c) => events(c.req.raw));
  router.post('/remote-tunnels/:rid/acquire', action(async (rid) => {
    const { localTunnelPort } = await acquireTunnel(rid);
    return json({ port: localTunnelPort });
  }));
  router.post('/remote-tunnels/:rid/release', action((rid) => {
    releaseTunnel(rid);
    return json({ ok: true });
  }));
  router.get('/remote-tunnels/:rid/status', action((rid) => json(getTunnelStatus(rid))));
  router.post('/remote-tunnels/:rid/disconnect', action(async (rid) => {
    await disconnectTunnel(rid);
    return json({ ok: true });
  }));
  router.post('/remote-tunnels/:rid/probe', action(async (rid) => json(await probeRemoteHealth(rid))));
  router.get('/remote-tunnels/:rid/forwards', action((rid) => json(listActiveForwards(rid))));
  router.post('/remote-tunnels/:rid/forwards', action(async (rid, c) => {
    const body = await c.req.raw.json().catch(() => ({})) as { remotePort?: unknown; localPort?: unknown; label?: unknown };
    const remotePort = portNumber(body.remotePort);
    if (remotePort === null) return json({ error: 'remotePort must be a port number' }, 400);
    const localPort = body.localPort == null ? null : portNumber(body.localPort);
    if (body.localPort != null && localPort === null) return json({ error: 'localPort must be a port number' }, 400);
    return json(await addPortForward(rid, remotePort, localPort, typeof body.label === 'string' ? body.label : undefined));
  }));

  const removeForward = action(async (rid, c) => {
    const localPort = Number(c.req.query('localPort'));
    const remotePort = Number(c.req.query('remotePort'));
    if (!Number.isInteger(localPort) || !Number.isInteger(remotePort)) return json({ error: 'localPort and remotePort are required' }, 400);
    await removePortForward(rid, localPort, remotePort);
    return json({ ok: true });
  });
  router.post('/remote-tunnels/:rid/forwards/remove', removeForward);
  alias(router, 'DELETE /remote-tunnels/:rid/forwards', 'POST /remote-tunnels/:rid/forwards/remove', removeForward);

  return router;
}
