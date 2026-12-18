/**
 * Mobile: the phone app's pairing token (read and rotate, desktop UI only),
 * a test push notification, and the compact Home snapshot for Android.
 */

import { handleMobileNotifyTest, handleMobilePair, handleMobilePairRegenerate } from '../../handlers/mobile';
import { handleMobileHome } from '../../handlers/mobile-home';
import { trackedProcesses } from '../../handlers/processes';
import { getHostIdentity } from '../../network/host-identity';
import { sessions } from '../../session/sessions';
import { loadPreferences } from '../../session/storage';
import { sessionListStatus, type SessionListStatus } from '../../types';
import { localUiOnly } from '../access';
import { createRouter, type Router } from '../router';

/** What this router needs from index.ts. */
export interface MobileDeps {
  buildFullSessionList(status?: SessionListStatus): any[];
  /** The connected frontend WebSockets, closed when the token rotates. */
  frontendClients: Set<any>;
}

export function createMobileRouter(deps: MobileDeps): Router {
  const router = createRouter();

  // One compact, gzipped, ETagged snapshot for the Android Home.
  // `?sessions=open` leaves the archived ones out, and `?sessions=archived`
  // brings only those, for when the phone shows them; `archivedCount` always.
  router.get('/mobile/home', (c) => {
    const status = sessionListStatus(c.req.query('sessions'));
    const archivedCount = [...sessions.values()].filter((s) => s.status === 'archived').length;
    return handleMobileHome(c.req.raw, deps.buildFullSessionList(status), loadPreferences(), getHostIdentity().hostId, archivedCount);
  });

  // The page asking must be the desktop UI itself: the token is the key to
  // everything owner-verified, and a localhost CLI (the agent's own shell among
  // them) could otherwise read it with one curl and present it.
  router.get('/mobile/pair', localUiOnly, () => handleMobilePair());
  router.post('/mobile/pair/regenerate', localUiOnly, async () => {
    const res = await handleMobilePairRegenerate();
    // Kick already-authenticated WebSockets so they reconnect with the new
    // token. Localhost clients (the desktop UI) bypass auth and reconnect
    // transparently; remote clients (mobile) will fail re-auth until they
    // re-pair via QR.
    for (const ws of [...deps.frontendClients]) {
      try { ws.close(4401, 'Token rotated'); } catch {}
    }
    for (const tp of trackedProcesses.values()) {
      for (const ws of [...tp.viewers]) {
        try { ws.close(4401, 'Token rotated'); } catch {}
      }
    }
    return res;
  });
  router.post('/mobile/notify-test', (c) => handleMobileNotifyTest(c.req.raw));

  return router;
}
