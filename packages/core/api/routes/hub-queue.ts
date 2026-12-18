/**
 * A host's offline queue on the hub (docs/hub.md, "Offline queue"): what
 * waits for it, adding an order, and cancelling one. Behind `deviceOnly`.
 * Messages to an offline host also land here on their own through the proxy
 * (api/routes/hosts-proxy.ts).
 */

import { corsHeaders } from '../../config/config';
import { QueueError, cancelQueued, enqueue, listQueue, type QueueInput } from '../../hub/queue';
import { getLink } from '../../hub/links';
import { deliverQueue } from '../../hub/queue';
import { getHost } from '../../hub/store';
import { createRouter, jsonObject, type Ctx, type Router } from '../router';

const json = (body: unknown, status = 200) => Response.json(body, { status, headers: corsHeaders });
const actorOf = (c: Ctx) => `device:${c.get('device')?.id ?? 'unknown'}`;

export function createHubQueueRouter(): Router {
  const router = createRouter();

  router.get('/hosts/:id/queue', (c) => {
    const hostId = c.req.param('id');
    if (!getHost(hostId)) return json({ error: 'Host not found' }, 404);
    return json({ items: listQueue(hostId) });
  });

  router.post('/hosts/:id/queue', async (c) => {
    const hostId = c.req.param('id');
    if (!getHost(hostId)) return json({ error: 'Host not found' }, 404);
    const body = await jsonObject<QueueInput>(c);
    if (!body) return json({ error: 'Body must be an object' }, 400);
    try {
      const item = enqueue(hostId, body, actorOf(c));
      // Online already: it goes out now, in order with anything still waiting.
      const link = getLink(hostId);
      if (link) void deliverQueue(link).catch(() => {});
      return json(item, 202);
    } catch (err) {
      if (err instanceof QueueError) return json({ error: err.message }, err.status);
      throw err;
    }
  });

  router.post('/hosts/:id/queue/:qid/cancel', (c) => {
    const item = cancelQueued(c.req.param('id'), c.req.param('qid'), actorOf(c));
    return item ? json(item) : json({ error: 'Not waiting in this host\'s queue' }, 404);
  });

  return router;
}
