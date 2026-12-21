/**
 * WebSocket upgrades: the multiplexed frontend socket, the phone agent, the
 * legacy per-session browser feed, voice mode and composer dictation. The
 * LSP and CDP sockets live with their own routers.
 */

import { parseSampleRate } from '../../integrations/dictation';
import { describeClientOrigin } from '../../network/client-origin';
import { sessions } from '../../session/sessions';
import { peerAddress, upgradeWebSocket } from '../http';
import { createRouter, type Router } from '../router';

export function createWebSocketsRouter(): Router {
  const router = createRouter();

  // Single multiplexed frontend WebSocket.
  router.get('/ws', (c) => {
    // Capture where this client actually is at upgrade time: the socket peer
    // says whether their browser runs on this machine, and the Host header
    // says what name they reached us under. Both are gone by the time the
    // `websocket.open` handler runs, so they ride along in `data`. See
    // network/client-origin.ts for what the agent does with it.
    const rawOrigin = describeClientOrigin(peerAddress(c), c.req.header('host') ?? null, c.req.raw.headers);
    const origin = c.req.query('remote') === '1' && !rawOrigin.remote
      ? { ...rawOrigin, remote: true, route: 'ssh-tunnel' as const }
      : rawOrigin;
    return upgradeWebSocket(c, { type: 'frontend', origin, openSessionsOnly: c.req.query('sessions') === 'open' });
  });

  // Phone agent — the Android app dials in so agents can read and drive the
  // phone. See integrations/phone.ts.
  router.get('/phone/ws', (c) => upgradeWebSocket(c, { type: 'phone' }));

  // Legacy per-session browser WebSocket. Remote sessions connect to their
  // remote bridge's own /browser/ws directly through the tunnel, so this is
  // local-only now.
  router.get('/browser/ws/:sessionId', (c) => {
    const sessionId = c.req.param('sessionId');
    if (!sessions.get(sessionId)) return new Response('Session not found', { status: 404 });
    return upgradeWebSocket(c, { type: 'browser', sessionId });
  });

  // Voice mode: mic audio in, spoken replies out; see integrations/voice.ts.
  router.get('/voice/ws/:sessionId', (c) => {
    const sessionId = c.req.param('sessionId');
    if (!sessions.has(sessionId)) return new Response('Session not found', { status: 404 });
    return upgradeWebSocket(c, { type: 'voice', sessionId });
  });

  // Composer dictation: PCM16 in, live transcript out; see integrations/dictation.ts.
  router.get('/dictation/ws', (c) => upgradeWebSocket(c, { type: 'dictation', sampleRate: parseSampleRate(c.req.query('sample_rate') ?? null) }));

  // Raw TCP port tunnel to 127.0.0.1:<port> (primarily used over the hub link;
  // see network/hub-tcp-tunnel.ts).
  router.get('/tcp/ws', (c) => {
    const port = Number(c.req.query('port'));
    if (!Number.isInteger(port) || port < 1 || port > 65535) {
      return new Response('Invalid port', { status: 400 });
    }
    return upgradeWebSocket(c, { type: 'tcp-tunnel', port });
  });

  // Ephemeral remote shell / command exec (network/remote-shell.ts).
  router.get('/shell/ws', (c) => upgradeWebSocket(c, {
    type: 'remote-shell',
    cwd: c.req.query('cwd') ?? null,
    cols: Number(c.req.query('cols')) || undefined,
    rows: Number(c.req.query('rows')) || undefined,
    cmd: c.req.query('cmd') ?? null,
    tty: c.req.query('tty') === '1',
  }));

  // Streaming file transfer & sync (network/remote-xfer.ts).
  router.get('/xfer/ws', (c) => upgradeWebSocket(c, { type: 'remote-xfer' }));

  return router;
}
