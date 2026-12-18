/**
 * `/agent/memory/*` and `/agent/people/*` — the Agent view's Memory tab.
 * All authed (the bridge's bearer token); stores validate every field and
 * their MemoryErrors become 4xx responses here.
 */

import { z } from 'zod';
import { isAgentEnabled } from '../config';
import { HttpError, json, readBody } from '../http';
import { registerRoutes } from '../registry';
import type { AgentRouteHandler } from '../types';
import { MemoryError } from './errors';
import {
  MEMORY_KINDS,
  addMemory,
  clampInt,
  countMemoriesByKind,
  forgetMemory,
  listMemories,
  parseKind,
  searchMemories,
  updateMemory,
} from './memories';
import { createPerson, deletePerson, findPeople, listPeople, updatePerson } from './people';
import { dailyRotationStatus, isRotating, onRotationSettingsChanged, rotateNow } from './rotation';
import { loadMemorySettings, memoryStateStore, patchMemorySettings } from './settings';

const MAX_QUERY = 500;

/** Map store errors to HTTP errors; anything else is a 500 handled by agent/routes.ts. */
function guarded(handler: AgentRouteHandler): AgentRouteHandler {
  return async (req, params, url) => {
    try {
      return await handler(req, params, url);
    } catch (err) {
      if (err instanceof MemoryError) throw new HttpError(err.status, err.message);
      throw err;
    }
  };
}

async function objectBody(req: Request): Promise<Record<string, unknown>> {
  const body = await readBody<unknown>(req);
  if (!body || typeof body !== 'object' || Array.isArray(body)) throw new HttpError(400, 'Request body must be a JSON object');
  return body as Record<string, unknown>;
}

function queryParam(url: URL): string {
  const q = (url.searchParams.get('query') ?? url.searchParams.get('q') ?? '').trim();
  if (q.length > MAX_QUERY) throw new HttpError(400, `query is too long (max ${MAX_QUERY} characters)`);
  return q;
}

function memoryStatus() {
  const state = memoryStateStore.get();
  return {
    settings: loadMemorySettings(),
    state: {
      lastRotatedAt: state.lastRotatedAt,
      lastConsolidation: state.lastConsolidation,
      rotating: isRotating(),
      ...dailyRotationStatus(),
    },
  };
}

const memoryStatusSchema = z.object({
  settings: z.object({
    dailyRotation: z.object({ enabled: z.boolean(), time: z.string().describe('Local HH:MM.') }),
    consolidateOnRotate: z.boolean(),
  }),
  state: z.object({
    lastRotatedAt: z.number().nullable(),
    lastConsolidation: z.object({
      at: z.number(),
      reason: z.string(),
      outcome: z.enum(['done', 'timeout', 'failed', 'nothing_new', 'disabled', 'unavailable']),
      saved: z.number(),
    }).nullable(),
    rotating: z.boolean(),
    nextAt: z.number().nullable(),
    waitingForQuiet: z.boolean(),
    timezone: z.string(),
  }),
});

const memoryItemSchema = z.object({
  id: z.string(),
  kind: z.enum(MEMORY_KINDS),
  content: z.string(),
  tags: z.array(z.string()),
  source: z.string().nullable().describe("'agent' (a tool call) or 'owner' (the Agent view)."),
  pinned: z.boolean(),
  createdAt: z.number(),
  updatedAt: z.number(),
  lastUsedAt: z.number().nullable(),
});

const memoryInputSchema = z.object({
  content: z.string(),
  kind: z.enum(MEMORY_KINDS).or(z.literal('')).nullable().optional(),
  tags: z.union([z.array(z.string()), z.string()]).nullable().optional().describe('A list, or a comma/space separated string.'),
  pinned: z.boolean().nullable().optional(),
});

const personSchema = z.object({
  id: z.string(),
  name: z.string(),
  aliases: z.array(z.string()),
  relation: z.string().nullable(),
  handles: z.record(z.string(), z.array(z.string())).describe('Keyed by channel: whatsapp, telegram, email, phone.'),
  notes: z.string(),
  createdAt: z.number(),
  updatedAt: z.number(),
});

const personInputSchema = z.object({
  name: z.string(),
  aliases: z.union([z.array(z.string()), z.string()]).nullable().optional().describe('A list, or a comma separated string.'),
  relation: z.string().nullable().optional(),
  handles: z.record(z.string(), z.union([z.array(z.string()), z.string()]).nullable()).nullable().optional()
    .describe('Keyed by channel (whatsapp, telegram, email, phone); each a list or a comma/newline separated string.'),
  notes: z.string().nullable().optional(),
});

const okSchema = z.object({ ok: z.literal(true) });

registerRoutes([
  // Specific paths before `/agent/memory/:id`, so "settings" is never read as an id.
  {
    method: 'GET',
    path: '/agent/memory/settings',
    summary: 'Memory settings',
    response: memoryStatusSchema,
    handler: () => json(memoryStatus()),
  },
  {
    method: 'POST',
    path: '/agent/memory/settings/update',
    aliases: ['PUT /agent/memory/settings'],
    summary: 'Update memory settings',
    body: z.object({
      dailyRotation: z.object({
        enabled: z.boolean().optional(),
        time: z.string().regex(/^([01]\d|2[0-3]):[0-5]\d$/).optional().describe('Local HH:MM (24-hour).'),
      }).optional(),
      consolidateOnRotate: z.boolean().optional(),
    }),
    response: memoryStatusSchema,
    handler: guarded(async (req) => {
      const body = await objectBody(req);
      const daily = body.dailyRotation;
      if (daily !== undefined && (!daily || typeof daily !== 'object' || Array.isArray(daily))) {
        throw new HttpError(400, 'dailyRotation must be an object');
      }
      const d = (daily ?? {}) as Record<string, unknown>;
      if (d.enabled !== undefined && typeof d.enabled !== 'boolean') throw new HttpError(400, 'dailyRotation.enabled must be true or false');
      if (d.time !== undefined && (typeof d.time !== 'string' || !/^([01]\d|2[0-3]):[0-5]\d$/.test(d.time))) {
        throw new HttpError(400, 'dailyRotation.time must be HH:MM (24-hour)');
      }
      if (body.consolidateOnRotate !== undefined && typeof body.consolidateOnRotate !== 'boolean') {
        throw new HttpError(400, 'consolidateOnRotate must be true or false');
      }
      const before = loadMemorySettings();
      const after = patchMemorySettings({ dailyRotation: { enabled: d.enabled, time: d.time }, consolidateOnRotate: body.consolidateOnRotate });
      onRotationSettingsChanged(before, after);
      return json(memoryStatus());
    }),
  },
  {
    method: 'POST',
    path: '/agent/memory/rotate',
    status: 202,
    summary: 'Rotate the memory log',
    description: 'Starts a fresh agent thread; answers 202 with the memory status.',
    response: memoryStatusSchema.extend({ ok: z.literal(true) }),
    handler: () => {
      if (!isAgentEnabled()) throw new HttpError(409, 'The agent is off on this host');
      const { started } = rotateNow();
      if (!started) throw new HttpError(409, 'A fresh thread is already being started');
      return json({ ok: true, ...memoryStatus() }, 202);
    },
  },
  {
    method: 'GET',
    path: '/agent/memory',
    summary: 'What the agent remembers',
    query: z.object({
      query: z.string().max(500).optional().describe('Full-text search; without it the list is paginated.'),
      q: z.string().max(500).optional().describe('Alias of query.'),
      kind: z.enum(MEMORY_KINDS).or(z.literal('')).optional(),
      limit: z.coerce.number().int().optional().describe('1–200 (default 50).'),
      offset: z.coerce.number().int().optional().describe('Ignored when searching.'),
    }),
    response: z.object({
      items: z.array(memoryItemSchema),
      total: z.number(),
      counts: z.record(z.string(), z.number()).describe('Memories per kind.'),
      kinds: z.array(z.string()),
    }),
    handler: guarded((_req, _params, url) => {
      const query = queryParam(url);
      const kindParam = url.searchParams.get('kind');
      const kind = kindParam ? parseKind(kindParam) : undefined;
      const limit = clampInt(url.searchParams.get('limit'), 1, 200, 50);
      const offset = clampInt(url.searchParams.get('offset'), 0, 1_000_000, 0);
      const counts = countMemoriesByKind();
      if (query) {
        const items = searchMemories({ query, kind, limit });
        return json({ items, total: items.length, counts, kinds: MEMORY_KINDS });
      }
      const { items, total } = listMemories({ kind, limit, offset });
      return json({ items, total, counts, kinds: MEMORY_KINDS });
    }),
  },
  {
    method: 'POST',
    path: '/agent/memory',
    status: 201,
    summary: 'Add a memory',
    description: 'A duplicate merges into the existing memory and answers 200 with created: false.',
    body: memoryInputSchema,
    response: z.object({ item: memoryItemSchema, created: z.boolean() }),
    handler: guarded(async (req) => {
      const body = await objectBody(req);
      const { item, created } = addMemory({ content: body.content, kind: body.kind, tags: body.tags, pinned: body.pinned, source: 'owner' });
      return json({ item, created }, created ? 201 : 200);
    }),
  },
  {
    method: 'POST',
    path: '/agent/memory/:id/update',
    aliases: ['PATCH /agent/memory/:id'],
    summary: 'Edit a memory',
    body: memoryInputSchema.partial(),
    response: z.object({ item: memoryItemSchema }),
    handler: guarded(async (req, params) => {
      const body = await objectBody(req);
      const item = updateMemory(params.id, { content: body.content, kind: body.kind, tags: body.tags, pinned: body.pinned });
      return json({ item });
    }),
  },
  {
    method: 'POST',
    path: '/agent/memory/:id/delete',
    aliases: ['DELETE /agent/memory/:id'],
    summary: 'Forget a memory',
    response: okSchema,
    handler: guarded((_req, params) => {
      forgetMemory(params.id);
      return json({ ok: true });
    }),
  },
  {
    method: 'GET',
    path: '/agent/people',
    summary: 'People the agent knows',
    query: z.object({
      query: z.string().max(500).optional().describe('Search by name, alias, handle, relation or notes (top 50).'),
      q: z.string().max(500).optional().describe('Alias of query.'),
    }),
    response: z.object({ people: z.array(personSchema) }),
    handler: guarded((_req, _params, url) => {
      const query = queryParam(url);
      return json({ people: query ? findPeople(query, 50) : listPeople() });
    }),
  },
  {
    method: 'POST',
    path: '/agent/people',
    status: 201,
    summary: 'Add a person',
    body: personInputSchema,
    response: z.object({ person: personSchema }),
    handler: guarded(async (req) => {
      const body = await objectBody(req);
      const person = createPerson({ name: body.name, aliases: body.aliases, relation: body.relation, handles: body.handles, notes: body.notes });
      return json({ person }, 201);
    }),
  },
  {
    method: 'POST',
    path: '/agent/people/:id/update',
    aliases: ['PATCH /agent/people/:id'],
    summary: 'Edit a person',
    description: 'Fields sent replace the stored ones; fields left out stay.',
    body: personInputSchema.partial(),
    response: z.object({ person: personSchema }),
    handler: guarded(async (req, params) => {
      const body = await objectBody(req);
      const person = updatePerson(params.id, { name: body.name, aliases: body.aliases, relation: body.relation, handles: body.handles, notes: body.notes }, 'replace');
      return json({ person });
    }),
  },
  {
    method: 'POST',
    path: '/agent/people/:id/delete',
    aliases: ['DELETE /agent/people/:id'],
    summary: 'Remove a person',
    response: okSchema,
    handler: guarded((_req, params) => {
      deletePerson(params.id);
      return json({ ok: true });
    }),
  },
]);
