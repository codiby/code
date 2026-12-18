/**
 * Automations: scheduled or webhook-triggered prompts — create, edit,
 * delete, run now, receive their webhook, and read or cancel their runs.
 */

import {
  handleAutomationWebhook, handleCancelAutomationRun, handleCreateAutomation, handleDeleteAutomation, handleGetAutomation,
  handleGetAutomationRun, handleListAutomationRuns, handleListAutomations, handleRunAutomation, handleUpdateAutomation,
} from '../../handlers/automations';
import { alias, createRouter, type Ctx, type Router } from '../router';

export function createAutomationsRouter(): Router {
  const router = createRouter();

  router.get('/automations', () => handleListAutomations());
  router.post('/automations', (c) => handleCreateAutomation(c.req.raw));
  router.get('/automations/:id', (c) => handleGetAutomation(c.req.param('id')));

  const update = (c: Ctx) => handleUpdateAutomation(c.req.param('id')!, c.req.raw);
  router.post('/automations/:id/update', update);
  alias(router, 'PATCH /automations/:id', 'POST /automations/:id/update', update);

  const remove = (c: Ctx) => handleDeleteAutomation(c.req.param('id')!);
  router.post('/automations/:id/delete', remove);
  alias(router, 'DELETE /automations/:id', 'POST /automations/:id/delete', remove);

  router.post('/automations/:id/run', (c) => handleRunAutomation(c.req.param('id')));
  router.post('/automations/:id/webhook', (c) => handleAutomationWebhook(c.req.param('id'), c.req.raw));
  router.get('/automations/:id/runs', (c) => handleListAutomationRuns(c.req.param('id'), c.req.raw));
  router.get('/automations/:id/runs/:runId', (c) => handleGetAutomationRun(c.req.param('id'), c.req.param('runId')));
  router.get('/automations/:id/runs/:runId/result', (c) => handleGetAutomationRun(c.req.param('id'), c.req.param('runId'), true));
  router.post('/automations/:id/runs/:runId/cancel', (c) => handleCancelAutomationRun(c.req.param('id'), c.req.param('runId')));

  return router;
}
