import { readFileSync, writeFileSync, mkdirSync } from 'fs';
import { log, logError } from '../lib/logger';
import { SESSIONS_FILE, CODIBY_DIR, MAIN_SESSION_ID } from '../config/config';
import { DEFAULT_PROVIDER } from '../provider/registry';
import { cachedClaudeSettingsModel } from '../provider/model-settings';
import {
  loadPreferences, savePreferences, hasStoredMessages, loadUIState, deleteSessionData,
  storedLastUserMessageAt,
} from './storage';
import type { Session, PersistedSession, SessionStatus } from '../types';
import { checklistToJSON, restoreChecklist } from './checklist';

export const sessions = new Map<string, Session>();

export function saveSessions() {
  const data: PersistedSession[] = [...sessions.values()].map(s => ({
    id: s.id, name: s.name, cwd: s.cwd, createdAt: s.createdAt,
    additionalDirectories: s.additionalDirectories?.length ? s.additionalDirectories : undefined,
    providerCwd: s.providerCwd ?? null,
    updatedAt: s.updatedAt,
    lastUserMessageAt: s.lastUserMessageAt,
    lastUserMessageText: s.lastUserMessageText,
    claudeSessionId: s.claudeSessionId, savedCommands: s.savedCommands,
    model: s.model, permissionMode: s.permissionMode, effort: s.effort, provider: s.provider,
    remoteId: s.remoteId,
    portForwards: s.portForwards,
    status: s.status,
    disposableTtlMs: s.disposableTtlMs ?? null,
    forkPending: s.forkPending || undefined,
    handoffFrom: s.handoffFrom || undefined,
    checklist: s.checklist ?? undefined,
  }));
  try {
    mkdirSync(CODIBY_DIR, { recursive: true });
    writeFileSync(SESSIONS_FILE, JSON.stringify(data, null, 2));
  } catch (e) {
    logError(`[persist] Failed to save: ${e}`);
  }
}

/** One-shot migration: older session files don't carry `status`. We derive it
 *  from the legacy `closedSessionIds` / `archivedSessionIds` arrays in
 *  preferences — both map to `archived` (closed tabs collapse into the
 *  archived state going forward) — and strip those arrays from prefs once
 *  every session has been stamped. */
function migrateLegacySessions(persisted: PersistedSession[]): {
  data: PersistedSession[];
  migrated: boolean;
} {
  const needsMigration = persisted.some(p => !p.status || p.provider === 'claudeAgent');
  if (!needsMigration) return { data: persisted, migrated: false };

  const prefs = loadPreferences();
  const closedRaw = prefs.closedSessionIds;
  const archivedRaw = prefs.archivedSessionIds;
  const closed = new Set(Array.isArray(closedRaw) ? (closedRaw as string[]) : []);
  const archived = new Set(Array.isArray(archivedRaw) ? (archivedRaw as string[]) : []);

  const data = persisted.map<PersistedSession>(p => {
    const provider = p.provider === 'claudeAgent' ? 'claude' : p.provider;
    if (p.status && provider === p.provider) return p;
    const isHidden = closed.has(p.id) || archived.has(p.id);
    return { ...p, provider, status: p.status ?? (isHidden ? 'archived' : 'open') };
  });

  if ('closedSessionIds' in prefs || 'archivedSessionIds' in prefs) {
    delete prefs.closedSessionIds;
    delete prefs.archivedSessionIds;
    savePreferences(prefs);
    log(`[persist] Migrated legacy closed/archived lists into per-session status`);
  }

  return { data, migrated: true };
}

export function loadSessions() {
  try {
    const raw: PersistedSession[] = JSON.parse(readFileSync(SESSIONS_FILE, 'utf-8'));
    const { data, migrated } = migrateLegacySessions(raw);
    for (const p of data) {
      const status: SessionStatus = p.status ?? 'open';
      sessions.set(p.id, {
        id: p.id,
        name: p.name,
        cwd: p.cwd,
        additionalDirectories: p.additionalDirectories ?? [],
        providerCwd: p.providerCwd ?? null,
        createdAt: p.createdAt,
        updatedAt: p.updatedAt ?? p.createdAt,
        lastUserMessageAt: p.lastUserMessageAt ?? storedLastUserMessageAt(p.id),
        lastUserMessageText: p.lastUserMessageText,
        claudeSessionId: p.claudeSessionId,
        savedCommands: p.savedCommands || [],
        model: p.model || null,
        // Loop mode is gone; it ran on bypass permissions, so keep those.
        permissionMode: p.permissionMode === 'loop' ? 'bypassPermissions' : p.permissionMode || 'default',
        effort: p.effort || null,
        provider: p.provider || DEFAULT_PROVIDER,
        browserWs: new Set(),
        providerSession: null,
        providerSessionGen: 0,
        ready: false,
        status,
        runtimeStatus: 'stopped',
        replayDone: false,
        remoteId: p.remoteId ?? null,
        portForwards: p.portForwards ?? [],
        disposableTtlMs: p.disposableTtlMs ?? null,
        forkPending: p.forkPending || undefined,
        handoffFrom: p.handoffFrom || undefined,
        checklist: restoreChecklist(p.checklist),
      });
    }
    log(`[persist] Loaded ${data.length} sessions`);
    // Persist the `lastUserMessageAt` backfill so the logs are scanned once.
    if (migrated || data.some(p => p.lastUserMessageAt === undefined)) saveSessions();
  } catch {
    // No file or invalid — start fresh
  }
  pruneEmptySessions();
}

/**
 * A session the user opened and never wrote to is pure tab clutter, so a stray
 * ⌘T doesn't survive a restart: no message ever reached its log and nothing is
 * sitting in its composer. Runs once at boot, right after the session file is
 * read, and drops both the record and its directory on disk.
 *
 * Deliberately left alone:
 *  - the main session, whose id the Telegram bridge references externally;
 *  - remote sessions, whose transcript lives on the other machine and would
 *    never show up in the local message log;
 *  - sessions touched in the last `PRUNE_GRACE_MS`. The first message is only
 *    logged once the provider has started and echoed it, so a bridge that
 *    restarts in that window (a crash, the app replacing a hung sidecar)
 *    would otherwise delete the session the user just wrote to.
 */
export const PRUNE_GRACE_MS = 60 * 60 * 1000;

export function pruneEmptySessions(now = Date.now()) {
  const pruned: string[] = [];
  for (const s of sessions.values()) {
    if (s.id === MAIN_SESSION_ID || s.remoteId) continue;
    if (now - Math.max(s.createdAt || 0, s.updatedAt || 0) < PRUNE_GRACE_MS) continue;
    if (hasStoredMessages(s.id)) continue;
    // An unsent draft still counts as work in progress.
    const ui = loadUIState(s.id);
    if (typeof ui.input === 'string' && ui.input.trim()) continue;
    if (Array.isArray(ui.inputHistory) && ui.inputHistory.length > 0) continue;
    pruned.push(s.id);
  }
  if (pruned.length === 0) return;

  for (const id of pruned) {
    sessions.delete(id);
    deleteSessionData(id);
  }
  // Group membership is keyed by session id; stale ids would keep inflating
  // the per-project session counts in the settings modal.
  const prefs = loadPreferences();
  const map = prefs.tabGroupMap as Record<string, string> | undefined;
  if (map && typeof map === 'object') {
    const before = Object.keys(map).length;
    for (const id of pruned) delete map[id];
    if (Object.keys(map).length !== before) savePreferences(prefs);
  }
  saveSessions();
  log(`[persist] Pruned ${pruned.length} empty session(s)`);
}

export function broadcast(session: Session, data: string) {
  for (const ws of session.browserWs) {
    try { ws.send(data); } catch {}
  }
}

/** Stamp a session as "just touched" so the archived-sessions dropdown
 *  bubbles it to the top. Persists the change. */
export function touchSession(sessionId: string) {
  const s = sessions.get(sessionId);
  if (!s) return;
  s.updatedAt = Date.now();
  saveSessions();
}

/** How much of the user's last message a session keeps for the lists. */
const LAST_TEXT_LENGTH = 900;

/** Record that the user sent `text` at `at`. Doesn't persist on its own:
 *  the caller touches/unarchives the session right after, which saves. */
export function markUserMessage(sessionId: string, at: number, text = '') {
  const s = sessions.get(sessionId);
  if (!s || at <= s.lastUserMessageAt) return;
  s.lastUserMessageAt = at;
  s.lastUserMessageText = text.trim().slice(0, LAST_TEXT_LENGTH);
}

// Local broadcaster injected by index.ts (avoids a circular import) so the
// sidebar repaints when a session's status flips out from under the user.
let broadcastSessionList: (() => void) | null = null;
export function setStatusBroadcaster(fn: () => void) {
  broadcastSessionList = fn;
}

/** Repaint every client's session list (no-op until index.ts wires it). */
export function notifySessionList() {
  broadcastSessionList?.();
}

/** If the session is archived, flip it back to `open` and repaint the
 *  sidebar. Called when an archived conversation receives a new incoming
 *  message so it resurfaces in the session list automatically. Returns true
 *  if it actually un-archived (and thus already bumped `updatedAt` + persisted). */
export function unarchiveSession(sessionId: string): boolean {
  const s = sessions.get(sessionId);
  if (!s || s.status !== 'archived') return false;
  s.status = 'open';
  s.updatedAt = Date.now();
  saveSessions();
  broadcastSessionList?.();
  return true;
}

export function sessionToJSON(s: Session, port: number) {
  return {
    id: s.id,
    name: s.name,
    cwd: s.cwd,
    additional_directories: s.additionalDirectories ?? [],
    created_at: s.createdAt,
    updated_at: s.updatedAt,
    // List order: the last message the user sent, or creation for a session
    // that hasn't had one yet (so a new session starts on top).
    last_sent_at: s.lastUserMessageAt || s.createdAt,
    last_sent_text: s.lastUserMessageText || null,
    status: s.status,
    runtime_status: s.runtimeStatus,
    ready: s.ready,
    claude_session_id: s.claudeSessionId,
    ws_url: `ws://localhost:${port}/browser/ws/${s.id}`,
    saved_commands: s.savedCommands || [],
    model: s.model || null,
    provider_default_model: (s.provider || 'claude') === 'claude' ? cachedClaudeSettingsModel(s.cwd, () => broadcastSessionList?.()) : null,
    permission_mode: s.permissionMode || 'default',
    effort: s.effort || null,
    provider: s.provider || 'claude',
    disposable_ttl_ms: s.disposableTtlMs ?? null,
    checklist: checklistToJSON(s.checklist),
  };
}
