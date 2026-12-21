/**
 * Sessions: list, create, search and auto-group them, and everything done to
 * one session (update, delete, resume, stop, restart, clear, branch, switch
 * provider), plus its notes, saved commands, reply suggestions, messages,
 * sub-agent tasks, checklist, pasted snippets and debug snapshot. Also the
 * turns a restart cut off (`/interrupted-sessions`) and Codex threads that can
 * be imported as sessions (`/codex/threads`).
 */

import { mkdirSync, writeFileSync } from 'fs';
import { join } from 'path';
import { randomUUID } from 'crypto';
import { corsHeaders, CODIBY_DIR } from '../../config/config';
import { RESUME_PROMPT } from '../../agent/dispatch';
import type { AutoGroup } from '../../config/auto-group';
import { handleBranchSession, handleClearSession, handleCreateSession, handleDeleteSession, handleRenameSession, handleRestartSession, handleResumeSession, handleStopSession, handleSwitchProvider } from '../../handlers/sessions';
import { handleSessionNotes } from '../../handlers/session-notes';
import { handleSessionSearch } from '../../handlers/session-search';
import { forgetCodexInfo } from '../../handlers/codex-info';
import { forgetOpencodeInfo } from '../../handlers/opencode-info';
import { purgeSessionResources } from '../../handlers/resources';
import { deleteNotebook } from '../../notebook/store';
import { messageOriginFromRequest, type MessageOrigin } from '../../network/message-origin';
import { sessions, saveSessions, sessionToJSON } from '../../session/sessions';
import { getInterruptedTurns, clearInterruptedTurns } from '../../session/interrupted';
import { listCodexThreads, importCodexThread } from '../../session/codex-import';
import { getDefaultPermissionMode } from '../../session/default-permission-mode';
import { DISPOSABLES_GROUP_ID, placeInDisposables } from '../../session/disposables';
import { addMessage, getNewerMessages, getOlderMessages, getSessionState, getTaskMessages, isSubagentChatter, type ChatMessage } from '../../session/state';
import { getChecklist, commitChecklist } from '../../session/checklist-store';
import { applyUserOp, checklistToJSON, type UserOp } from '../../session/checklist';
import { loadPreferences } from '../../session/storage';
import { sessionListStatus, type Session, type SessionListStatus } from '../../types';
import { peerAddress } from '../http';
import { alias, badBody, createRouter, jsonObject, type Ctx, type Router } from '../router';

/** What this router needs from index.ts (state and functions defined there). */
export interface SessionsDeps {
  /** The live bridge port (was `server.port`). */
  port(): number;
  broadcastSessionList(): void;
  broadcastToSession(sessionId: string, msg: object): void;
  broadcastFocusSession(sessionId: string): void;
  buildFullSessionList(status?: SessionListStatus): unknown[];
  autoGroupLooseSessions(apply: boolean, remote?: { id: string; cwd: string }[]): unknown;
  maybeAutoGroupSession(sessionId: string, cwd: string, sessionCwd?: string): void;
  updatePreferences(partial: Record<string, unknown>): Record<string, unknown>;
  primeSlashCommands(session: Session): void;
  sendMessageToSession(
    sessionId: string,
    text: string,
    images?: { media_type: string; data: string }[],
    opts?: { id?: string; bargeIn?: boolean; source?: ChatMessage['source']; origin?: MessageOrigin },
  ): Promise<{ ok: boolean; error?: string }>;
  /** The connected UI sockets. */
  frontendClients: Set<{ send(data: string): unknown }>;
  /** UI socket → the session ids it is subscribed to. */
  subscriptions: Map<unknown, Set<string>>;
}

export function createSessionsRouter(deps: SessionsDeps): Router {
  const router = createRouter();

  // ── Collection (static paths, ahead of `/sessions/:id/…`) ────────────────

  router.get('/sessions', (c) => {
    return Response.json(deps.buildFullSessionList(sessionListStatus(c.req.query('status'))), { headers: corsHeaders });
  });

  router.get('/sessions/auto-group', () => Response.json(deps.autoGroupLooseSessions(false), { headers: corsHeaders }));
  // Body (optional): `{ dryRun?: boolean, remote?: { id, cwd }[] }`. No body = apply, local sessions only.
  router.post('/sessions/auto-group', async (c) => {
    const body = await c.req.json().catch(() => ({})) as { dryRun?: boolean; remote?: unknown };
    const remote = Array.isArray(body.remote)
      ? body.remote.filter((r): r is { id: string; cwd: string } =>
        !!r && typeof (r as { id?: unknown }).id === 'string' && typeof (r as { cwd?: unknown }).cwd === 'string')
      : [];
    return Response.json(deps.autoGroupLooseSessions(body.dryRun !== true, remote), { headers: corsHeaders });
  });

  // Transcript search — `?q=…&status=archived|open` (default: every session),
  // most recently updated first. See handlers/session-search.ts.
  router.get('/sessions/search', (c) => {
    const url = new URL(c.req.url);
    const status = url.searchParams.get('status');
    const ids = [...sessions.values()]
      .filter((s) => !status || (s.status ?? 'open') === status)
      .sort((a, b) => (b.updatedAt ?? 0) - (a.updatedAt ?? 0))
      .map((s) => s.id);
    return handleSessionSearch(url.searchParams.get('q') ?? '', ids);
  });

  router.post('/sessions', async (c) => {
    const req = c.req.raw;
    const url = new URL(req.url);
    // Remote sessions are created by the renderer DIRECTLY on the remote bridge
    // (through its tunnel), so this endpoint is local-only now.
    const resp = await handleCreateSession(req, deps.port());
    // Apply the `autoGroupSessions` preference server-side so every entry
    // point (frontend, mobile, CLI) honors it without each client needing
    // its own copy of the logic.
    let createdId: string | null = null;
    if (resp.ok) {
      try {
        const created = await resp.clone().json() as { id?: string; cwd?: string; group_cwd?: string; group_id?: string; ungrouped?: boolean; disposable_ttl_ms?: number | null };
        if (created?.id) {
          createdId = created.id;
          if (created.disposable_ttl_ms) {
            const prefs = loadPreferences();
            deps.updatePreferences(placeInDisposables(
              created.id,
              (prefs.tabGroups as Record<string, AutoGroup>) || {},
              (prefs.tabGroupMap as Record<string, string>) || {},
            ));
          } else if (created.group_id) {
            // The client already chose. Record it here rather than letting the
            // client write the map itself, so this stays the only writer and an
            // automatic rule can never race with an explicit choice.
            const prefs = loadPreferences();
            const map = { ...((prefs.tabGroupMap as Record<string, string>) || {}) };
            if ((prefs.tabGroups as Record<string, unknown>)?.[created.group_id]) {
              map[created.id] = created.group_id;
              deps.updatePreferences({ tabGroupMap: map });
            }
          } else if (!created.ungrouped) {
            const groupingCwd = created.group_cwd || created.cwd;
            if (groupingCwd) deps.maybeAutoGroupSession(created.id, groupingCwd, created.cwd || groupingCwd);
          }
        }
      } catch {}
    }
    deps.broadcastSessionList();
    const createdSession = createdId ? sessions.get(createdId) : undefined;
    if (createdSession && !createdSession.providerSession) deps.primeSlashCommands(createdSession);
    if (url.searchParams.get('focus') === '1' && createdId) {
      deps.broadcastFocusSession(createdId);
    }
    return resp;
  });

  // ── One session: lifecycle ───────────────────────────────────────────────

  const updateSession = async (c: Ctx) => {
    const req = c.req.raw;
    const sid = c.req.param('id')!;
    const wasDisposable = !!sessions.get(sid)?.disposableTtlMs;
    const resp = await handleRenameSession(sid, req, deps.port());
    // A kept disposable leaves the Disposables folder and sits loose, like any
    // session started outside a project.
    if (wasDisposable && !sessions.get(sid)?.disposableTtlMs) {
      const prefs = loadPreferences();
      const map = { ...((prefs.tabGroupMap as Record<string, string>) || {}) };
      if (map[sid] === DISPOSABLES_GROUP_ID) {
        delete map[sid];
        deps.updatePreferences({ tabGroupMap: map });
      }
    }
    deps.broadcastSessionList();
    return resp;
  };
  router.post('/sessions/:id/update', updateSession);
  alias(router, 'PATCH /sessions/:id', 'POST /sessions/:id/update', updateSession);

  const deleteSession = async (c: Ctx) => {
    const req = c.req.raw;
    const url = new URL(req.url);
    const sid = c.req.param('id')!;
    // ?purge=1 → also delete the on-disk chat history + UI state.
    // ?worktree=1 → also remove the git worktree (when cwd looks like one).
    const purge = url.searchParams.get('purge') === '1';
    const removeWorktree = url.searchParams.get('worktree') === '1';
    const resp = await handleDeleteSession(sid, purge, removeWorktree);
    // A refused delete (unknown session, the main session) keeps everything.
    if (!resp.ok) return resp;
    // Drop the session's resource folder (photos/mockups/…) along with it.
    purgeSessionResources(sid);
    deleteNotebook(sid);
    deps.broadcastSessionList();
    return resp;
  };
  router.post('/sessions/:id/delete', deleteSession);
  alias(router, 'DELETE /sessions/:id', 'POST /sessions/:id/delete', deleteSession);

  router.post('/sessions/:id/branch', async (c) => {
    const sourceId = c.req.param('id');
    const resp = handleBranchSession(sourceId, deps.port());
    if (resp.ok) {
      const { id } = await resp.clone().json() as { id: string };
      // Same folder as the source, so it files beside it in the sidebar.
      const prefs = loadPreferences();
      const map = (prefs.tabGroupMap as Record<string, string>) || {};
      if (map[sourceId]) deps.updatePreferences({ tabGroupMap: { ...map, [id]: map[sourceId] } });
      deps.broadcastSessionList();
    }
    return resp;
  });

  router.post('/sessions/:id/resume', (c) => {
    const sid = c.req.param('id');
    const resp = handleResumeSession(sid, deps.port());
    deps.broadcastSessionList();
    return resp;
  });

  router.post('/sessions/:id/stop', async (c) => {
    const sid = c.req.param('id');
    const resp = await handleStopSession(sid);
    deps.broadcastSessionList();
    return resp;
  });

  router.post('/sessions/:id/restart', async (c) => {
    const sid = c.req.param('id');
    // A restart is how the user picks up models released since the catalogs
    // were read: let the next /providers/*/info ask the CLIs again. Claude's
    // list arrives on its own once the new runtime is up (supported_models).
    forgetCodexInfo();
    forgetOpencodeInfo();
    const resp = await handleRestartSession(sid, deps.port());
    deps.broadcastSessionList();
    return resp;
  });

  // Move a session to another provider in place (the Rust app's provider menu).
  const switchProvider = async (c: Ctx) => {
    const sid = c.req.param('id')!;
    const body = await c.req.raw.json().catch(() => ({})) as { provider?: unknown };
    const provider = typeof body.provider === 'string' ? body.provider : '';
    const before = sessions.get(sid)?.provider;
    const resp = await handleSwitchProvider(sid, provider, deps.port());
    const after = sessions.get(sid)?.provider;
    if (resp.ok && after && after !== before) {
      // The new runtime starts without the earlier turns; say so in the thread.
      const message: ChatMessage = {
        id: randomUUID(), role: 'system', timestamp: Date.now(),
        content: `Switched to ${after}. It continues from the messages above; tool results and file contents from before are not carried over.`,
      };
      if (addMessage(sid, message)) deps.broadcastToSession(sid, { type: 'message', sessionId: sid, message });
    }
    deps.broadcastSessionList();
    return resp;
  };
  router.post('/sessions/:id/switch-provider', switchProvider);
  alias(router, 'POST /sessions/:id/provider', 'POST /sessions/:id/switch-provider', switchProvider);

  router.post('/sessions/:id/clear', async (c) => {
    const sid = c.req.param('id');
    const resp = await handleClearSession(sid);
    if (!resp.ok) return resp;
    // Tell every connected UI to drop its in-memory chat for this session
    // before pushing the updated session list.
    const clearedMsg = JSON.stringify({ type: 'session_cleared', sessionId: sid });
    for (const ws of deps.frontendClients) { try { ws.send(clearedMsg); } catch {} }
    deps.broadcastSessionList();
    return resp;
  });

  // ── Notes, saved commands, checklist, snippets ───────────────────────────

  router.get('/sessions/:id/notes', (c) => handleSessionNotes(c.req.param('id'), c.req.raw));
  // handleSessionNotes writes on any method but GET.
  const writeNotes = (c: Ctx) => handleSessionNotes(c.req.param('id')!, c.req.raw);
  router.post('/sessions/:id/notes/update', writeNotes);
  alias(router, 'PUT /sessions/:id/notes', 'POST /sessions/:id/notes/update', writeNotes);

  const saveCommands = (sessionId: string, commands: unknown) => {
    if (commands !== undefined && !(Array.isArray(commands) && commands.every((x) => typeof x === 'string'))) {
      return Response.json({ error: 'commands must be a list of strings' }, { status: 400, headers: corsHeaders });
    }
    const session = sessions.get(sessionId);
    if (!session) return Response.json({ error: 'not found' }, { status: 404, headers: corsHeaders });
    session.savedCommands = (commands as string[] | undefined) ?? [];
    saveSessions();
    return Response.json({ ok: true }, { headers: corsHeaders });
  };
  router.post('/sessions/:id/commands/update', async (c) => {
    const body = await jsonObject<{ commands?: unknown }>(c);
    if (!body) return badBody();
    return saveCommands(c.req.param('id'), body.commands);
  });
  // Old path: the session id travels in the body.
  alias(router, 'POST /save-commands', 'POST /sessions/:id/commands/update', async (c: Ctx) => {
    const body = await jsonObject<{ sessionId?: string; commands?: unknown }>(c);
    if (!body?.sessionId) return Response.json({ error: 'sessionId required' }, { status: 400, headers: corsHeaders });
    return saveCommands(body.sessionId, body.commands);
  });

  // The agent writes the checklist through its tools (provider/checklist-tools.ts);
  // these are the user's edits from the pinned strip: tick/untick a step, add
  // one, or undo the agent's last change to the plan. The agent hears about them
  // at the start of its next turn (takeChecklistNotices).
  const getSessionChecklist = (c: Ctx) => {
    if (!sessions.has(c.req.param('id')!)) return Response.json({ error: 'Session not found' }, { status: 404, headers: corsHeaders });
    return Response.json({ checklist: checklistToJSON(getChecklist(c.req.param('id')!)) }, { headers: corsHeaders });
  };
  router.get('/sessions/:id/checklist', getSessionChecklist);
  alias(router, 'GET /session-checklist/:id', 'GET /sessions/:id/checklist', getSessionChecklist);

  const editChecklist = async (c: Ctx) => {
    const sessionId = c.req.param('id')!;
    if (!sessions.has(sessionId)) return Response.json({ ok: false, error: 'Session not found' }, { status: 404, headers: corsHeaders });
    const current = getChecklist(sessionId);
    if (!current) return Response.json({ ok: false, error: 'This session has no checklist' }, { status: 404, headers: corsHeaders });
    let body: Record<string, unknown>;
    try { body = await c.req.raw.json() as Record<string, unknown>; } catch { body = {}; }
    let op: UserOp;
    if (body.op === 'toggle' && typeof body.step === 'string') op = { op: 'toggle', step: body.step };
    else if (body.op === 'add' && typeof body.title === 'string') op = { op: 'add', title: body.title.slice(0, 80) };
    else if (body.op === 'undo') op = { op: 'undo' };
    else return Response.json({ ok: false, error: 'Expected {op:"toggle",step} | {op:"add",title} | {op:"undo"}' }, { status: 400, headers: corsHeaders });
    const res = applyUserOp(current, op);
    if ('error' in res) return Response.json({ ok: false, error: res.error }, { status: 400, headers: corsHeaders });
    commitChecklist(sessionId, res.checklist);
    return Response.json({ ok: true, checklist: checklistToJSON(res.checklist) }, { headers: corsHeaders });
  };
  router.post('/sessions/:id/checklist/edit', editChecklist);
  alias(router, 'POST /session-checklist/:id', 'POST /sessions/:id/checklist/edit', editChecklist);

  // Persist a pasted code snippet under ~/.codiby/<sessionId>/<uuid><ext>. The
  // composer calls this when a paste is too large to inline; the returned path
  // is referenced from the chat message as a clickable badge.
  const saveSnippet = (sessionId: string | undefined, body: { content?: string; ext?: string }) => {
    if (!sessionId || body.content == null) {
      return Response.json({ error: 'sessionId and content required' }, { status: 400, headers: corsHeaders });
    }
    // The id names a folder under ~/.codiby: never a path that leaves it.
    if (sessionId === '.' || sessionId === '..' || /[/\\]/.test(sessionId)) {
      return Response.json({ error: 'Invalid sessionId' }, { status: 400, headers: corsHeaders });
    }
    // Sanitize the extension to a short alnum token so we never build a weird path.
    const ext = (body.ext || '').replace(/[^a-z0-9]/gi, '').slice(0, 12);
    const uuid = randomUUID();
    const name = ext ? `${uuid}.${ext}` : uuid;
    const dir = join(CODIBY_DIR, sessionId);
    mkdirSync(dir, { recursive: true });
    const filePath = join(dir, name);
    writeFileSync(filePath, body.content, 'utf-8');
    return Response.json({ path: filePath, name, uuid }, { headers: corsHeaders });
  };
  router.post('/sessions/:id/snippets', async (c) => {
    try {
      const body = await c.req.raw.json() as { content?: string; ext?: string };
      return saveSnippet(c.req.param('id'), body);
    } catch (e: any) {
      return Response.json({ error: e.message }, { status: 500, headers: corsHeaders });
    }
  });
  // Old path: the session id travels in the body.
  alias(router, 'POST /snippet', 'POST /sessions/:id/snippets', async (c: Ctx) => {
    try {
      const body = await c.req.raw.json() as { sessionId?: string; content?: string; ext?: string };
      return saveSnippet(body.sessionId, body);
    } catch (e: any) {
      return Response.json({ error: e.message }, { status: 500, headers: corsHeaders });
    }
  });

  // ── Messages, suggestions, tasks ─────────────────────────────────────────

  /**
   * Tres respuestas que el usuario puede enviar de un toque, para el cliente
   * móvil. Se pide bajo demanda al terminar un turno y no se guarda: cuesta una
   * llamada corta y queda obsoleta en cuanto alguien escribe.
   *
   * Un fallo devuelve `[]` con 200, no un error. La fila de chips es un extra;
   * si no se puede generar, simplemente no aparece.
   */
  router.get('/sessions/:id/suggestions', async (c) => {
    const sessionId = c.req.param('id');
    const session = sessions.get(sessionId);
    if (!session) {
      return Response.json({ error: 'session not found' }, { status: 404, headers: corsHeaders });
    }

    // El último mensaje del asistente que de verdad dice algo: una herramienta o
    // un razonamiento no dan pie a una respuesta.
    const messages = getSessionState(sessionId).messages;
    let lastText = '';
    for (let i = messages.length - 1; i >= 0; i--) {
      const m = messages[i]!;
      if (m.role !== 'assistant' || m.toolName) continue;
      // Not tool output, and not a sub-agent's own text (it belongs to the
      // Agents window): a background one can write after the final answer, and
      // the suggestions would reply to it instead.
      if (m.isToolResult || m.isThinking || isSubagentChatter(m)) continue;
      if (typeof m.content === 'string' && m.content.trim().length > 0) {
        lastText = m.content;
        break;
      }
    }
    if (!lastText) {
      return Response.json({ suggestions: [] }, { headers: corsHeaders });
    }

    const { suggestReplies } = await import('../../suggestions/suggest');
    const suggestions = await suggestReplies({ lastMessage: lastText, cwd: session.cwd });
    return Response.json({ suggestions }, { headers: corsHeaders });
  });

  // Page of chat history older than `before_seq`. Subscribe replays only the
  // last MAX_CLIENT_MESSAGES; the "Show older" button pages the rest in from
  // here so the renderer never holds the full transcript.
  router.get('/sessions/:id/messages', (c) => {
    const sessionId = c.req.param('id');
    if (!sessions.has(sessionId)) {
      return Response.json({ error: 'session not found' }, { status: 404, headers: corsHeaders });
    }
    const url = new URL(c.req.url);
    const beforeSeq = Number(url.searchParams.get('before_seq'));
    if (!Number.isFinite(beforeSeq)) {
      return Response.json({ error: 'before_seq required' }, { status: 400, headers: corsHeaders });
    }
    const limit = Math.min(500, Math.max(1, Number(url.searchParams.get('limit')) || 200));
    // `after_seq`: the phone already has everything up to there and only wants
    // what came after — opening a chat stops re-downloading the last page.
    const afterSeq = Number(url.searchParams.get('after_seq'));
    if (url.searchParams.has('after_seq') && Number.isFinite(afterSeq)) {
      return Response.json(getNewerMessages(sessionId, afterSeq, beforeSeq, limit), { headers: corsHeaders });
    }
    return Response.json(getOlderMessages(sessionId, beforeSeq, limit), { headers: corsHeaders });
  });

  // HTTP path a remote bridge serves when the renderer sends a message to a
  // remote session directly through its tunnel.
  router.post('/sessions/:id/messages', async (c) => {
    const req = c.req.raw;
    const sid = c.req.param('id');
    let body: { text?: string; images?: { media_type: string; data: string }[] } = {};
    try { body = await req.json() as typeof body; } catch {}
    // A photo on its own is a whole message: the phone sends images with no text.
    if (!body.text && !body.images?.length) return Response.json({ error: 'text or images required' }, { status: 400, headers: corsHeaders });
    // The phone and remote renderers post here: a person typing, so barge in.
    const origin = messageOriginFromRequest(req, peerAddress(c));
    const result = await deps.sendMessageToSession(sid, body.text ?? '', body.images, { bargeIn: true, origin });
    // A failed send is an error status, not a 200 with `ok: false`: clients that
    // only check the status (the phone) would otherwise report it as sent.
    const status = result.ok ? 200 : result.error === 'Session not found' ? 404 : 503;
    return Response.json(result, { status, headers: corsHeaders });
  });

  // One sub-agent's whole conversation (prompt, thoughts, text, tools) for the
  // Agents window. Its own text is kept out of the chat window, so this is the
  // only place it is served from.
  router.get('/sessions/:id/tasks/:taskId/messages', (c) => {
    const sessionId = c.req.param('id');
    if (!sessions.has(sessionId)) {
      return Response.json({ error: 'session not found' }, { status: 404, headers: corsHeaders });
    }
    const taskId = c.req.param('taskId');
    const task = getSessionState(sessionId).tasks?.[taskId] ?? null;
    const toolUseId = task?.toolUseId ?? new URL(c.req.url).searchParams.get('tool_use_id');
    return Response.json({ task, messages: getTaskMessages(sessionId, taskId, toolUseId) }, { headers: corsHeaders });
  });

  // The agents inside a workflow task. The SDK streams a workflow as one task,
  // so they are read from its own transcript files (session/workflow-agents.ts);
  // `found: false` while the Workflow tool has not said where those live yet.
  router.get('/sessions/:id/tasks/:taskId/agents', async (c) => {
    const sessionId = c.req.param('id');
    if (!sessions.has(sessionId)) {
      return Response.json({ error: 'session not found' }, { status: 404, headers: corsHeaders });
    }
    const task = getSessionState(sessionId).tasks?.[c.req.param('taskId')];
    if (!task) return Response.json({ error: 'task not found' }, { status: 404, headers: corsHeaders });
    const { listWorkflowAgents, resolveWorkflowDir } = await import('../../session/workflow-agents');
    const dir = resolveWorkflowDir(sessionId, task, { messages: getSessionState(sessionId).messages });
    if (!dir) return Response.json({ found: false, agents: [] }, { headers: corsHeaders });
    return Response.json({ found: true, agents: await listWorkflowAgents(dir, task.status) }, { headers: corsHeaders });
  });

  // One workflow agent's conversation. `?after_seq=N` returns only what came
  // after N — the window polls with it while the agent runs.
  router.get('/sessions/:id/tasks/:taskId/agents/:agentId/messages', async (c) => {
    const sessionId = c.req.param('id');
    if (!sessions.has(sessionId)) {
      return Response.json({ error: 'session not found' }, { status: 404, headers: corsHeaders });
    }
    const task = getSessionState(sessionId).tasks?.[c.req.param('taskId')];
    if (!task) return Response.json({ error: 'task not found' }, { status: 404, headers: corsHeaders });
    const { listWorkflowAgents, readWorkflowAgentMessages, resolveWorkflowDir } = await import('../../session/workflow-agents');
    const dir = resolveWorkflowDir(sessionId, task, { messages: getSessionState(sessionId).messages });
    const agentId = c.req.param('agentId');
    const raw = new URL(c.req.url).searchParams.get('after_seq');
    const afterSeq = raw === null ? undefined : Number(raw);
    const transcript = dir ? await readWorkflowAgentMessages(dir, agentId, { afterSeq }) : null;
    if (!dir || !transcript) return Response.json({ error: 'agent not found' }, { status: 404, headers: corsHeaders });
    const [agent] = await listWorkflowAgents(dir, task.status, { only: agentId });
    return Response.json({ agent: agent ?? null, ...transcript }, { headers: corsHeaders });
  });

  // ── Debug ────────────────────────────────────────────────────────────────

  // Diagnostic snapshot of a session's runtime state.
  const debugSnapshot = (c: Ctx) => {
    const id = c.req.param('id')!;
    const s = sessions.get(id);
    if (!s) return Response.json({ error: 'not found' }, { status: 404, headers: corsHeaders });
    return Response.json({
      id: s.id,
      status: s.status,
      runtimeStatus: s.runtimeStatus,
      ready: s.ready,
      provider: s.provider,
      hasProviderSession: !!s.providerSession,
      browserWsCount: s.browserWs.size,
      frontendClientsCount: deps.frontendClients.size,
      subscribedCount: [...deps.subscriptions.values()].filter(subs => subs.has(id)).length,
    }, { headers: corsHeaders });
  };
  router.get('/sessions/:id/debug', debugSnapshot);
  // The old path shares `/debug/<x>` with the static `GET /debug/targets`
  // (another router): leave that one to its own route whatever the mount order.
  alias(router, 'GET /debug/:id', 'GET /sessions/:id/debug', async (c: Ctx, next: () => Promise<void>) => {
    if (c.req.param('id') === 'targets') return next();
    return debugSnapshot(c);
  });

  // ── Interrupted turns ────────────────────────────────────────────────────
  // Sessions the previous run left mid-turn (see session/interrupted.ts). The
  // UI asks once on launch; restoring sends a plain "continue" (RESUME_PROMPT,
  // shared with agent/dispatch.ts, which recognises a resumed turn by it),
  // which also respawns the provider with its resume id.

  router.get('/interrupted-sessions', () => {
    const list = getInterruptedTurns().flatMap(({ sessionId, at }) => {
      const s = sessions.get(sessionId);
      return s ? [{ id: s.id, name: s.name, cwd: s.cwd, interruptedAt: at }] : [];
    });
    return Response.json(list, { headers: corsHeaders });
  });

  router.post('/interrupted-sessions/resume', async (c) => {
    const body = await c.req.json().catch(() => ({})) as { ids?: string[] };
    const offered = new Set(getInterruptedTurns().map(t => t.sessionId));
    const ids = (Array.isArray(body.ids) ? body.ids : []).filter(id => typeof id === 'string' && offered.has(id));
    clearInterruptedTurns(ids);
    const results = await Promise.all(ids.map(async (id) => ({ id, ...(await deps.sendMessageToSession(id, RESUME_PROMPT)) })));
    return Response.json(results, { headers: corsHeaders });
  });

  router.post('/interrupted-sessions/dismiss', async (c) => {
    const body = await c.req.json().catch(() => ({})) as { ids?: unknown };
    // No `ids`: dismiss them all. Otherwise only the string ids in the list.
    clearInterruptedTurns(Array.isArray(body?.ids) ? body.ids.filter((id): id is string => typeof id === 'string') : undefined);
    return Response.json({ ok: true }, { headers: corsHeaders });
  });

  // ── Codex threads ────────────────────────────────────────────────────────
  // Codex threads started in a terminal, importable as sessions so they can be
  // continued here (see session/codex-import.ts).

  router.get('/codex/threads', (c) => {
    const limit = Math.min(Number(c.req.query('limit')) || 50, 200);
    return Response.json(listCodexThreads(limit), { headers: corsHeaders });
  });

  router.post('/codex/threads/:id/import', (c) => {
    const result = importCodexThread(c.req.param('id'), { permissionMode: getDefaultPermissionMode() });
    if (!result) return Response.json({ error: 'Codex thread not found' }, { status: 404, headers: corsHeaders });
    const { session, added, created } = result;
    if (created) deps.maybeAutoGroupSession(session.id, session.cwd);
    else for (const message of added) deps.broadcastToSession(session.id, { type: 'message', sessionId: session.id, message });
    deps.broadcastSessionList();
    return Response.json({ session: sessionToJSON(session, deps.port()), added: added.length, created }, { headers: corsHeaders });
  });

  return router;
}
