/**
 * Requirements: a session's target and its checklist of verifiable
 * requirements, their event log, runs, and the change proposals made against
 * them. Approving, deleting, waiving and resolving proposals are user-only
 * routes; the agent's equivalents live in the SDK MCP server and are
 * append-only.
 */

import {
  handleAddRequirements, handleCreateProposal, handleDeleteRequirement, handleGetRequirements, handleListRequirementEvents,
  handleResolveProposal, handleRunRequirements, handleSetTarget, handleUpdateRequirement,
} from '../../handlers/requirements';
import { alias, createRouter, type Ctx, type Router } from '../router';

export function createRequirementsRouter(): Router {
  const router = createRouter();

  router.get('/sessions/:id/requirements', (c) => handleGetRequirements(c.req.param('id')));
  router.post('/sessions/:id/requirements', (c) => handleAddRequirements(c.req.param('id'), c.req.raw));

  // Static segments ahead of `:rid`, so `target` is never read as a requirement id.
  const setTarget = (c: Ctx) => handleSetTarget(c.req.param('id')!, c.req.raw);
  router.post('/sessions/:id/requirements/target/update', setTarget);
  alias(router, 'PUT /sessions/:id/requirements/target', 'POST /sessions/:id/requirements/target/update', setTarget);
  router.get('/sessions/:id/requirements/events', (c) => handleListRequirementEvents(c.req.param('id'), c.req.raw));
  router.post('/sessions/:id/requirements/run', (c) => handleRunRequirements(c.req.param('id'), c.req.raw));

  const update = (c: Ctx) => handleUpdateRequirement(c.req.param('id')!, c.req.param('rid')!, c.req.raw);
  router.post('/sessions/:id/requirements/:rid/update', update);
  alias(router, 'PATCH /sessions/:id/requirements/:rid', 'POST /sessions/:id/requirements/:rid/update', update);

  const remove = (c: Ctx) => handleDeleteRequirement(c.req.param('id')!, c.req.param('rid')!);
  router.post('/sessions/:id/requirements/:rid/delete', remove);
  alias(router, 'DELETE /sessions/:id/requirements/:rid', 'POST /sessions/:id/requirements/:rid/delete', remove);

  router.post('/sessions/:id/requirements/:rid/proposals', (c) => handleCreateProposal(c.req.param('id'), c.req.param('rid'), c.req.raw));
  router.post('/sessions/:id/proposals/:pid/approve', (c) => handleResolveProposal(c.req.param('id'), c.req.param('pid'), 'approved'));
  router.post('/sessions/:id/proposals/:pid/reject', (c) => handleResolveProposal(c.req.param('id'), c.req.param('pid'), 'rejected'));

  return router;
}
