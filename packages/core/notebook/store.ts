/**
 * Where each session's notebook lives: one Y.Doc per session, loaded on first
 * use from ~/.codiby/notebooks/<sessionId>.ydoc and written back a moment after
 * every change. Every change is pushed to the session's viewers as a Yjs update
 * (`notebook_update`); the native app merges it into its own yrs copy.
 *
 * The agent's edits carry AGENT_ORIGIN, which is what the per-session undo
 * manager tracks: "undo the agent" reverts its last notebook_edit and leaves
 * the user's own edits alone. The user's edits are remembered (by block) until
 * the agent's next turn, when takeNotebookNotices tells it what changed.
 */

import { copyFileSync, existsSync, mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from 'fs';
import { join } from 'path';
import * as Y from 'yjs';
import { CODIBY_DIR } from '../config/config';
import { log } from '../lib/logger';
import { AGENT_ORIGIN, blocksOf, diffBlocks, migrateTickets, readBlocks, type BlockJSON } from './doc';

const DIR = join(CODIBY_DIR, 'notebooks');
const SAVE_DELAY_MS = 400;

type Broadcast = (sessionId: string, msg: object) => void;
let broadcast: Broadcast = () => {};

/** index.ts hands in its WebSocket broadcaster at startup. */
export function setNotebookBroadcaster(fn: Broadcast): void {
  broadcast = fn;
}

interface Entry {
  doc: Y.Doc;
  undo: Y.UndoManager;
  saveTimer: ReturnType<typeof setTimeout> | null;
  /** Block id -> what the user did to it since the agent last heard. */
  userChanges: Map<string, string>;
}

const entries = new Map<string, Entry>();
const fileOf = (sessionId: string) => join(DIR, `${sessionId}.ydoc`);
const SAFE_ID = /^[\w-]{1,128}$/;

function originLabel(origin: unknown, entry: Entry): string {
  if (origin === AGENT_ORIGIN) return 'agent';
  if (origin === entry.undo) return 'agent-undo';
  if (typeof origin === 'string' && origin.startsWith('client:')) return origin;
  return 'user';
}

function persist(sessionId: string, entry: Entry): void {
  entry.saveTimer = null;
  try {
    mkdirSync(DIR, { recursive: true });
    const tmp = `${fileOf(sessionId)}.tmp`;
    writeFileSync(tmp, Y.encodeStateAsUpdate(entry.doc));
    renameSync(tmp, fileOf(sessionId));
  } catch (e) {
    log(`[notebook] save ${sessionId.slice(0, 8)} failed: ${e instanceof Error ? e.message : String(e)}`);
  }
}

export function getNotebook(sessionId: string): Y.Doc {
  return entryFor(sessionId).doc;
}

function entryFor(sessionId: string): Entry {
  const existing = entries.get(sessionId);
  if (existing) return existing;
  if (!SAFE_ID.test(sessionId)) throw new Error(`Bad session id for a notebook: ${sessionId}`);
  const doc = new Y.Doc();
  try {
    if (existsSync(fileOf(sessionId))) Y.applyUpdate(doc, readFileSync(fileOf(sessionId)));
  } catch (e) {
    log(`[notebook] load ${sessionId.slice(0, 8)} failed: ${e instanceof Error ? e.message : String(e)}`);
  }
  if (migrateTickets(doc)) {
    // Keep the file as it was, once, and save the converted document.
    try {
      const backup = `${fileOf(sessionId)}.pre-tables`;
      if (!existsSync(backup)) copyFileSync(fileOf(sessionId), backup);
      writeFileSync(fileOf(sessionId), Y.encodeStateAsUpdate(doc));
    } catch (e) {
      log(`[notebook] convert ${sessionId.slice(0, 8)} failed: ${e instanceof Error ? e.message : String(e)}`);
    }
  }
  const entry: Entry = {
    doc,
    undo: new Y.UndoManager(blocksOf(doc), { trackedOrigins: new Set([AGENT_ORIGIN]), captureTimeout: 0 }),
    saveTimer: null,
    userChanges: new Map(),
  };
  doc.on('update', (update: Uint8Array, origin: unknown) => {
    broadcast(sessionId, {
      type: 'notebook_update',
      sessionId,
      update: Buffer.from(update).toString('base64'),
      origin: originLabel(origin, entry),
    });
    if (!entry.saveTimer) entry.saveTimer = setTimeout(() => persist(sessionId, entry), SAVE_DELAY_MS);
  });
  entries.set(sessionId, entry);
  return entry;
}

export function hasNotebook(sessionId: string): boolean {
  return entries.has(sessionId) ? blocksOf(entries.get(sessionId)!.doc).length > 0 : existsSync(fileOf(sessionId));
}

/** The whole document as one Yjs update, for a client that is opening the notebook. */
export function notebookState(sessionId: string): { update: string; blocks: BlockJSON[] } {
  const doc = getNotebook(sessionId);
  return { update: Buffer.from(Y.encodeStateAsUpdate(doc)).toString('base64'), blocks: readBlocks(doc) };
}

/** Merge an update sent by a client (the user typing), and note what changed for the agent. */
export function applyClientUpdate(sessionId: string, updateB64: string, client: string): void {
  const entry = entryFor(sessionId);
  const before = readBlocks(entry.doc);
  Y.applyUpdate(entry.doc, Buffer.from(updateB64, 'base64'), `client:${client}`);
  const { added, removed, changed } = diffBlocks(before, readBlocks(entry.doc));
  const label = (b: BlockJSON) => `${b.type}${b.label ? ` "${b.label}"` : ''}`;
  for (const b of added) entry.userChanges.set(b.id, `added ${label(b)}`);
  for (const b of removed) entry.userChanges.set(b.id, `deleted ${label(b)}`);
  for (const b of changed) if (!entry.userChanges.has(b.id)) entry.userChanges.set(b.id, `edited ${label(b)}`);
}

/**
 * Group the agent's next transactions into one undo step: a stepwise
 * notebook_edit applies its ops one by one, and the user still undoes it in
 * one click. sealAgentEdit closes the group.
 */
export function beginAgentEdit(sessionId: string): void {
  const undo = entryFor(sessionId).undo;
  undo.stopCapturing();
  undo.captureTimeout = 10 * 60_000;
}

/** Close the undo capture after an agent edit, so each notebook_edit undoes as one step. */
export function sealAgentEdit(sessionId: string): void {
  const undo = entryFor(sessionId).undo;
  undo.stopCapturing();
  undo.captureTimeout = 0;
}

export function undoAgent(sessionId: string): boolean {
  const entry = entryFor(sessionId);
  if (!entry.undo.canUndo()) return false;
  entry.undo.undo();
  return true;
}

export function canUndoAgent(sessionId: string): boolean {
  return entries.has(sessionId) && entries.get(sessionId)!.undo.canUndo();
}

/** The user's notebook edits since the agent last read them, as a reminder; consumed here. */
export function takeNotebookNotices(sessionId: string): string | null {
  const entry = entries.get(sessionId);
  if (!entry?.userChanges.size) return null;
  const lines = [...entry.userChanges].map(([id, what]) => `- ${id}: ${what}`);
  entry.userChanges.clear();
  return [
    '<system-reminder>',
    'The user edited the session notebook since your last turn:',
    ...lines,
    'Call notebook_read before you edit those blocks.',
    '</system-reminder>',
  ].join('\n');
}

/** Clear the agent's pending notices without wording them (notebook_read saw everything). */
export function markNotebookSeen(sessionId: string): void {
  entries.get(sessionId)?.userChanges.clear();
}

export function deleteNotebook(sessionId: string): void {
  const entry = entries.get(sessionId);
  if (entry?.saveTimer) clearTimeout(entry.saveTimer);
  entry?.undo.destroy();
  entry?.doc.destroy();
  entries.delete(sessionId);
  if (SAFE_ID.test(sessionId)) rmSync(fileOf(sessionId), { force: true });
}

/** Write every pending notebook now (shutdown). */
export function flushNotebooks(): void {
  for (const [sessionId, entry] of entries) {
    if (entry.saveTimer) { clearTimeout(entry.saveTimer); persist(sessionId, entry); }
  }
}
