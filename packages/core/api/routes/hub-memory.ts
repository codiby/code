/**
 * The shared memory's REST API on the hub (hub/memory.ts), behind
 * `deviceOnly`: the agents' memory tools use it, and so can an admin panel or
 * a script with an API key (`POST /devices/api-keys`).
 */

import { MemoryError } from '../../agent/memory/errors';
import { corsHeaders } from '../../config/config';
import {
  createProject, deleteMemory, deleteProject, eraseMemory, getMemory, listMemories, listProjects, mergeProject,
  restoreMemory, saveMemory, updateMemory, updateProject, type MemoryInput, type MemoryQuery,
} from '../../hub/memory';
import { createRouter, jsonObject, type Ctx, type Router } from '../router';

const json = (body: unknown, status = 200) => Response.json(body, { status, headers: corsHeaders });
const actorOf = (c: Ctx) => `device:${c.get('device')?.id ?? 'unknown'}`;

/** Runs a store call, its errors as the status and message they carry. */
async function answer(run: () => unknown | Promise<unknown>, status = 200): Promise<Response> {
  try {
    return json(await run(), status);
  } catch (err) {
    if (err instanceof MemoryError) return json({ error: err.message, code: err.code }, err.status);
    throw err;
  }
}

async function bodyOf<T extends object>(c: Ctx): Promise<T> {
  const body = await jsonObject<T>(c);
  if (!body) throw new MemoryError('invalid', 'Body must be an object');
  return body as T;
}

const int = (v: string | undefined, name: string, max = Number.MAX_SAFE_INTEGER): number | undefined => {
  if (v === undefined || v === '') return undefined;
  const n = Number(v);
  if (!Number.isInteger(n) || n < 0) throw new MemoryError('invalid', `${name} must be a whole number`);
  return Math.min(n, max);
};
const bool = (v: string | undefined): boolean | undefined => (v === undefined || v === '' ? undefined : v === 'true' || v === '1');
const oneOf = <T extends string>(v: string | undefined, name: string, options: readonly T[]): T | undefined => {
  if (!v) return undefined;
  if (!options.includes(v as T)) throw new MemoryError('invalid', `${name} must be one of: ${options.join(', ')}`);
  return v as T;
};

export function createHubMemoryRouter(): Router {
  const router = createRouter();

  router.get('/memories', (c) => answer(() => {
    const q = (name: string) => c.req.query(name);
    const query: MemoryQuery = {
      q: q('q'), project: q('project') || undefined, projectKey: q('projectKey') || undefined, kind: q('kind') || undefined, tag: q('tag') || undefined,
      scope: oneOf(q('scope'), 'scope', ['general', 'project']),
      deleted: oneOf(q('deleted'), 'deleted', ['no', 'only', 'any']),
      includeGeneral: bool(q('includeGeneral')), pinned: bool(q('pinned')),
      updatedSince: int(q('updatedSince'), 'updatedSince'), limit: int(q('limit'), 'limit', 1000), offset: int(q('offset'), 'offset'),
    };
    return listMemories(query);
  }));
  router.post('/memories', (c) => answer(async () => saveMemory(await bodyOf<MemoryInput>(c), actorOf(c)), 201));
  router.get('/memories/:id', (c) => answer(() => getMemory(c.req.param('id')!)));
  router.post('/memories/:id/update', (c) => answer(async () => updateMemory(c.req.param('id')!, await bodyOf<MemoryInput>(c), actorOf(c))));
  router.post('/memories/:id/delete', (c) => answer(() => deleteMemory(c.req.param('id')!, actorOf(c))));
  router.post('/memories/:id/restore', (c) => answer(() => restoreMemory(c.req.param('id')!, actorOf(c))));
  router.post('/memories/:id/erase', (c) => answer(() => { eraseMemory(c.req.param('id')!, actorOf(c)); return { ok: true }; }));

  router.get('/memory-projects', () => answer(() => ({ projects: listProjects() })));
  router.post('/memory-projects', (c) => answer(async () => createProject(await bodyOf(c), actorOf(c)), 201));
  router.post('/memory-projects/:id/update', (c) => answer(async () => updateProject(c.req.param('id')!, await bodyOf(c), actorOf(c))));
  router.post('/memory-projects/:id/merge', (c) => answer(async () => mergeProject(c.req.param('id')!, (await bodyOf<{ into?: unknown }>(c)).into, actorOf(c))));
  router.post('/memory-projects/:id/delete', (c) => answer(() => { deleteProject(c.req.param('id')!, actorOf(c)); return { ok: true }; }));

  return router;
}
