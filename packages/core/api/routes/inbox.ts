/**
 * Inbox: the open items (GitHub review requests, Slack mentions, …) waiting
 * on the user — list them, mark them done or read, link one to the session
 * working on it, decline a review, and poll GitHub now.
 */

import { corsHeaders } from '../../config/config';
import { declineReview, pollPullRequests } from '../../inbox/github';
import { getInboxItem, linkInboxSession, listOpenInbox, markInboxDone, markInboxRead } from '../../inbox/store';
import { alias, createRouter, type Ctx, type Router } from '../router';

// An unknown item is a 404. `ok: false` on a known one means it already was
// done / read (the calls are idempotent).
const inboxItemMissing = (id: string) => !getInboxItem(id) && Response.json({ error: 'Inbox item not found' }, { status: 404, headers: corsHeaders });

export function createInboxRouter(): Router {
  const router = createRouter();

  router.get('/inbox', () => Response.json(listOpenInbox(), { headers: corsHeaders }));
  // Static `refresh` ahead of `:id`.
  router.post('/inbox/refresh', async () => { await pollPullRequests(); return Response.json({ ok: true }, { headers: corsHeaders }); });
  router.post('/inbox/:id/done', (c) => inboxItemMissing(c.req.param('id')) || Response.json({ ok: markInboxDone(c.req.param('id')) }, { headers: corsHeaders }));
  router.post('/inbox/:id/read', (c) => inboxItemMissing(c.req.param('id')) || Response.json({ ok: markInboxRead(c.req.param('id')) }, { headers: corsHeaders }));

  const linkSession = async (c: Ctx) => {
    const id = c.req.param('id')!;
    const missing = inboxItemMissing(id);
    if (missing) return missing;
    const body = await c.req.json().catch(() => ({})) as { sessionId?: string };
    if (!body?.sessionId) return Response.json({ error: 'sessionId required' }, { status: 400, headers: corsHeaders });
    return Response.json({ ok: linkInboxSession(id, body.sessionId) }, { headers: corsHeaders });
  };
  router.post('/inbox/:id/link-session', linkSession);
  alias(router, 'POST /inbox/:id/session', 'POST /inbox/:id/link-session', linkSession);

  // Decline a review request: take yourself off the PR's reviewers on GitHub,
  // then close the item.
  router.post('/inbox/:id/decline-review', async (c) => {
    const missing = inboxItemMissing(c.req.param('id'));
    if (missing) return missing;
    try {
      await declineReview(c.req.param('id'));
      return Response.json({ ok: true }, { headers: corsHeaders });
    } catch (e) {
      return Response.json({ error: (e as Error).message }, { status: 400, headers: corsHeaders });
    }
  });

  return router;
}
