/**
 * Published ports: a session's public port forwards. The same forwards the
 * agent opens through `ui_forward_port`, so the user can publish one it
 * missed or take one down without asking it to.
 */

import { handleAddPublishedPort, handleListPublishedPorts, handleRemovePublishedPort } from '../../handlers/published-ports';
import { alias, createRouter, type Ctx, type Router } from '../router';

export function createPublishedPortsRouter(): Router {
  const router = createRouter();

  router.get('/sessions/:id/published-ports', (c) => handleListPublishedPorts(c.req.param('id')));
  router.post('/sessions/:id/published-ports', (c) => handleAddPublishedPort(c.req.param('id'), c.req.raw));

  const remove = (c: Ctx) => handleRemovePublishedPort(c.req.param('id')!, Number(c.req.param('publicPort')));
  router.post('/sessions/:id/published-ports/:publicPort/delete', remove);
  alias(router, 'DELETE /sessions/:id/published-ports/:publicPort', 'POST /sessions/:id/published-ports/:publicPort/delete', remove);

  return router;
}
