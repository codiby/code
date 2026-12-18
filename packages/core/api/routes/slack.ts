/**
 * Slack (Socket Mode): connect and disconnect workspaces, read and answer
 * threads, react, open DMs, and search the emoji list. Tokens never leave this
 * machine: the status endpoint reports who is connected, not the credentials.
 */

import { corsHeaders } from '../../config/config';
import { searchEmoji } from '../../inbox/emoji';
import { configureSlack, disconnectSlack, moveSlackConnection, slackOpenDm, slackReact, slackReply, slackStatuses, slackThread, SLACK_MANIFEST } from '../../inbox/slack';
import { markInboxDone } from '../../inbox/store';
import { alias, createRouter, type Ctx, type Router } from '../router';

export function createSlackRouter(): Router {
  const router = createRouter();

  router.get('/integrations/slack', () => Response.json({ connections: slackStatuses(), manifest: SLACK_MANIFEST }, { headers: corsHeaders }));

  // Static before `:id`.
  const emoji = (c: Ctx) => Response.json(searchEmoji(new URL(c.req.url).searchParams.get('q') ?? ''), { headers: corsHeaders });
  router.get('/integrations/slack/emoji', emoji);
  alias(router, 'GET /integrations/slack-emoji', 'GET /integrations/slack/emoji', emoji);

  const connect = async (c: Ctx) => {
    try {
      const body = await c.req.json() as { appToken?: string; userToken?: string };
      return Response.json(await configureSlack(c.req.param('id')!, body.appToken ?? '', body.userToken ?? ''), { headers: corsHeaders });
    } catch (e) {
      return Response.json({ error: (e as Error).message }, { status: 400, headers: corsHeaders });
    }
  };
  const disconnect = (c: Ctx) => { disconnectSlack(c.req.param('id')!); return Response.json({ ok: true }, { headers: corsHeaders }); };
  router.post('/integrations/slack/:id/connect', connect);
  router.post('/integrations/slack/:id/disconnect', disconnect);
  alias(router, 'PUT /integrations/slack/:id', 'POST /integrations/slack/:id/connect', connect);
  alias(router, 'DELETE /integrations/slack/:id', 'POST /integrations/slack/:id/disconnect', disconnect);

  router.post('/integrations/slack/:id/move', async (c) => {
    try {
      const body = await c.req.json() as { to?: string };
      if (!body.to) throw new Error('to is required');
      return Response.json(moveSlackConnection(c.req.param('id'), body.to), { headers: corsHeaders });
    } catch (e) {
      return Response.json({ error: (e as Error).message }, { status: 400, headers: corsHeaders });
    }
  });
  router.get('/integrations/slack/:id/thread', async (c) => {
    const u = new URL(c.req.url);
    if (!u.searchParams.get('channel') || !u.searchParams.get('ts')) {
      return Response.json({ error: 'channel and ts are required' }, { status: 400, headers: corsHeaders });
    }
    try {
      const limit = Number(u.searchParams.get('limit')) || undefined;
      const msgs = await slackThread(c.req.param('id'), u.searchParams.get('channel') ?? '', u.searchParams.get('ts') ?? '', u.searchParams.get('threadTs') || null, limit);
      return Response.json(msgs, { headers: corsHeaders });
    } catch (e) {
      return Response.json({ error: (e as Error).message }, { status: 400, headers: corsHeaders });
    }
  });
  router.post('/integrations/slack/:id/reply', async (c) => {
    try {
      const body = await c.req.json() as { channel?: string; threadTs?: string | null; text?: string; itemId?: string };
      if (!body.channel || !body.text?.trim()) throw new Error('channel and text are required');
      await slackReply(c.req.param('id'), body.channel, body.threadTs ?? null, body.text);
      if (body.itemId) markInboxDone(body.itemId);
      return Response.json({ ok: true }, { headers: corsHeaders });
    } catch (e) {
      return Response.json({ error: (e as Error).message }, { status: 400, headers: corsHeaders });
    }
  });
  router.post('/integrations/slack/:id/react', async (c) => {
    try {
      const b = await c.req.json() as { channel?: string; ts?: string; name?: string; remove?: boolean };
      if (!b.channel || !b.ts || !b.name) throw new Error('channel, ts and name are required');
      await slackReact(c.req.param('id'), b.channel, b.ts, b.name, !!b.remove);
      return Response.json({ ok: true }, { headers: corsHeaders });
    } catch (e) {
      return Response.json({ error: (e as Error).message }, { status: 400, headers: corsHeaders });
    }
  });
  router.post('/integrations/slack/:id/dm', async (c) => {
    try {
      const b = await c.req.json() as { user?: string };
      if (!b.user) throw new Error('user is required');
      return Response.json(await slackOpenDm(c.req.param('id'), b.user), { headers: corsHeaders });
    } catch (e) {
      return Response.json({ error: (e as Error).message }, { status: 400, headers: corsHeaders });
    }
  });

  return router;
}
