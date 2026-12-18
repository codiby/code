/**
 * Skills: CRUD over skills from every agent convention (claude / opencode /
 * .agent), at user or project scope. `source` is a field on each object, not a
 * route segment; a skill is addressed by the opaque `id` the list returns.
 */

import { handleCreateSkill, handleDeleteSkill, handleGetSkill, handleListSkills, handleUpdateSkill } from '../../handlers/skills';
import { alias, createRouter, type Ctx, type Router } from '../router';

export function createSkillsRouter(): Router {
  const router = createRouter();

  router.get('/skills', (c) => {
    const q = new URL(c.req.url).searchParams;
    return handleListSkills(q.get('scope'), q.get('root'));
  });
  router.post('/skills', async (c) => {
    const q = new URL(c.req.url).searchParams;
    let body: any = {};
    try { body = await c.req.raw.json(); } catch {}
    return handleCreateSkill(q.get('scope'), q.get('root'), body);
  });
  router.get('/skills/:id', (c) => handleGetSkill(c.req.param('id')));

  const update = async (c: Ctx) => {
    let body: any = {};
    try { body = await c.req.raw.json(); } catch {}
    return handleUpdateSkill(c.req.param('id')!, body);
  };
  const remove = (c: Ctx) => handleDeleteSkill(c.req.param('id')!);
  router.post('/skills/:id/update', update);
  router.post('/skills/:id/delete', remove);
  alias(router, 'PUT /skills/:id', 'POST /skills/:id/update', update);
  alias(router, 'DELETE /skills/:id', 'POST /skills/:id/delete', remove);

  return router;
}
