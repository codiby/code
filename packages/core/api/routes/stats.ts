/** Stats: the overview numbers (turns, lines, PRs, per-session diffs) for a set of sessions. */

import { corsHeaders } from '../../config/config';
import { buildOverview } from '../../stats/overview';
import { createRouter, type Router } from '../router';

export function createStatsRouter(): Router {
  const router = createRouter();

  // POST so the scope (a project's session ids) travels in the body.
  router.post('/stats/overview', async (c) => {
    try {
      const body = await c.req.json() as { sessionIds?: unknown; days?: unknown };
      const sessionIds = Array.isArray(body.sessionIds) ? body.sessionIds.filter((x): x is string => typeof x === 'string') : [];
      const days = typeof body.days === 'number' ? body.days : 7;
      return Response.json(await buildOverview({ sessionIds, days }), { headers: corsHeaders });
    } catch (e) {
      return Response.json({ error: (e as Error).message }, { status: 400, headers: corsHeaders });
    }
  });

  return router;
}
