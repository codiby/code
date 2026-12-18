/**
 * Agent memory: this host's memory files, each agent's global instructions
 * plus Claude's per-project auto-memory. The UI calls every host directly and
 * syncs between them itself, so there is no cross-host logic here.
 */

import { handleDeleteMemory, handleListMemory, handleMemorySettings, handleReadMemory, handleWriteMemory } from '../../handlers/memory';
import { alias, createRouter, type Ctx, type Router } from '../router';

export function createMemoryRouter(): Router {
  const router = createRouter();

  router.get('/memory', () => handleListMemory());
  router.get('/memory/file', (c) => handleReadMemory(new URL(c.req.url).searchParams));

  const write = async (c: Ctx) => {
    let body: any = {};
    try { body = await c.req.raw.json(); } catch {}
    return handleWriteMemory(new URL(c.req.url).searchParams, body);
  };
  const remove = (c: Ctx) => handleDeleteMemory(new URL(c.req.url).searchParams);
  const settings = async (c: Ctx) => {
    let body: any = {};
    try { body = await c.req.raw.json(); } catch {}
    return handleMemorySettings(body);
  };
  router.post('/memory/file/write', write);
  router.post('/memory/file/delete', remove);
  router.post('/memory/settings/update', settings);
  alias(router, 'PUT /memory/file', 'POST /memory/file/write', write);
  alias(router, 'DELETE /memory/file', 'POST /memory/file/delete', remove);
  alias(router, 'PUT /memory/settings', 'POST /memory/settings/update', settings);

  return router;
}
