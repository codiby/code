/**
 * The hub's push notifications (hub/push.ts): a device registers its FCM
 * token and checks or tests delivery behind `deviceOnly`; the Firebase key is
 * set from a shell on the hub (`POST /hub/push/firebase`, loopback only) or
 * with `CODIBY_FIREBASE_SERVICE_ACCOUNT`.
 */

import { ServiceAccountError } from '../../agent/push/serviceAccount';
import { corsHeaders } from '../../config/config';
import { pushStatus, pushToHubDevices, saveServiceAccountFile } from '../../hub/push';
import { audit, setDevicePushToken } from '../../hub/store';
import { loopbackOnly } from '../access';
import { createRouter, jsonObject, type Router } from '../router';

const json = (body: unknown, status = 200) => Response.json(body, { status, headers: corsHeaders });

export function createHubPushPublicRouter(): Router {
  const router = createRouter();
  router.post('/hub/push/firebase', loopbackOnly('Only from a shell on the hub'), async (c) => {
    try {
      const sa = saveServiceAccountFile(await c.req.text());
      audit('local', 'push.firebase', null, { projectId: sa.projectId });
      return json(pushStatus());
    } catch (err) {
      if (err instanceof ServiceAccountError) return json({ error: err.message }, 400);
      throw err;
    }
  });
  return router;
}

export function createHubPushRouter(): Router {
  const router = createRouter();

  router.get('/hub/push', () => json(pushStatus()));

  router.post('/hub/push/register', async (c) => {
    const body = await jsonObject<{ fcmToken?: string | null; platform?: string }>(c);
    if (!body) return json({ error: 'Body must be an object' }, 400);
    const device = c.get('device')!;
    const platform = body.platform === 'ios' ? 'ios' : 'android';
    setDevicePushToken(device.id, body.fcmToken || null, body.fcmToken ? platform : null);
    return json(pushStatus());
  });

  router.post('/hub/push/test', async (c) => {
    const result = await pushToHubDevices({
      type: 'notify', title: 'Codiby hub', text: 'Push from your hub works.', priority: 'normal',
      sessionId: '', sessionName: 'Codiby hub', quiet: false,
    }, 'hub');
    return json({ ...result, ...pushStatus() });
  });

  return router;
}
