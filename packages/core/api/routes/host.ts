/**
 * Host: the bridge's liveness probe, its identity and version, updating it in
 * place, and the UI's log lines.
 *
 * `createHealthRouter` serves the public `GET /health` (index.ts mounts it
 * before the auth gate); `createHostRouter` serves the rest, behind it.
 */

import { corsHeaders } from '../../config/config';
import { APP_VERSION } from '../../config/version';
import { BOOT_COMMIT, handleSelfUpdate, selfUpdateSupport } from '../../handlers/self-update';
import { log } from '../../lib/logger';
import { getHostIdentity } from '../../network/host-identity';
import { enabledProviders } from '../../config/node';
import { listProviders } from '../../provider/registry';
import { sessions } from '../../session/sessions';
import { alias, createRouter, type Ctx, type Router } from '../router';

export function createHealthRouter(): Router {
  const router = createRouter();
  router.get('/health', () => Response.json({ status: 'ok', sessions: sessions.size }, { headers: corsHeaders }));
  return router;
}

export function createHostRouter(): Router {
  const router = createRouter();

  // `appVersion` rides along so a desktop app can tell when a remote bridge is
  // older than itself, `canSelfUpdate` whether it may offer `/host/update`, and
  // `commit` when the restart that follows has actually landed. Peers ignore them.
  router.get('/host', () => {
    const update = selfUpdateSupport();
    return Response.json({
      ...getHostIdentity(),
      appVersion: APP_VERSION,
      commit: BOOT_COMMIT,
      canSelfUpdate: update.canSelfUpdate,
      providers: enabledProviders(listProviders()),
      ...(update.canSelfUpdate ? {} : { selfUpdateBlocker: update.reason }),
    }, { headers: corsHeaders });
  });

  const selfUpdate = () => handleSelfUpdate();
  router.post('/host/update', selfUpdate);
  alias(router, 'POST /self-update', 'POST /host/update', selfUpdate);

  const uiLog = async (c: Ctx) => {
    try {
      const body = await c.req.raw.json() as { msg: string };
      log(`[UI] ${body.msg}`);
    } catch {}
    return Response.json({ ok: true }, { headers: corsHeaders });
  };
  router.post('/logs', uiLog);
  alias(router, 'POST /ui-log', 'POST /logs', uiLog);

  return router;
}
