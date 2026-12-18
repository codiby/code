import { randomUUID } from 'crypto';
import { execSync } from 'child_process';
import { existsSync, rmSync } from 'fs';
import { dirname, join } from 'path';
import { homedir } from 'os';
import { sessions, saveSessions, sessionToJSON } from '../session/sessions';
import { startProviderSession } from '../provider/lifecycle';
import { corsHeaders, CWD, PORT, MAIN_SESSION_ID } from '../config/config';
import { log, logError } from '../lib/logger';
import { trackedProcesses, killProcessTree, saveProcessRegistry } from './processes';
import { killSessionLsp } from './lsp';
import { DEFAULT_PROVIDER, listProviders } from '../provider/registry';
import { enabledProviders } from '../config/node';
import { clearPendingDecisionsForSession } from '../provider/bridge';
import { deleteSessionData, clearMessages, appendMessages, loadMessages } from '../session/storage';
import { getDefaultPermissionMode } from '../session/default-permission-mode';
import { stopSessionWatcher } from '../session/watcher';
import { closeSessionPortForwards } from '../network/port-forward';
import { forgetViewerBriefing } from '../network/remote-viewer';
import { forgetMessageOrigin } from '../network/message-origin';
import { rootRepoOf } from './worktree';
import { deleteSessionNotes } from './session-notes';
import { removeSessionFromBoards } from '../boards/repository';
import { parseDisposableTtl } from '../session/disposables';
import { updateSessionState } from '../session/state';
import type { Session } from '../types';

/** True when `cwd` matches the worktree convention `<repo>/.worktrees/<branch>`
 *  used by handleCreateWorktree, or the legacy `<repo-parent>/.wt/<branch>`.
 *  We only treat these as removable worktrees. Accepts both `/` and `\` so
 *  Windows paths match too. */
function looksLikeWorktree(cwd: string): boolean {
  if (!cwd) return false;
  return /[\\/]\.(?:worktrees|wt)[\\/]/.test(cwd);
}

/** Try to remove the git worktree at `cwd` from the repo that owns it. Asks git
 *  for the owning repo (`rootRepoOf`) instead of walking a fixed number of
 *  levels up: the current layout nests the worktree one level below the repo
 *  and the legacy one put it outside the repo entirely, so no single depth is
 *  right for both. Falls back to the old path-arithmetic candidates when git
 *  can't answer, then to a recursive directory delete if `git worktree remove`
 *  refuses (e.g. uncommitted changes). */
function purgeWorktree(cwd: string): { removed: boolean; method: 'git' | 'fs' | 'none' } {
  if (!existsSync(cwd)) return { removed: false, method: 'none' };
  const owner = rootRepoOf(cwd);
  const wtParent = dirname(cwd);                     // <repo>/.worktrees
  const candidateRepo = dirname(wtParent);           // <repo>
  const repoCandidates = [owner, candidateRepo, dirname(candidateRepo)].filter(
    (repo, i, all): repo is string => !!repo && all.indexOf(repo) === i,
  );
  for (const repo of repoCandidates) {
    if (!existsSync(join(repo, '.git'))) continue;
    try {
      execSync(`git worktree remove --force "${cwd}"`, { cwd: repo, stdio: 'pipe', timeout: 10_000 });
      log(`[purge] git worktree remove succeeded for ${cwd}`);
      return { removed: true, method: 'git' };
    } catch (err) {
      logError(`[purge] git worktree remove failed at ${repo}: ${err}`);
      // Try the next candidate repo
    }
  }
  // Fallback — just nuke the directory recursively
  try {
    rmSync(cwd, { recursive: true, force: true });
    log(`[purge] fs rm -rf succeeded for ${cwd}`);
    return { removed: true, method: 'fs' };
  } catch (err) {
    logError(`[purge] fs rm -rf failed for ${cwd}: ${err}`);
    return { removed: false, method: 'none' };
  }
}

export async function handleCreateSession(req: Request, port: number): Promise<Response> {
  let cwd = CWD;
  let name = '';
  let model: string | null = null;
  let permissionMode = getDefaultPermissionMode();
  let effort: string | null = null;
  let provider = DEFAULT_PROVIDER;
  // Hint forwarded by the client when a session is being spawned in a
  // worktree — used by the autogroup step in the outer route handler to
  // pick the parent repo's folder name instead of the worktree's branch.
  let groupCwd: string | null = null;
  // Explicit destination, set when the client is spawning *into* a group it
  // already picked. It settles the placement outright so the route handler's
  // automatic rules stay out of the way and the two can't disagree.
  let groupId: string | null = null;
  // The client asked for a loose session: skip the automatic grouping rules.
  let ungrouped = false;
  // Throwaway session from the launcher: runs in $HOME, lands in the
  // Disposables folder, and archives itself after this long idle.
  let disposableTtlMs: number | null = null;
  // Record the session only; its provider spawns with the first message
  // (`send_message` auto-starts it). The UI asks for this so a new session is
  // there at once, without a Claude process nobody has talked to yet.
  let deferStart = false;
  try {
    const body = await req.json() as Record<string, unknown>;
    if (body.cwd && typeof body.cwd === 'string') cwd = body.cwd;
    if (body.name && typeof body.name === 'string') name = body.name;
    if (body.model && typeof body.model === 'string') model = body.model;
    if (body.permissionMode && typeof body.permissionMode === 'string') permissionMode = body.permissionMode;
    if (body.effort && typeof body.effort === 'string') effort = body.effort;
    if (body.provider && typeof body.provider === 'string') provider = body.provider;
    if (body.group_cwd && typeof body.group_cwd === 'string') groupCwd = body.group_cwd;
    if (body.group_id && typeof body.group_id === 'string') groupId = body.group_id;
    if (body.ungrouped === true) ungrouped = true;
    if (body.defer_start === true) deferStart = true;
    disposableTtlMs = parseDisposableTtl(body.disposable_ttl_ms);
  } catch {}
  if (disposableTtlMs) cwd = homedir();
  const enabled = enabledProviders(listProviders());
  // No provider asked for and the default is off here: the first enabled one.
  if (!enabled.includes(provider) && provider === DEFAULT_PROVIDER && enabled[0]) provider = enabled[0];
  if (!enabled.includes(provider)) {
    return Response.json({ error: `Provider ${provider} is not enabled on this host (codiby --setup)` }, { status: 400, headers: corsHeaders });
  }

  const now = Date.now();
  const session: Session = {
    id: randomUUID(),
    name: name || `Session ${sessions.size + 1}`,
    cwd,
    createdAt: now,
    updatedAt: now,
    lastUserMessageAt: 0,
    claudeSessionId: null,
    browserWs: new Set(),
    providerSession: null,
    providerSessionGen: 0,
    ready: false,
    status: 'open',
    runtimeStatus: deferStart ? 'stopped' : 'starting',
    replayDone: true,
    savedCommands: [],
    model,
    permissionMode,
    effort,
    provider,
    remoteId: null,
    portForwards: [],
    disposableTtlMs,
  };
  sessions.set(session.id, session);

  log(`[${session.id.slice(0,8)}] Creating new session, cwd=${cwd}, provider=${provider}${deferStart ? ' (provider deferred to first message)' : ''}`);
  try {
    if (!deferStart) startProviderSession(session, port);
  } catch (err) {
    // Failed creation must not leave an orphan visible on the next broadcast.
    try { await session.providerSession?.close(); } catch {}
    stopSessionWatcher(session.id);
    sessions.delete(session.id);
    const error = err instanceof Error ? err.message : String(err);
    logError(`[${session.id.slice(0, 8)}] Failed to create ${provider} session: ${error}`);
    return Response.json({ error: `Could not start ${provider}: ${error}` }, { status: 503, headers: corsHeaders });
  }
  saveSessions();

  const payload = sessionToJSON(session, port);
  // Echo back so the route handler can prefer this over `cwd` when
  // autogrouping; only meaningful for worktree spawns.
  if (groupCwd) (payload as Record<string, unknown>).group_cwd = groupCwd;
  if (groupId) (payload as Record<string, unknown>).group_id = groupId;
  else if (ungrouped) (payload as Record<string, unknown>).ungrouped = true;
  return Response.json(payload, { headers: corsHeaders });
}

/** Branch a session: a new session with the same folder, provider and settings
 *  and a copy of the transcript. Its provider stays stopped until the first
 *  message, then forks the source's conversation (`forkPending`), so the two
 *  continue independently from here. */
export function handleBranchSession(sessionId: string, port: number): Response {
  const source = sessions.get(sessionId);
  if (!source) {
    return Response.json({ error: 'Session not found' }, { status: 404, headers: corsHeaders });
  }
  const now = Date.now();
  const session: Session = {
    id: randomUUID(),
    name: `${source.name} (branch)`,
    cwd: source.cwd,
    additionalDirectories: source.additionalDirectories?.length ? [...source.additionalDirectories] : undefined,
    // The forked conversation lives where the source's started.
    providerCwd: source.providerCwd ?? null,
    createdAt: now,
    updatedAt: now,
    lastUserMessageAt: now,
    claudeSessionId: source.claudeSessionId,
    forkPending: !!source.claudeSessionId,
    browserWs: new Set(),
    providerSession: null,
    providerSessionGen: 0,
    ready: false,
    status: 'open',
    runtimeStatus: 'stopped',
    replayDone: true,
    savedCommands: [...source.savedCommands],
    model: source.model,
    permissionMode: source.permissionMode,
    effort: source.effort,
    provider: source.provider,
    remoteId: null,
    portForwards: [],
    disposableTtlMs: null,
  };
  appendMessages(session.id, loadMessages(source.id));
  sessions.set(session.id, session);
  saveSessions();
  log(`[${session.id.slice(0, 8)}] Branched from ${source.id.slice(0, 8)} (provider_session_id=${source.claudeSessionId ?? 'none'})`);
  return Response.json(sessionToJSON(session, port), { headers: corsHeaders });
}

export function handleResumeSession(sessionId: string, port: number): Response {
  const session = sessions.get(sessionId);
  if (!session) {
    return Response.json({ error: 'Session not found' }, { status: 404, headers: corsHeaders });
  }
  if (session.providerSession) {
    return Response.json({ error: 'Session already running' }, { status: 409, headers: corsHeaders });
  }
  if (!session.claudeSessionId) {
    log(`[${sessionId.slice(0,8)}] Resuming session (no provider session id, starting fresh)`);
    session.replayDone = true;
    startProviderSession(session, port);
  } else {
    log(`[${sessionId.slice(0,8)}] Resuming session with provider_session_id=${session.claudeSessionId}`);
    session.replayDone = false;
    startProviderSession(session, port, session.claudeSessionId);
  }
  saveSessions();
  return Response.json(sessionToJSON(session, port), { headers: corsHeaders });
}

/** `port` is the live bridge port, which `ws_url` points at (it can differ from the configured PORT). */
export async function handleRenameSession(sessionId: string, req: Request, port: number = PORT): Promise<Response> {
  const session = sessions.get(sessionId);
  if (!session) {
    return Response.json({ error: 'Session not found' }, { status: 404, headers: corsHeaders });
  }
  try {
    const body = await req.json() as Record<string, unknown>;
    let touched = false;
    if (body.name && typeof body.name === 'string') {
      session.name = body.name;
      touched = true;
    }
    if (typeof body.permissionMode === 'string') {
      session.permissionMode = body.permissionMode;
      touched = true;
    }
    if (body.status === 'open' || body.status === 'archived') {
      session.status = body.status;
      touched = true;
    }
    // "Keep": a disposable becomes a regular session. Only ever cleared —
    // turning a session disposable after the fact isn't offered.
    if (body.disposable === false && session.disposableTtlMs) {
      session.disposableTtlMs = null;
      touched = true;
    }
    if (touched) session.updatedAt = Date.now();
    saveSessions();
  } catch {}
  return Response.json(sessionToJSON(session, port), { headers: corsHeaders });
}

export async function handleRestartSession(sessionId: string, port: number): Promise<Response> {
  const session = sessions.get(sessionId);
  if (!session) {
    return Response.json({ error: 'Session not found' }, { status: 404, headers: corsHeaders });
  }

  // Tear down the current provider (if any). The bridge onExit for the
  // old provider will fire asynchronously — it's now safe to clobber
  // the new session state because `providerSessionGen` has been bumped
  // (see lifecycle.ts + bridge.ts onExit), so the late exit will no-op.
  // Messages the user queued behind the old turn would die with it: keep
  // them and hand them to the new runtime once it is up.
  const queued = session.providerSession?.getQueuedMessages?.() ?? [];
  if (session.providerSession) {
    try { await session.providerSession.close(); } catch {}
    session.providerSession = null;
  }
  // Resolve any pending permission prompts so nothing hangs while the
  // new provider is starting.
  clearPendingDecisionsForSession(sessionId, 'Session restarting');

  // Kill LSP servers for this session — they're tied to the workspace
  // contents and will be re-spawned lazily by getOrCreateLsp on next use.
  killSessionLsp(sessionId);

  // Intentionally NOT killing tracked terminal processes — those are the
  // user's work (e.g. `> npm run dev`), not Claude's. The Claude process
  // exiting doesn't affect them, and killing them on a restart would
  // discard state the user cares about. Same for browser WebSocket
  // previews: they're session-scoped and independent of the provider.

  // Re-spawn the provider, passing the persisted `claudeSessionId` so
  // the conversation history is preserved (the SDK uses it as the
  // resume token). If the previous provider never finished initializing
  // — i.e. we don't have a `claudeSessionId` yet — we start a fresh
  // conversation.
  if (session.claudeSessionId) {
    log(`[${sessionId.slice(0,8)}] Restarting session with provider_session_id=${session.claudeSessionId}`);
    session.replayDone = false;
    startProviderSession(session, port, session.claudeSessionId);
  } else {
    log(`[${sessionId.slice(0,8)}] Restarting session (no provider_session_id, starting fresh)`);
    session.replayDone = true;
    startProviderSession(session, port);
  }
  // startProviderSession set it; re-read so TypeScript sees the new runtime.
  const next = sessions.get(sessionId)?.providerSession;
  if (queued.length > 0 && next) {
    log(`[${sessionId.slice(0,8)}] Carrying ${queued.length} queued message(s) over the restart`);
    for (const q of queued) {
      void next.sendUserMessage({ id: q.id, text: q.content, images: q.images, meta: { source: q.source, origin: q.origin } as any }).catch(() => {});
    }
  }
  saveSessions();
  return Response.json(sessionToJSON(session, port), { headers: corsHeaders });
}

/**
 * `POST /sessions/:id/provider` — moves a session to another provider in
 * place. A provider can't resume another one's conversation, so the new
 * runtime starts fresh (model, effort and resume token reset to its defaults)
 * and gets the transcript in its system prompt (provider/handoff.ts). Returns
 * the updated session.
 */
export async function handleSwitchProvider(sessionId: string, provider: string, port: number): Promise<Response> {
  const session = sessions.get(sessionId);
  if (!session) {
    return Response.json({ error: 'Session not found' }, { status: 404, headers: corsHeaders });
  }
  if (!listProviders().includes(provider)) {
    return Response.json({ error: `Unknown provider: ${provider}` }, { status: 400, headers: corsHeaders });
  }
  if (!enabledProviders(listProviders()).includes(provider)) {
    return Response.json({ error: `Provider ${provider} is not enabled on this host (codiby --setup)` }, { status: 400, headers: corsHeaders });
  }
  if ((session.provider || DEFAULT_PROVIDER) === provider) {
    return Response.json(sessionToJSON(session, port), { headers: corsHeaders });
  }
  const from = session.provider || DEFAULT_PROVIDER;
  if (session.providerSession) {
    try { await session.providerSession.close(); } catch {}
    session.providerSession = null;
  }
  clearPendingDecisionsForSession(sessionId, 'Switching provider');
  session.provider = provider;
  session.model = null;
  session.effort = null;
  session.claudeSessionId = null;
  session.forkPending = false;
  session.handoffFrom = from;
  session.providerCwd = session.cwd;
  session.replayDone = true;
  log(`[${sessionId.slice(0, 8)}] Switching provider ${from} → ${provider}`);
  startProviderSession(session, port);
  saveSessions();
  return Response.json(sessionToJSON(session, port), { headers: corsHeaders });
}

export async function handleStopSession(sessionId: string): Promise<Response> {
  const session = sessions.get(sessionId);
  if (!session) {
    return Response.json({ error: 'Session not found' }, { status: 404, headers: corsHeaders });
  }

  // Close provider session
  if (session.providerSession) {
    try { await session.providerSession.close(); } catch {}
    session.providerSession = null;
  }
  // Resolve any pending permission prompts so nothing hangs
  clearPendingDecisionsForSession(sessionId, 'Session stopped');

  // Close browser WebSockets
  for (const ws of session.browserWs) {
    try { ws.close(); } catch {}
  }
  session.browserWs.clear();
  // Kill tracked terminal processes for this session
  for (const [id, tp] of trackedProcesses) {
    if (tp.sessionId !== sessionId) continue;
    killProcessTree(tp.pid);
    try { tp.proc?.kill('SIGKILL'); } catch {}
    trackedProcesses.delete(id);
  }
  saveProcessRegistry();

  // Kill LSP servers for this session
  killSessionLsp(sessionId);

  // Tear down the workspace file watcher.
  stopSessionWatcher(sessionId);

  session.ready = false;
  session.runtimeStatus = 'stopped';
  saveSessions();
  log(`[${sessionId.slice(0, 8)}] Session stopped (tab closed)`);

  return Response.json({ ok: true }, { headers: corsHeaders });
}

/** In-place clear: keep the session id and name, drop the chat history, and
 *  reset the provider session id so the next user message starts a fresh
 *  Claude conversation. Used by `/clear` on tabs that can't be archived
 *  (notably the Telegram bot's main-session, whose id is referenced
 *  externally by the bridge). */
export async function handleClearSession(sessionId: string): Promise<Response> {
  const session = sessions.get(sessionId);
  if (!session) {
    return Response.json({ error: 'Session not found' }, { status: 404, headers: corsHeaders });
  }

  // Stop the running provider (if any) so the next message creates a fresh one.
  if (session.providerSession) {
    try { await session.providerSession.close(); } catch {}
    session.providerSession = null;
  }
  clearPendingDecisionsForSession(sessionId, 'Session cleared');

  // Wipe the on-disk message log and reset the provider session id. The
  // session record itself, its id, name, cwd, model, etc. stay put.
  clearMessages(sessionId);
  // Its sub-agent tasks belonged to the dropped history; a new map also rewrites tasks.json.
  updateSessionState(sessionId, s => ({ ...s, tasks: {} }));
  session.claudeSessionId = null;
  session.ready = false;
  session.replayDone = true;
  session.runtimeStatus = 'stopped';
  session.updatedAt = Date.now();
  saveSessions();
  log(`[${sessionId.slice(0, 8)}] Session cleared (history dropped, provider id reset)`);

  return Response.json({ ok: true, id: sessionId }, { headers: corsHeaders });
}

export async function handleDeleteSession(
  sessionId: string,
  purge = false,
  removeWorktree = false,
): Promise<Response> {
  if (sessionId === MAIN_SESSION_ID) {
    return Response.json({ error: 'Cannot delete main session' }, { status: 403, headers: corsHeaders });
  }
  const session = sessions.get(sessionId);
  if (!session) {
    return Response.json({ error: 'Session not found' }, { status: 404, headers: corsHeaders });
  }

  if (session.providerSession) {
    try { await session.providerSession.close(); } catch {}
  }
  clearPendingDecisionsForSession(sessionId, 'Session deleted');
  for (const ws of session.browserWs) {
    try { ws.close(); } catch {}
  }
  killSessionLsp(sessionId);
  stopSessionWatcher(sessionId);
  // The services behind this session's forwards are going away with it, so
  // leaving the listeners bound would just squat on the ports.
  closeSessionPortForwards(sessionId);
  forgetViewerBriefing(sessionId);
  forgetMessageOrigin(sessionId);
  sessions.delete(sessionId);
  saveSessions();

  let purgeResult: { worktree?: { removed: boolean; method: string }; history?: boolean } | undefined;
  if (purge || removeWorktree) {
    purgeResult = {};
    // 1. Worktree (only when explicitly requested and the cwd matches the
    //    `.wt/<branch>` convention).
    if (removeWorktree && session.cwd && looksLikeWorktree(session.cwd)) {
      purgeResult.worktree = purgeWorktree(session.cwd);
    }
    // 2. Chat history + UI state on disk
    if (purge) {
      try {
        deleteSessionData(sessionId);
        deleteSessionNotes(sessionId);
        removeSessionFromBoards(sessionId);
        purgeResult.history = true;
        log(`[${sessionId.slice(0, 8)}] Purged session data on disk`);
      } catch (err) {
        logError(`[${sessionId.slice(0, 8)}] Failed to purge session data: ${err}`);
        purgeResult.history = false;
      }
    }
  }
  log(`[${sessionId.slice(0, 8)}] Session ${purge ? 'purged' : 'deleted'}${removeWorktree ? ' (worktree removed)' : ''}`);

  return Response.json({ ok: true, purged: purge, ...purgeResult }, { headers: corsHeaders });
}
