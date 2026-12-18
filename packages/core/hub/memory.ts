/**
 * The owner's shared memory (docs/hub.md, "Memory"): short notes every agent
 * on every machine reads and writes, either general or about one project.
 * It lives in the hub's SQLite, so it outlives any host and one API
 * (api/routes/hub-memory.ts) serves the agents and an admin panel alike.
 *
 * A project is a repository, not a folder: hosts name it by its git remote
 * (projects/identity.ts), kept in `aliases`, so a clone anywhere finds the
 * same memories. Aliases also let the owner join two that were split.
 *
 * Deleting is soft and can be undone; only something already deleted can be
 * erased for good.
 */

import { randomBytes, randomUUID } from 'crypto';
import { eq } from 'drizzle-orm';
import { MemoryError } from '../agent/memory/errors';
import { cleanContent, normalizeTags } from '../agent/memory/memories';
import { dedupKey, foldText, searchTerms, wordTokens } from '../agent/memory/text';
import { database } from '../database';
import { hubMemory, hubMemoryProjects, type HubMemoryProjectRecord, type HubMemoryRecord } from '../database/schema';
import { publish } from './events';
import { audit } from './store';

export const MEMORY_KINDS = ['preference', 'fact', 'decision', 'howto', 'person', 'note'] as const;
export type MemoryKind = (typeof MEMORY_KINDS)[number];

/** Who wrote it, as the writer says: which machine, session and agent. */
export interface MemorySource { host?: string; session?: string; provider?: string }

export interface Memory {
  id: string;
  scope: 'general' | 'project';
  projectId: string | null;
  projectName: string | null;
  kind: MemoryKind;
  content: string;
  tags: string[];
  pinned: boolean;
  source: MemorySource;
  createdAt: number;
  updatedAt: number;
  deletedAt: number | null;
}

export interface MemoryProject {
  id: string;
  name: string;
  aliases: string[];
  /** Live memories. */
  memories: number;
  createdAt: number;
  updatedAt: number;
}

const MAX_NAME = 120;
const str = (v: unknown): string => (typeof v === 'string' ? v.trim() : '');
const invalid = (message: string) => new MemoryError('invalid', message);

function changed(actor: string, action: string, id: string): void {
  audit(actor, `memory.${action}`, null, { id });
  publish('memory', 'hub', { action, id });
}

// ---------------------------------------------------------------------------
// Projects
// ---------------------------------------------------------------------------

const aliasKey = (v: string) => v.trim().toLowerCase();
const allProjects = () => database.select().from(hubMemoryProjects).all();

function toProject(row: HubMemoryProjectRecord, memories: number): MemoryProject {
  return { id: row.id, name: row.name, aliases: JSON.parse(row.aliases), memories, createdAt: row.createdAt, updatedAt: row.updatedAt };
}

export function listProjects(): MemoryProject[] {
  const counts = new Map<string, number>();
  for (const m of database.select().from(hubMemory).all()) {
    if (m.projectId && !m.deletedAt) counts.set(m.projectId, (counts.get(m.projectId) ?? 0) + 1);
  }
  return allProjects().map(p => toProject(p, counts.get(p.id) ?? 0)).sort((a, b) => a.name.localeCompare(b.name));
}

/** A project by id, alias (git remote) or name; the last part of `owner/repo` works when only one has it. */
export function findProject(ref: string): HubMemoryProjectRecord | null {
  const all = allProjects();
  const key = aliasKey(ref);
  const exact = all.find(p => p.id === ref || (JSON.parse(p.aliases) as string[]).includes(key)) ?? all.find(p => foldText(p.name) === foldText(ref));
  if (exact) return exact;
  const short = all.filter(p => foldText(p.name.split('/').pop()!) === foldText(ref));
  return short.length === 1 ? short[0]! : null;
}

function requireProject(ref: string): HubMemoryProjectRecord {
  const found = findProject(ref);
  if (found) return found;
  const names = allProjects().map(p => p.name).sort();
  throw new MemoryError('not_found', `No project "${ref}". ${names.length ? `Known: ${names.join(', ')}.` : 'There are none yet.'}`);
}

function parseAliases(v: unknown): string[] {
  if (v === undefined) return [];
  if (!Array.isArray(v) || v.some(a => typeof a !== 'string')) throw invalid('aliases must be a list of strings');
  return [...new Set((v as string[]).map(aliasKey).filter(Boolean))];
}

function parseName(v: unknown): string {
  const name = str(v);
  if (!name || name.length > MAX_NAME) throw invalid(`name must have 1 to ${MAX_NAME} characters`);
  return name;
}

/** No two projects may answer to the same name or alias. */
function assertFree(name: string, aliases: string[], except?: string): void {
  for (const p of allProjects()) {
    if (p.id === except) continue;
    const taken = (JSON.parse(p.aliases) as string[]).find(a => aliases.includes(a));
    if (taken) throw new MemoryError('conflict', `"${taken}" already belongs to the project ${p.name}`);
    if (foldText(p.name) === foldText(name)) throw new MemoryError('conflict', `There is already a project named ${p.name}`);
  }
}

export function createProject(input: { name?: unknown; aliases?: unknown }, actor: string, now = Date.now()): MemoryProject {
  const name = parseName(input.name);
  const aliases = parseAliases(input.aliases);
  assertFree(name, aliases);
  const row = { id: randomUUID(), name, aliases: JSON.stringify(aliases), createdAt: now, updatedAt: now };
  database.insert(hubMemoryProjects).values(row).run();
  changed(actor, 'project.create', row.id);
  return toProject(row, 0);
}

export function updateProject(id: string, patch: { name?: unknown; aliases?: unknown }, actor: string, now = Date.now()): MemoryProject {
  const row = requireProject(id);
  const name = patch.name === undefined ? row.name : parseName(patch.name);
  const aliases = patch.aliases === undefined ? JSON.parse(row.aliases) as string[] : parseAliases(patch.aliases);
  assertFree(name, aliases, row.id);
  database.update(hubMemoryProjects).set({ name, aliases: JSON.stringify(aliases), updatedAt: now }).where(eq(hubMemoryProjects.id, row.id)).run();
  changed(actor, 'project.update', row.id);
  return listProjects().find(p => p.id === row.id)!;
}

/** Moves everything (deleted memories too) and the aliases of one project into another. */
export function mergeProject(id: string, into: unknown, actor: string, now = Date.now()): MemoryProject {
  const from = requireProject(id);
  if (!str(into)) throw invalid('into is required: the project that stays');
  const to = requireProject(str(into));
  if (from.id === to.id) throw invalid('A project cannot be merged into itself');
  const aliases = [...new Set([...JSON.parse(to.aliases) as string[], ...JSON.parse(from.aliases) as string[]])];
  database.transaction((tx) => {
    tx.update(hubMemory).set({ projectId: to.id, updatedAt: now }).where(eq(hubMemory.projectId, from.id)).run();
    tx.update(hubMemoryProjects).set({ aliases: JSON.stringify(aliases), updatedAt: now }).where(eq(hubMemoryProjects.id, to.id)).run();
    tx.delete(hubMemoryProjects).where(eq(hubMemoryProjects.id, from.id)).run();
  });
  changed(actor, 'project.merge', to.id);
  return listProjects().find(p => p.id === to.id)!;
}

export function deleteProject(id: string, actor: string): void {
  const row = requireProject(id);
  const held = database.select().from(hubMemory).where(eq(hubMemory.projectId, row.id)).all().length;
  if (held) throw new MemoryError('conflict', `${row.name} still holds ${held} memories (deleted ones count): merge it into another project or erase them first`);
  database.delete(hubMemoryProjects).where(eq(hubMemoryProjects.id, row.id)).run();
  changed(actor, 'project.delete', row.id);
}

// ---------------------------------------------------------------------------
// Memories
// ---------------------------------------------------------------------------

function toMemory(row: HubMemoryRecord, names: Map<string, string>): Memory {
  return {
    id: row.id,
    scope: row.projectId ? 'project' : 'general',
    projectId: row.projectId,
    projectName: row.projectId ? names.get(row.projectId) ?? null : null,
    kind: row.kind as MemoryKind,
    content: row.content,
    tags: row.tags ? row.tags.split(' ') : [],
    pinned: row.pinned,
    source: JSON.parse(row.source),
    createdAt: row.createdAt,
    updatedAt: row.updatedAt,
    deletedAt: row.deletedAt,
  };
}

const names = () => new Map(allProjects().map(p => [p.id, p.name]));

function row(id: string): HubMemoryRecord {
  const found = database.select().from(hubMemory).where(eq(hubMemory.id, id)).get();
  if (!found) throw new MemoryError('not_found', `No memory ${id}`);
  return found;
}

export const getMemory = (id: string): Memory => toMemory(row(id), names());

function parseKind(v: unknown): MemoryKind {
  if ((MEMORY_KINDS as readonly unknown[]).includes(v)) return v as MemoryKind;
  throw invalid(`kind must be one of: ${MEMORY_KINDS.join(', ')}`);
}

function parsePinned(v: unknown): boolean {
  if (typeof v !== 'boolean') throw invalid('pinned must be true or false');
  return v;
}

function parseSource(v: unknown): MemorySource {
  if (!v || typeof v !== 'object') return {};
  const s = v as Record<string, unknown>;
  const out: MemorySource = {};
  for (const key of ['host', 'session', 'provider'] as const) if (str(s[key])) out[key] = str(s[key]).slice(0, MAX_NAME);
  return out;
}

export interface MemoryInput {
  content?: unknown;
  kind?: unknown;
  tags?: unknown;
  pinned?: unknown;
  /** An existing project: id, name or alias. Without it (or `projectKey`) the memory is general. */
  project?: unknown;
  /** A host's own key for the project (its git remote): created on first use, named `projectName`. */
  projectKey?: unknown;
  projectName?: unknown;
  source?: unknown;
}

function projectFor(input: MemoryInput, actor: string, now: number): string | null {
  if (str(input.project)) return requireProject(str(input.project)).id;
  const key = str(input.projectKey);
  if (!key) return null;
  const known = findProject(key);
  if (known) return known.id;
  // A name somebody else has gets the whole key instead, which nobody has.
  const name = str(input.projectName) || key;
  const free = !allProjects().some(p => foldText(p.name) === foldText(name));
  return createProject({ name: free ? name : key, aliases: [key] }, actor, now).id;
}

/** Saves a memory; one that already says the same in the same place is refreshed instead. */
export function saveMemory(input: MemoryInput, actor: string, now = Date.now()): { memory: Memory; existed: boolean } {
  const content = cleanContent(input.content);
  const kind = input.kind === undefined ? 'note' : parseKind(input.kind);
  const tags = normalizeTags(input.tags);
  const pinned = input.pinned === undefined ? false : parsePinned(input.pinned);
  const projectId = projectFor(input, actor, now);
  const key = dedupKey(content);
  const twin = database.select().from(hubMemory).all()
    .find(m => !m.deletedAt && m.projectId === projectId && dedupKey(m.content) === key);
  if (twin) {
    const merged = [...new Set([...(twin.tags ? twin.tags.split(' ') : []), ...tags])].slice(0, 12);
    database.update(hubMemory).set({ tags: merged.join(' '), pinned: twin.pinned || pinned, updatedAt: now }).where(eq(hubMemory.id, twin.id)).run();
    changed(actor, 'update', twin.id);
    return { memory: getMemory(twin.id), existed: true };
  }
  // Short on purpose: agents read and type these back.
  const id = `m${randomBytes(5).toString('hex')}`;
  database.insert(hubMemory).values({
    id, projectId, kind, content, tags: tags.join(' '), pinned,
    source: JSON.stringify(parseSource(input.source)), createdBy: actor, createdAt: now, updatedAt: now, deletedAt: null,
  }).run();
  changed(actor, 'create', id);
  return { memory: getMemory(id), existed: false };
}

/** `project: null` makes it general; left out, it stays where it is. */
export function updateMemory(id: string, patch: MemoryInput, actor: string, now = Date.now()): Memory {
  const current = row(id);
  if (current.deletedAt) throw new MemoryError('conflict', `${id} is deleted: restore it first`);
  const projectId = patch.project === null ? null
    : str(patch.project) || str(patch.projectKey) ? projectFor(patch, actor, now) : current.projectId;
  database.update(hubMemory).set({
    content: patch.content === undefined ? current.content : cleanContent(patch.content),
    kind: patch.kind === undefined ? current.kind : parseKind(patch.kind),
    tags: patch.tags === undefined ? current.tags : normalizeTags(patch.tags).join(' '),
    pinned: patch.pinned === undefined ? current.pinned : parsePinned(patch.pinned),
    projectId, updatedAt: now,
  }).where(eq(hubMemory.id, id)).run();
  changed(actor, 'update', id);
  return getMemory(id);
}

export function deleteMemory(id: string, actor: string, now = Date.now()): Memory {
  if (!row(id).deletedAt) {
    database.update(hubMemory).set({ deletedAt: now, updatedAt: now }).where(eq(hubMemory.id, id)).run();
    changed(actor, 'delete', id);
  }
  return getMemory(id);
}

export function restoreMemory(id: string, actor: string, now = Date.now()): Memory {
  if (row(id).deletedAt) {
    database.update(hubMemory).set({ deletedAt: null, updatedAt: now }).where(eq(hubMemory.id, id)).run();
    changed(actor, 'restore', id);
  }
  return getMemory(id);
}

/** Erases a memory that is already deleted. Hosts dropped their copy when it was deleted. */
export function eraseMemory(id: string, actor: string): void {
  if (!row(id).deletedAt) throw new MemoryError('conflict', `${id} is not deleted: delete it first`);
  database.delete(hubMemory).where(eq(hubMemory.id, id)).run();
  changed(actor, 'erase', id);
}

// ---------------------------------------------------------------------------
// Listing and search
// ---------------------------------------------------------------------------

export interface MemoryQuery {
  q?: string;
  scope?: 'general' | 'project';
  /** Must exist. */
  project?: string;
  /** A host's project key; one the hub has not seen yet simply has no memories. */
  projectKey?: string;
  /** With a project: the general memories too. */
  includeGeneral?: boolean;
  kind?: string;
  tag?: string;
  pinned?: boolean;
  deleted?: 'no' | 'only' | 'any';
  updatedSince?: number;
  limit?: number;
  offset?: number;
}

/** How many of the query's words a memory has; a longer word may match by its beginning. */
function score(terms: string[], m: Memory): number {
  const words = new Set(wordTokens(`${m.content} ${m.tags.join(' ')} ${m.projectName ?? ''}`));
  let hits = 0;
  for (const t of terms) {
    if (words.has(t)) hits += 2;
    else if (t.length >= 3 && [...words].some(w => w.startsWith(t) || (w.length >= 4 && t.startsWith(w)))) hits += 1;
  }
  return hits;
}

export function listMemories(query: MemoryQuery = {}): { memories: Memory[]; total: number } {
  const wanted = query.project ? requireProject(query.project).id
    : query.projectKey ? findProject(query.projectKey)?.id ?? 'unknown' : undefined;
  const deleted = query.deleted ?? 'no';
  const tag = query.tag?.toLowerCase();
  const known = names();
  let found = database.select().from(hubMemory).all().filter(m =>
    (deleted === 'any' || (deleted === 'only') === !!m.deletedAt)
    && (wanted === undefined || m.projectId === wanted || (!!query.includeGeneral && !m.projectId))
    && (!query.scope || (query.scope === 'project') === !!m.projectId)
    && (!query.kind || m.kind === query.kind)
    && (query.pinned === undefined || m.pinned === query.pinned)
    && (query.updatedSince === undefined || m.updatedAt >= query.updatedSince)
    && (!tag || m.tags.split(' ').includes(tag)),
  ).map(m => toMemory(m, known));
  const newest = (a: Memory, b: Memory) => Number(b.pinned) - Number(a.pinned) || b.updatedAt - a.updatedAt || a.id.localeCompare(b.id);
  if (query.q?.trim()) {
    const terms = searchTerms(query.q);
    found = found.map(m => ({ m, s: score(terms, m) })).filter(x => x.s > 0)
      .sort((a, b) => b.s - a.s || newest(a.m, b.m)).map(x => x.m);
  } else {
    found.sort(newest);
  }
  const offset = query.offset ?? 0;
  return { memories: found.slice(offset, offset + (query.limit ?? 50)), total: found.length };
}
