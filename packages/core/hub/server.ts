/**
 * The hub process (CODIBY_ROLE=hub, docs/hub.md). main.ts starts it instead
 * of the host bridge (index.ts): no sessions, agents or files of its own in
 * phase 1, only enrollment, the hosts' links and the proxy to them.
 *
 *   1. CORS preflight and public routes: /health, enrollment (one-time
 *      codes), the hosts' `WS /hub/link` (signed challenge), the bootstrap
 *      code (loopback only) and the API docs
 *   2. `deviceOnly`: an enrolled device's token for everything else
 */

import { randomUUID } from 'crypto';
import { mkdirSync, unlinkSync, writeFileSync } from 'fs';
import { dirname, join } from 'path';
import { Hono } from 'hono';
import type { ServerWebSocket } from 'bun';
import { deviceOnly } from '../api/access';
import type { BridgeEnv } from '../api/http';
import { routeDocs } from '../api/route-docs';
import { createHostsProxyRouter } from '../api/routes/hosts-proxy';
import { createHubPublicRouter, createHubRouter } from '../api/routes/hub';
import { createHubQueueRouter } from '../api/routes/hub-queue';
import { createHubSessionsRouter } from '../api/routes/hub-sessions';
import { createHubVoiceRouter } from '../api/routes/hub-voice';
import { createHubMemoryRouter } from '../api/routes/hub-memory';
import { createHubAggregatesRouter } from '../api/routes/hub-aggregates';
import { createHubPushPublicRouter, createHubPushRouter } from '../api/routes/hub-push';
import { createDeviceKeysRouter, createHubApprovalsRouter } from '../api/routes/hub-approvals';
import { startHubPush } from './push';
import { createDocsApp } from '../api/swagger';
import { withSchemas } from '../api/validate';
import { CODIBY_DIR, HOST, PORT, corsHeaders } from '../config/config';
import { APP_VERSION } from '../config/version';
import { log, logError } from '../lib/logger';
import { printBootstrapIfNeeded } from './enrollment';
import { getLink, linkClosed, linkMessage, linkOpened, onlineHostIds, startLinkHeartbeat, type LinkSocketState } from './links';
import { requeueInterrupted, startQueueSweeper } from './queue';
import { iceServersFor } from './ice';
import { markAllHostsOffline } from './store';

interface ProxySocketState {
  type: 'hub-proxy';
  hostId: string;
  path: string;
  query: string;
  ch?: string;
}

interface RtcSocketState {
  type: 'hub-rtc';
  hostId: string;
  deviceId: string;
  sid?: string;
}

type SocketState = LinkSocketState | ProxySocketState | RtcSocketState;

/** A device's signalling message, passed to its host with the session id and ICE servers. */
function rtcMessage(state: RtcSocketState, message: string | Buffer): void {
  const link = getLink(state.hostId);
  if (!link || !state.sid) return;
  let m: { t?: string; sdp?: string; sig?: string; candidate?: string; mid?: string };
  try { m = JSON.parse(typeof message === 'string' ? message : message.toString('utf8')); } catch { return; }
  if (m.t === 'offer' && typeof m.sdp === 'string' && typeof m.sig === 'string') {
    link.send({ t: 'rtc.offer', sid: state.sid, sdp: m.sdp, sig: m.sig, deviceId: state.deviceId, ice: iceServersFor(state.deviceId) });
  } else if (m.t === 'candidate' && typeof m.candidate === 'string') {
    link.send({ t: 'rtc.candidate', sid: state.sid, candidate: m.candidate, mid: m.mid ?? '0' });
  }
}

export function createHubApp(getPort: () => number): Hono<BridgeEnv> {
  const app = withSchemas(new Hono<BridgeEnv>(), routeDocs);
  app.options('*', () => new Response(null, { status: 204, headers: corsHeaders }));

  app.get('/health', () => Response.json(
    { status: 'ok', role: 'hub', version: APP_VERSION, hostsOnline: onlineHostIds().length },
    { headers: corsHeaders },
  ));
  app.route('/', createHubPublicRouter());
  app.route('/', createHubPushPublicRouter());
  app.route('/', createDeviceKeysRouter());
  app.route('/docs', createDocsApp(getPort, () => app));

  app.use('*', deviceOnly);
  app.route('/', createHubRouter());
  app.route('/', createHubQueueRouter());
  app.route('/', createHubAggregatesRouter());
  app.route('/', createHubSessionsRouter());
  app.route('/', createHubVoiceRouter());
  app.route('/', createHubMemoryRouter());
  app.route('/', createHubPushRouter());
  app.route('/', createHubApprovalsRouter());
  app.route('/', createHostsProxyRouter());

  app.notFound(() => Response.json({ error: 'Not found' }, { status: 404, headers: corsHeaders }));
  app.onError((err, c) => {
    if (err instanceof SyntaxError) return Response.json({ error: 'Request body must be JSON' }, { status: 400, headers: corsHeaders });
    logError(`[hub] ${c.req.method} ${c.req.path} failed: ${err instanceof Error ? err.stack || err.message : err}`);
    return Response.json({ error: err instanceof Error ? err.message : String(err) }, { status: 500, headers: corsHeaders });
  });
  return app;
}

export function startHub(): void {
  markAllHostsOffline();
  requeueInterrupted();
  const app = createHubApp(() => server.port!);

  const server = Bun.serve<SocketState>({
    port: PORT,
    hostname: HOST,
    idleTimeout: 255,
    fetch(req, srv) {
      return app.fetch(req, { server: srv });
    },
    websocket: {
      open(ws: ServerWebSocket<SocketState>) {
        const state = ws.data;
        if (state.type === 'hub-link') return linkOpened(ws, state);
        if (state.type === 'hub-rtc') {
          const rtcLink = getLink(state.hostId);
          if (!rtcLink) return ws.close(4503, 'host offline');
          state.sid = randomUUID();
          rtcLink.rtcOpen(state.sid, ws);
          // The device signs its fingerprint with this session id.
          ws.send(JSON.stringify({ t: 'session', sid: state.sid, hostId: state.hostId }));
          return;
        }
        const link = getLink(state.hostId);
        if (!link) return ws.close(4503, 'host offline');
        state.ch = link.openChannel(ws, state.path, state.query);
      },
      message(ws: ServerWebSocket<SocketState>, message) {
        // One bad frame must never take the hub (and every host's link) down.
        try {
          const state = ws.data;
          if (state.type === 'hub-link') return linkMessage(ws, state, message);
          if (state.type === 'hub-rtc') return rtcMessage(state, message);
          if (state.ch) getLink(state.hostId)?.deviceData(state.ch, typeof message === 'string' ? message : new Uint8Array(message));
        } catch (err) {
          logError(`[hub] socket message failed: ${err instanceof Error ? err.stack || err.message : err}`);
        }
      },
      close(ws: ServerWebSocket<SocketState>, code) {
        const state = ws.data;
        if (state.type === 'hub-link') return linkClosed(state);
        if (state.type === 'hub-rtc') { if (state.sid) getLink(state.hostId)?.rtcClosed(state.sid); return; }
        if (state.ch) getLink(state.hostId)?.deviceClosed(state.ch, code);
      },
    },
  });

  startLinkHeartbeat();
  startQueueSweeper();
  startHubPush();
  log(`[hub] Codiby hub ${APP_VERSION} listening on ${HOST}:${server.port}`);

  const portFile = process.env.CODIBY_CODE_PORT_FILE || join(CODIBY_DIR, 'server.port');
  try {
    mkdirSync(dirname(portFile), { recursive: true });
    writeFileSync(portFile, String(server.port));
  } catch {}
  const cleanup = () => { try { unlinkSync(portFile); } catch {} };
  process.on('exit', cleanup);
  process.on('SIGINT', () => { cleanup(); process.exit(0); });
  process.on('SIGTERM', () => { cleanup(); process.exit(0); });

  void printBootstrapIfNeeded((text) => console.log(text));
}
