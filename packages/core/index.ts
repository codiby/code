/**
 * Bridge server entry point.
 *
 * Run as HTTP server (default): bun run server/index.ts
 * Run as MCP server (stdio):    bun run server/index.ts --mcp
 */

import type { WebSocketHandler } from 'bun';
import { writeFileSync, unlinkSync, mkdirSync } from 'fs';
import { dirname, join } from 'path';
import { homedir, hostname } from 'os';
import { randomUUID } from 'crypto';

import { PORT, HOST, CLAUDE_BIN, corsHeaders, CWD, loadOrCreateMobileToken, getLanIp, resolveTls } from './config/config';
import { notifyPermissionResolved } from './integrations/notify';
import { log, logError, registerGlobalErrorHandlers } from './lib/logger';
import { startupLogLines } from './lib/startup-log';
import { sessions, loadSessions, saveSessions, sessionToJSON, setStatusBroadcaster } from './session/sessions';
import { grantAttachedPaths } from './session/granted-paths';
import { loadRemotes } from './network/remotes';
import { migrateToCodiby } from './lib/migrate-to-codiby';
import { cleanupStaleControlSockets } from './network/ssh-tunnel';
// Remote traffic is no longer proxied by bun — the renderer connects directly
// to each remote's tunnelled bridge (Electron main owns the SSH tunnels), so
// the former gateway/ssh-tunnel imports are gone.
import { isRemoteGroupId } from './network/remote-groups-cache';
import { bindSubscriptionMap, clientOrigin, forgetClientOrigin, registerClientOrigin } from './network/client-origin';
import type { ClientOrigin } from './network/client-origin';
import { viewerLocationReminder } from './network/remote-viewer';
import { buildMessageOrigin, messageOriginReminder, type MessageOrigin } from './network/message-origin';
import { setPortForwardListener } from './network/port-forward';
import { publishedPortsFor } from './handlers/published-ports';
import { onLocalWrite as onProjectsWrite, setProjectSyncStore, startProjectSync } from './projects/sync';
import { configureAutomationRunner, completeAutomationRun, failAutomationRun } from './automation/runner';
import { startAutomationScheduler } from './automation/scheduler';
import { configureRequirementsRunner } from './requirements/runner';
import { listBrowserPreviews } from './provider/sdk-tools';
import { getCodexInfo } from './handlers/codex-info';
import { loadInterruptedTurns } from './session/interrupted';
import { ClaudeAdapter } from './provider/adapters/claude';
import { CodexAdapter } from './provider/adapters/codex';
import { OpenCodeAdapter } from './provider/adapters/opencode';
import { AntigravityAdapter } from './provider/adapters/antigravity';
import { registerProvider } from './provider/registry';
import { setBridgeDeps, startProviderSession } from './provider/lifecycle';
import { claudeSlashCommands } from './provider/slash-probe';
import { DEFAULT_PROVIDER } from './provider/registry';
import type { Session } from './types';
import { effectiveModel, getDefaultModels } from './provider/default-model';
import { resolvePermissionDecision, clearPendingDecisionsForSession } from './provider/bridge';
import { handleBrowserResponse, setDesktopBrowserProbe } from './provider/browser-cdp';
import { handleViewerForwardResponse } from './network/viewer-forward';
import { saveResource } from './handlers/resources';
import { startProcessMonitor } from './process/process-monitor';
import { trackedProcesses, restoreProcessRegistry } from './handlers/processes';
import { setTerminalBroadcaster, attachTerminal } from './handlers/terminals';
import { git } from './handlers/git';
import { rootRepoOf, WORKTREE_CWD_RE } from './handlers/worktree';
import { planAutoGroup, planAutoGroupExisting, type AutoGroup } from './config/auto-group';
import { expiredDisposables, refileDisposables } from './session/disposables';
import { idleSessions } from './session/idle-shutdown';
import { dedupePreferenceGroups } from './config/group-dedupe';
import { getOrCreateLsp, sendToLsp, addLspClient, removeLspClient } from './handlers/lsp';
import { getConnection, addCdpClient, removeCdpClient, sendCdpMessage } from './handlers/cdp';
import { registerShutdownHandlers } from './lib/shutdown';
import { startAgent, createAgentApi } from './agent';
import { ensureMcpConfig } from './mcp/ensure-mcp-config';
import * as pluginHost from './plugin-host/index';
import { setMcpDeps } from './mcp/mcp';
import { getSessionState, updateSessionState, addMessage, healOrphanedToolUses, updateUIState, getStateForClient, getLastActivityAt } from './session/state';
import type { ChatMessage } from './session/state';
import { onChecklistTurnEnd, takeChecklistNotices } from './session/checklist-store';
import { loadPRLinks, loadPreferences, savePreferences } from './session/storage';
import { createDocsApp } from './api/swagger';
import { Hono } from 'hono';
import { gate, type BridgeEnv } from './api/http';
import { routeDocs } from './api/route-docs';
import { APP_VERSION } from './config/version';
import { localUiOnly, loopbackOnly, ownerOnly, requestContext, requireAuth } from './api/access';
import { createAutomationsRouter } from './api/routes/automations';
import { createBoardsRouter } from './api/routes/boards';
import { createDebugRouter } from './api/routes/debug';
import { createFilesRouter } from './api/routes/files';
import { createGitRouter } from './api/routes/git';
import { createHealthRouter, createHostRouter } from './api/routes/host';
import { createLspRouter } from './api/routes/lsp';
import { createMcpRouter } from './api/routes/mcp';
import { createMemoryRouter } from './api/routes/memory';
import { createMobileRouter } from './api/routes/mobile';
import type { SessionListStatus } from './types';
import { createPeersRouter } from './api/routes/peers';
import { createPluginsRouter } from './api/routes/plugins';
import { createProvidersRouter } from './api/routes/providers';
import { createPrsRouter } from './api/routes/prs';
import { createPublishedPortsRouter } from './api/routes/published-ports';
import { createRemotesRouter } from './api/routes/remotes';
import { createRequirementsRouter } from './api/routes/requirements';
import { createNotebookRouter } from './api/routes/notebook';
import { flushNotebooks, setNotebookBroadcaster, takeNotebookNotices } from './notebook/store';
import { createResourcesRouter } from './api/routes/resources';
import { createSessionsRouter } from './api/routes/sessions';
import { createSettingsRouter } from './api/routes/settings';
import { createSkillsRouter } from './api/routes/skills';
import { createStatsRouter } from './api/routes/stats';
import { createTerminalsRouter } from './api/routes/terminals';
import { createTunnelsRouter } from './api/routes/tunnels';
import { createVoiceRouter } from './api/routes/voice';
import { createWebSocketsRouter } from './api/routes/websockets';
import { createCommsRouter } from './api/routes/comms';
import { createHubLinkRouter } from './api/routes/hub-link';
import { scopeLookup } from './api/scope';
import { startHubLink } from './link/manager';
import { startHubMemory } from './mcp/hub-memory';
import { onHubRemotesChange, startHubRemotes } from './network/hub-remotes';
import { sessionsChanged as hubSessionsChanged, setSessionsSource } from './link/events';
import { enabledProviders } from './config/node';
import { listProviders } from './provider/registry';
import { withSchemas } from './api/validate';
import { openVoice, voiceMessage, closeVoice, speakTurnResult, setVoiceDeps, voiceStateOf } from './integrations/voice';
import { openDictation, dictationMessage, closeDictation } from './integrations/dictation';
import { openPhone, phoneMessage, closePhone } from './integrations/phone';
import { closeTcpTunnel, openTcpTunnel, tcpTunnelMessage } from './network/hub-tcp-tunnel';
import { closeRemoteShell, openRemoteShell, remoteShellMessage } from './network/remote-shell';
import { closeRemoteXfer, openRemoteXfer, remoteXferMessage } from './network/remote-xfer';

// ---------------------------------------------------------------------------
// Startup
// ---------------------------------------------------------------------------

// Install the last-resort error net first, so a throw/rejection during any of
// the startup steps below (or later, at request time) is logged instead of
// crashing the sidecar and taking every session down with it.
registerGlobalErrorHandlers('server');

// Register provider adapters before loading sessions (so default provider exists)
registerProvider(new ClaudeAdapter());
registerProvider(new CodexAdapter());
registerProvider(new OpenCodeAdapter());
registerProvider(new AntigravityAdapter());

// `--spawned-by=app|service` (or `CODIBY_SPAWN_MODE=app|service`) tells the
// server who launched it. Used purely for telemetry and the PATH-enrichment
// heuristic in config.ts — session spawn is always lazy now: persisted
// sessions are surfaced to the UI immediately, but no Claude process is
// resumed until the user focuses that tab (or a message arrives for it).
type SpawnMode = 'app' | 'service';
function parseSpawnMode(): SpawnMode {
  const argv = process.argv.slice(2);
  for (let i = 0; i < argv.length; i++) {
    const a = argv[i]!;
    if (a === '--spawned-by') {
      return argv[i + 1] === 'app' ? 'app' : 'service';
    }
    if (a.startsWith('--spawned-by=')) {
      return a.slice('--spawned-by='.length) === 'app' ? 'app' : 'service';
    }
  }
  return (process.env.CODIBY_SPAWN_MODE || '').toLowerCase() === 'app' ? 'app' : 'service';
}
const SPAWN_MODE: SpawnMode = parseSpawnMode();

// Move legacy `~/.claude/ui-*` data into `~/.codiby/` before any loader
// touches disk. No-op once the move has happened.
migrateToCodiby();
loadSessions();
// Turns the previous run never finished.
loadInterruptedTurns((id) => {
  const s = sessions.get(id);
  return !!s && s.status === 'open';
});
loadRemotes();
restoreProcessRegistry();
ensureMcpConfig();
registerShutdownHandlers();

// ---------------------------------------------------------------------------
// Frontend WebSocket multiplexer
// ---------------------------------------------------------------------------

/** All connected frontend WebSocket clients */
const frontendClients = new Set<any>();

/** Which session IDs each frontend client is subscribed to */
const subscriptions = new Map<any, Set<string>>();

// Lets client-origin answer "is this session being watched from another
// machine?" per session rather than for the bridge as a whole.
bindSubscriptionMap(subscriptions);

// Most forwards are opened by the agent, not the user, so the popover has to
// hear about them rather than wait to be refreshed.
setPortForwardListener((sessionId) => {
  broadcastToSession(sessionId, {
    type: 'published_ports',
    sessionId,
    ports: publishedPortsFor(sessionId),
  });
});

/** Frontend clients that can forward browser CDP calls to Electron. */
const browserCdpClients = new Set<any>();

/** Frontend clients that can open an SSH `-L` back to their own machine —
 *  Electron renderers, which own the ControlMaster. See network/viewer-forward. */
const remoteForwardClients = new Set<any>();

/** Broadcast a message to all frontend clients subscribed to a given session */
function broadcastToSession(sessionId: string, msg: object) {
  const data = JSON.stringify(msg);
  for (const [ws, subs] of subscriptions) {
    if (subs.has(sessionId)) {
      try { ws.send(data); } catch {}
    }
  }
}

/** Asks the viewers watching this session to tunnel a port back to themselves.
 *  Returns how many got the request so the caller can fall back to publishing
 *  when nobody can — a web viewer or a phone has no SSH to offer. */
function sendForwardRequest(sessionId: string, msg: object): number {
  const data = JSON.stringify(msg);
  let reached = 0;
  for (const [ws, subs] of subscriptions) {
    if (!subs.has(sessionId) || !remoteForwardClients.has(ws)) continue;
    try { ws.send(data); reached++; } catch {}
  }
  return reached;
}

/** Browser controls must be routed only to Electron renderers. Broadcasting to
 * web clients lets their missing-native-bridge error win the response race. */
function sendBrowserRequest(sessionId: string, msg: object) {
  const data = JSON.stringify(msg);
  for (const [ws, subs] of subscriptions) {
    if (subs.has(sessionId) && browserCdpClients.has(ws)) {
      try { ws.send(data); } catch {}
    }
  }
}

// Sessions nobody can serve from a desktop app fall back to the bridge's headless browser.
setDesktopBrowserProbe((sessionId) => {
  for (const [ws, subs] of subscriptions) {
    if (subs.has(sessionId) && browserCdpClients.has(ws)) return true;
  }
  return false;
});

/** Build the merged local + cached-remote session list the frontend
 *  consumes. Local entries get `remoteId: null`; remote entries are flattened
 *  into the same wire shape as a local session, with the remote's color/name
 *  attached so the sidebar can tint them. */
function buildFullSessionList(status?: SessionListStatus): any[] {
  // Local sessions only. Remote sessions are discovered by the renderer over
  // its DIRECT connection to each remote's tunnelled bridge — bun no longer
  // proxies or mirrors them.
  const listed = [...sessions.values()].filter(s => !status || (s.status ?? 'open') === status);
  return listed.map(s => {
    const j = sessionToJSON(s, server.port) as any;
    j.remoteId = null;
    j.remoteColor = null;
    j.remoteName = null;
    return j;
  });
}

/** Broadcast a message to *every* connected frontend client, regardless of
 *  session subscription. Used for sidebar-wide signals like `session_activity`,
 *  which must reach a client even for sessions it isn't actively viewing. */
function broadcastToAllClients(msg: object) {
  const data = JSON.stringify(msg);
  for (const ws of frontendClients) {
    try { ws.send(data); } catch {}
  }
}

/**
 * The session list as one client gets it. The phone opens `/ws?sessions=open`:
 * archived sessions pile up by the thousand and it shows them only on request.
 */
function sessionListMessage(ws: { data?: unknown }): string {
  const openOnly = (ws.data as { openSessionsOnly?: boolean } | undefined)?.openSessionsOnly === true;
  return JSON.stringify({ type: 'sessions', sessions: buildFullSessionList(openOnly ? 'open' : undefined) });
}

/** Broadcast the session list to all connected frontend clients */
function broadcastSessionList() {
  // Built once per kind of client, and only for the kinds connected.
  const built = new Map<boolean, string>();
  for (const ws of frontendClients) {
    const kind = ws.data?.openSessionsOnly === true;
    let msg = built.get(kind);
    if (msg === undefined) built.set(kind, msg = sessionListMessage(ws));
    try { ws.send(msg); } catch {}
  }
  hubSessionsChanged();
}

/** Broadcast the configured-remotes list to all clients. Live tunnel status is
 *  no longer bun's concern — the renderer gets it from Electron main. */
function broadcastRemoteList() {
  // Lazy require avoids circular import at module load.
  const { listRemotes } = require('./network/remotes') as typeof import('./network/remotes');
  const list = listRemotes();
  const data = JSON.stringify({ type: 'remotes', remotes: list });
  for (const ws of frontendClients) {
    try { ws.send(data); } catch {}
  }
}

// Repaint the sidebar when a session auto-unarchives on an incoming message.
setStatusBroadcaster(broadcastSessionList);

// Poll each session's process subtree for running children + listening ports,
// pushing `session_activity` to the frontend's sidebar badges on change. Sent
// to all clients (not subscription-scoped) so badges stay live for every
// session in the sidebar, not just the one the user is viewing.
startProcessMonitor((_sessionId, msg) => broadcastToAllClients(msg));

/** Broadcast the full preferences object so clients stay in sync after a
 *  server-side mutation (e.g. an MCP tool updating tab groups).
 *
 *  These preferences are this machine's, and nothing else. We used to splice in
 *  every remote's cached tab groups here so remote sessions would render
 *  grouped, but the frontend now holds a direct connection to each remote and
 *  folds their groups in itself (`ui/src/lib/remote-groups.ts`) — from live
 *  data, not from a cache that only `scheduleRemoteRefresh` ever wrote and
 *  which nothing has called since sessions stopped being proxied. Splicing also
 *  meant the client couldn't tell a remote group from a local one, so its next
 *  write echoed them straight back into ui-preferences.json. */
function broadcastPreferences(prefs: Record<string, unknown>) {
  const msg = JSON.stringify({ type: 'preferences', preferences: prefs });
  for (const ws of frontendClients) {
    try { ws.send(msg); } catch {}
  }
}

/** Broadcast the whole session→PRs map after a write. Global rather than
 *  session-scoped because the sessions board renders a PR chip for every row,
 *  not just the tab in front of the user. */
function broadcastPrLinks() {
  const msg = JSON.stringify({ type: 'pr_links', prLinks: loadPRLinks() });
  for (const ws of frontendClients) {
    try { ws.send(msg); } catch {}
  }
}

/** Broadcast the keybinding override map so every window stays in sync after
 *  the shortcuts editor saves a change. */
function broadcastKeybindings(overrides: Record<string, string | null>) {
  const msg = JSON.stringify({ type: 'keybindings', keybindings: overrides });
  for (const ws of frontendClients) {
    try { ws.send(msg); } catch {}
  }
}

/** Tell every connected frontend to switch its active tab to `sessionId`.
 *  Used when an external trigger (e.g. the `codiby` CLI) creates a session
 *  and wants the user to land on it immediately. */
function broadcastFocusSession(sessionId: string) {
  const msg = JSON.stringify({ type: 'focus_session', sessionId });
  for (const ws of frontendClients) {
    try { ws.send(msg); } catch {}
  }
}

/**
 * Merge-update preferences on disk and broadcast the new state to every
 * connected frontend. Used by MCP tools that mutate tab groups etc.
 */
/** Live sessions that follow the default (no model of their own) switch to the
 *  new default as soon as it changes, instead of on their next restart. */
async function applyDefaultModels(before: Record<string, string>) {
  const after = getDefaultModels();
  for (const session of sessions.values()) {
    const provider = session.provider || 'claude';
    if (session.model || !session.providerSession || before[provider] === after[provider]) continue;
    try { await session.providerSession.setModel(effectiveModel(session)); } catch {}
  }
}

function updatePreferences(partial: Record<string, unknown>): Record<string, unknown> {
  const prefs = loadPreferences();
  // Snapshot before the merge below mutates `prefs` in place: project sync
  // compares the two.
  const before = { ...prefs };
  // A group that lives on another machine is recognisable by its id prefix, and
  // never belongs in this file. The frontend already drops them on the way out
  // (`stripRemoteGroups`); this is the same rule at the only place that writes,
  // so an older or third-party client can't reintroduce them either.
  const clean = { ...partial };
  if (clean.tabGroups && typeof clean.tabGroups === 'object') {
    clean.tabGroups = Object.fromEntries(
      Object.entries(clean.tabGroups as Record<string, unknown>)
        .filter(([gid]) => !isRemoteGroupId(gid)),
    );
  }
  if (clean.tabGroupMap && typeof clean.tabGroupMap === 'object') {
    clean.tabGroupMap = Object.fromEntries(
      Object.entries(clean.tabGroupMap as Record<string, unknown>)
        .filter(([, gid]) => typeof gid !== 'string' || !isRemoteGroupId(gid)),
    );
  }
  // Same-name sibling groups fold into one here, so every client (desktop,
  // Android, other windows) renders the same folders from the broadcast below
  // instead of each resolving duplicates its own way.
  const next = dedupePreferenceGroups(Object.assign(prefs, clean));
  // A window writing its groups from a stale copy would otherwise make the
  // Disposables folder vanish for good.
  const refiled = refileDisposables(
    sessions.values(),
    (next.tabGroups as Record<string, AutoGroup>) || {},
    (next.tabGroupMap as Record<string, string>) || {},
  );
  if (refiled) Object.assign(next, { tabGroups: refiled.groups, tabGroupMap: refiled.map });
  // Projects merge per id and get a new version when their definition or
  // organization changed; the bridges then replicate them (projects/sync.ts).
  const stamped = onProjectsWrite(before, next);
  savePreferences(stamped);
  broadcastPreferences(stamped);
  return stamped;
}

/** Fold the duplicates an older build left behind, before any client reads. */
{
  const prefs = loadPreferences();
  const next = dedupePreferenceGroups(prefs);
  if (next !== prefs) {
    savePreferences(next);
    log('[prefs] folded duplicate tab groups');
  }
}

/** Places a freshly-created session in the sidebar. Single source of truth for
 *  every session-creation entry point: HTTP `POST /sessions` (frontend, mobile,
 *  CLI) and MCP `ui_spawn_session`.
 *
 *  IO wrapper only — the rules live in `planAutoGroup`. What this adds is the
 *  one thing that needs the filesystem: resolving the repo that owns a worktree
 *  cwd. Under the current `<repo>/.worktrees/<branch>` layout the regex capture
 *  is already the repo, but legacy `<repo-parent>/.wt/<branch>` worktrees sit
 *  *outside* it and the capture lands on the containing directory (`up` instead
 *  of `utilityprofit`), so git gets asked first and the capture is the fallback.
 *  Non-worktree cwds are left alone: a session started in a subdirectory keeps
 *  grouping by that subdirectory.
 *
 *  `groupingCwd` is the cwd the *project* group is keyed on and may differ from
 *  `sessionCwd`: worktree-creation callers pass the source repo through
 *  `group_cwd` so the new tab joins the parent repo's group. `sessionCwd` is
 *  where the session actually runs, and is what the branch subgroup keys on. */
function maybeAutoGroupSession(sessionId: string, cwd: string, sessionCwd: string = cwd) {
  if (!cwd) return;
  const prefs = loadPreferences();
  const projectMatch = cwd.match(WORKTREE_CWD_RE);
  const result = planAutoGroup({
    sessionId,
    sessionCwd,
    projectCwd: projectMatch ? (rootRepoOf(cwd) ?? projectMatch[1]!) : cwd,
    groups: (prefs.tabGroups as Record<string, AutoGroup>) || {},
    map: (prefs.tabGroupMap as Record<string, string>) || {},
    sessionCwds: Object.fromEntries([...sessions.values()].map(s => [s.id, s.cwd])),
    autoGroupSessions: !!prefs.autoGroupSessions,
    groupSessionsByWorktree: prefs.groupSessionsByWorktree !== false,
    newId: randomUUID,
  });
  if (!result) return;
  updatePreferences({ tabGroups: result.groups, tabGroupMap: result.map });
}

/** Retroactively group the sessions sitting loose in the sidebar. Backs
 *  `GET /sessions/auto-group` (plan only) and `POST` (plan + apply); the rules
 *  are in `planAutoGroupExisting`, this resolves the repo roots and writes.
 *
 *  Only *this* bridge's sessions are considered. Remote sessions live on their
 *  own bridge and never enter this map, so they are skipped for free — which is
 *  what we want, since their cwd isn't a path on this machine.
 *
 *  Applying is a single `updatePreferences` carrying the *whole* `tabGroups`
 *  and `tabGroupMap`: preferences are merged with `Object.assign` at the top
 *  level, so sending only the moved entries would drop every other session's
 *  group. */
/** `remote`: sessions on remotes that are loose in the client's merged
 *  sidebar. They're filed into this machine's groups — a local placement wins
 *  over the remote's own map in that view — and their project root comes from
 *  the path (`<repo>/.worktrees/<branch>` → `<repo>`), since git can't be run
 *  on another machine's folder from here. */
function autoGroupLooseSessions(apply: boolean, remote: { id: string; cwd: string }[] = []) {
  const prefs = loadPreferences();
  const groups = (prefs.tabGroups as Record<string, AutoGroup>) || {};
  const map = (prefs.tabGroupMap as Record<string, string>) || {};
  const loose = [...sessions.values()].filter(s => s.status !== 'archived' && s.cwd && !map[s.id]);
  const remoteLoose = remote.filter(r => r.id && r.cwd && !map[r.id] && !sessions.has(r.id));

  // One git call per *distinct* directory: a dozen sessions across three repos
  // costs three, not a dozen. A non-repo directory groups by itself, as before.
  const roots = new Map<string, string>();
  for (const s of loose) if (!roots.has(s.cwd)) roots.set(s.cwd, rootRepoOf(s.cwd) ?? s.cwd);

  const result = planAutoGroupExisting({
    sessions: [
      ...loose.map(s => ({ sessionId: s.id, sessionCwd: s.cwd, projectCwd: roots.get(s.cwd)! })),
      ...remoteLoose.map(r => ({ sessionId: r.id, sessionCwd: r.cwd, projectCwd: WORKTREE_CWD_RE.exec(r.cwd)?.[1] ?? r.cwd })),
    ],
    groups, map, newId: randomUUID,
  });
  if (apply && result.moved) updatePreferences({ tabGroups: result.groups, tabGroupMap: result.map });

  return {
    groups: result.plan.map(e => ({
      name: e.name,
      // A group that doesn't exist yet has no id to report until it is
      // actually created — the planned one is discarded with the dry run.
      groupId: apply || e.exists ? e.groupId : null,
      exists: e.exists,
      sessionIds: e.sessionIds,
    })),
    moved: result.moved,
  };
}

/** Archive every disposable that has gone its lifetime without activity. They
 *  stay in the Disposables folder, so unarchiving one brings it back there. */
function sweepDisposables() {
  // Also the startup repair for disposables whose folder was lost while no
  // preference write came along to put it back.
  const prefs = loadPreferences();
  if (refileDisposables(sessions.values(), (prefs.tabGroups as Record<string, AutoGroup>) || {}, (prefs.tabGroupMap as Record<string, string>) || {})) {
    updatePreferences({});
  }
  const expired = expiredDisposables(
    [...sessions.values()].map(s => ({
      ...s,
      // Only a live provider can be mid-turn, and checking it first avoids
      // loading an idle session's transcript just to read one flag.
      busy: !!s.providerSession && getSessionState(s.id).isStreaming,
    })),
    Date.now(),
  );
  if (!expired.length) return;
  for (const id of expired) {
    const s = sessions.get(id)!;
    s.status = 'archived';
    s.updatedAt = Date.now();
  }
  saveSessions();
  broadcastSessionList();
  log(`[disposables] Archived ${expired.length} expired disposable session(s)`);
}
setInterval(sweepDisposables, 5 * 60_000);
setTimeout(sweepDisposables, 10_000);

/** Close the provider of every session idle for an hour. The session stays
 *  open as `stopped`; the sidebar shows it off, and selecting it or sending a
 *  message resumes the conversation. Terminals and the chat socket are left
 *  alone — the user may still be reading the transcript. */
async function shutdownIdleSessions() {
  const idle = idleSessions(
    [...sessions.values()].map(s => ({
      id: s.id,
      running: !!s.providerSession,
      busy: !!s.providerSession && getSessionState(s.id).isStreaming,
      lastActivityAt: getLastActivityAt(s.id) ?? s.updatedAt,
    })),
    Date.now(),
  );
  if (!idle.length) return;
  for (const id of idle) {
    const s = sessions.get(id);
    if (!s?.providerSession) continue;
    const provider = s.providerSession;
    const gen = s.providerSessionGen;
    s.providerSession = null;
    try { await provider.close(); } catch {}
    // A message that arrived during close() already restarted it.
    if (s.providerSessionGen !== gen) continue;
    clearPendingDecisionsForSession(id, 'Session stopped after 1 h idle');
    s.ready = false;
    s.runtimeStatus = 'stopped';
    broadcastToSession(id, { type: 'status', sessionId: id, status: 'disconnected' });
    log(`[${id.slice(0, 8)}] Session stopped after 1 h idle`);
  }
  saveSessions();
  broadcastSessionList();
}
setInterval(() => { shutdownIdleSessions().catch(err => log(`[idle-shutdown] ${err}`)); }, 60_000);

const IMG_MIME_EXT: Record<string, string> = {
  'image/png': 'png', 'image/jpeg': 'jpg', 'image/gif': 'gif', 'image/webp': 'webp', 'image/svg+xml': 'svg',
};

/**
 * File images attached to a chat message under the session's browsable
 * resources so they surface in the Resources panel. Best-effort — a storage
 * failure must never break message delivery.
 */
function fileImagesAsResources(sessionId: string, images?: { media_type: string; data: string }[]): void {
  if (!images?.length) return;
  const stamp = Date.now();
  images.forEach((img, i) => {
    const ext = IMG_MIME_EXT[img.media_type] || 'png';
    try {
      saveResource(sessionId, { data: img.data, name: `image-${stamp}-${i + 1}.${ext}`, kind: 'image', mime: img.media_type });
    } catch (e) {
      log(`fileImagesAsResources: ${e instanceof Error ? e.message : String(e)}`);
    }
  });
}

/**
 * Send a user message to a session — shared between the frontend WebSocket
 * (`send_message`), the HTTP endpoint (`POST /sessions/:id/messages`), and
 * any MCP tools that drive a session. Auto-starts the provider if the
 * session is idle, echoes the message to the session's chat log, flips the
 * streaming flag, and forwards to the provider.
 */
/**
 * The user's text as the provider should read it: prefixed by the viewer
 * briefing when the watcher moved, and by where this message came from when
 * that changed (network/message-origin.ts). Both are null in the common case.
 */
function withContextNotices(sessionId: string, text: string, origin: MessageOrigin | null): string {
  const notices = [
    viewerLocationReminder(sessionId),
    origin ? messageOriginReminder(sessionId, origin) : null,
    // Checklist guard reminders and the user's checklist edits; consumed here.
    takeChecklistNotices(sessionId),
    // The user's notebook edits since the agent's last turn; consumed here.
    takeNotebookNotices(sessionId),
  ].filter((notice): notice is string => notice !== null);
  return notices.length ? `${notices.join('\n\n')}\n\n${text}` : text;
}

async function sendMessageToSession(
  sessionId: string,
  text: string,
  images?: { media_type: string; data: string }[],
  opts: { id?: string; bargeIn?: boolean; source?: ChatMessage['source']; origin?: MessageOrigin } = {},
): Promise<{ ok: boolean; error?: string }> {
  const session = sessions.get(sessionId);
  if (!session) return { ok: false, error: 'Session not found' };
  grantAttachedPaths(session, text);
  if (opts.bargeIn) await bargeIn(sessionId);

  if (!session.providerSession) {
    log(`[${session.id.slice(0, 8)}] Auto-starting provider on sendMessage (session was stopped/idle)`);
    startProviderSession(session, server.port, session.claudeSessionId ?? null);
    saveSessions();
  }
  if (!session.providerSession) {
    return { ok: false, error: 'Provider failed to start' };
  }
  session.replayDone = true;

  // Only a person typing carries an origin; resumes and agent dispatch do not,
  // and get no viewer/origin notices. They still get the checklist ones
  // (session/checklist-store.ts): the guard applies to every turn.
  const checklistNotice = opts.origin ? null : [takeChecklistNotices(sessionId), takeNotebookNotices(sessionId)].filter(Boolean).join('\n\n') || null;
  const outgoing = opts.origin
    ? withContextNotices(sessionId, text, opts.origin)
    : checklistNotice ? `${checklistNotice}\n\n${text}` : text;
  const meta = (opts.source || opts.origin)
    ? { ...(opts.source ? { source: opts.source } : {}), ...(opts.origin ? { origin: opts.origin } : {}) }
    : undefined;
  try {
    // ProviderSessionBase owns the turn queue: if idle it invokes
    // bridge.onMessageStart (persisting + broadcasting the user message and
    // flipping streaming on) and dispatches immediately; if busy it queues the
    // message and broadcasts `queue_updated` until the current turn completes.
    await session.providerSession.sendUserMessage({
      id: opts.id,
      text: outgoing,
      displayText: text,
      images,
      meta,
    });
    return { ok: true };
  } catch (err) {
    log(`[${sessionId.slice(0, 8)}] sendUserMessage failed: ${err}`);
    return { ok: false, error: String(err) };
  }
}

// Provider runtime events are handled by `provider/bridge.ts`. No raw Claude
// CLI messages are parsed here — the SDK runs in-process and emits structured
// events that the bridge translates into state updates + WebSocket broadcasts.

// Wire bridge dependencies (used by provider/lifecycle.ts at spawn time)
setBridgeDeps({
  broadcastToSession,
  sendBrowserRequest,
  broadcastSessionList,
  onUserMessageStart: (sessionId, msg) => fileImagesAsResources(sessionId, msg.images),
  onTurnComplete: (sessionId, info) => {
    completeAutomationRun(sessionId, info);
    speakTurnResult(sessionId, info.resultText);
    onChecklistTurnEnd(sessionId, info);
  },
  onError: (sessionId, error) => failAutomationRun(sessionId, error.message),
  onExit: (sessionId, code) => failAutomationRun(sessionId, `Provider exited with code ${code}`),
});
setVoiceDeps({
  sendMessageToSession: (sessionId, text) => sendMessageToSession(sessionId, text),
  interruptSession,
  broadcastToSession,
});

// Requirements run server-side; the runner needs a way to talk to the browser
// previews (for visual checks) and to repaint the panel.
configureRequirementsRunner({
  broadcastToSession,
  sendBrowserRequest,
  listBrowserPreviews: (sessionId) => listBrowserPreviews(sessionId).map(entry => entry.name),
});

// Let the terminals module push lifecycle events (terminal_created /
// terminal_removed / terminal_data / …) to subscribed frontend clients.
setTerminalBroadcaster(broadcastToSession);
// The session notebook pushes every change (agent or user) to the session's viewers.
setNotebookBroadcaster(broadcastToSession);

/** Sideloaded plugins from `~/.codiby/plugins/<id>/`. Empty dir ⇒ no-op. */
await pluginHost.loadPlugins({
  broadcastToAllFrontends(msg) {
    const data = JSON.stringify(msg);
    for (const ws of frontendClients) {
      try { ws.send(data); } catch {}
    }
  },
});

// ---------------------------------------------------------------------------
// Frontend WS message handler
// ---------------------------------------------------------------------------

/**
 * Stop the session's current turn — the chat's Stop button, and voice mode
 * when the user calls off what the session is doing (integrations/voice.ts).
 */
const interruptsInFlight = new Map<string, Promise<void>>();

function interruptSession(sessionId: string, opts?: { clearQueue?: boolean }): Promise<void> {
  const running = interruptsInFlight.get(sessionId);
  if (running) return running;
  const p = interruptSessionNow(sessionId, opts).finally(() => {
    if (interruptsInFlight.get(sessionId) === p) interruptsInFlight.delete(sessionId);
  });
  interruptsInFlight.set(sessionId, p);
  return p;
}

/**
 * A user message sent mid-turn stops the agent so it reads the message right
 * away (preference `interruptOnSend`, on by default — the same toggle the
 * desktop's barge-in uses). Without this the provider only queues the prompt,
 * and the agent keeps working until its turn ends on its own.
 *
 * Also waits out an interrupt already in flight (the desktop sends `interrupt`
 * then `send_message` back-to-back): echoing the new message while the old
 * turn is still being torn down would let its late `interrupted` status land
 * after this turn's `streaming`, and clients would show the session as idle.
 */
async function bargeIn(sessionId: string, interruptOverride?: boolean): Promise<void> {
  const running = interruptsInFlight.get(sessionId);
  if (running) { await running; return; }
  const shouldInterrupt = interruptOverride ?? (loadPreferences().interruptOnSend !== false);
  if (!shouldInterrupt) return;
  const session = sessions.get(sessionId);
  if (!session?.providerSession || !getSessionState(sessionId).isStreaming) return;
  log(`[${sessionId.slice(0, 8)}] Barge-in: interrupting the running turn for a new user message`);
  await interruptSession(sessionId, { clearQueue: true });
}

async function interruptSessionNow(sessionId: string, opts?: { clearQueue?: boolean }): Promise<void> {
  const session = sessions.get(sessionId);
  if (!session) return;
  const clearQueue = !!opts?.clearQueue;
  clearPendingDecisionsForSession(sessionId, 'Interrupted by user');
  const stateAtStop = getSessionState(sessionId);
  const preserved: ChatMessage[] = [];
  if (stateAtStop.partialThinking?.trim()) {
    preserved.push({ id: randomUUID(), role: 'assistant', content: stateAtStop.partialThinking, timestamp: Date.now(), isThinking: true });
  }
  if (stateAtStop.partialText?.trim()) {
    preserved.push({ id: randomUUID(), role: 'assistant', content: stateAtStop.partialText, timestamp: Date.now() });
  }
  for (const m of preserved) {
    if (addMessage(sessionId, m)) broadcastToSession(sessionId, { type: 'message', sessionId, message: m });
  }
  const dropLocalQueue = clearQueue || !session.providerSession;
  const hadQueued = stateAtStop.queuedMessages.length > 0;
  updateSessionState(sessionId, s => ({
    ...s,
    isStreaming: false,
    partialText: '',
    partialThinking: '',
    ...(dropLocalQueue ? { queuedMessages: [] } : {}),
    wasInterrupted: true,
  }));
  if (dropLocalQueue && hadQueued) {
    broadcastToSession(sessionId, { type: 'queue_updated', sessionId, queue: [] });
  }
  broadcastToSession(sessionId, { type: 'partial_thinking', sessionId, text: '' });
  broadcastToSession(sessionId, { type: 'partial_text', sessionId, text: '' });

  let healed = false;
  const healTools = () => {
    if (healed) return;
    healed = true;
    const synthetic = healOrphanedToolUses(sessionId, 'Interrupted by user.');
    for (const msg of synthetic) {
      broadcastToSession(sessionId, { type: 'message', sessionId, message: msg });
    }
  };

  let continuedWithQueue = false;
  if (session.providerSession) {
    try {
      await session.providerSession.interrupt({
        clearQueue,
        beforeDrain: () => {
          continuedWithQueue = true;
          healTools();
        },
      });
    } catch (err) {
      log(`[${sessionId.slice(0, 8)}] interrupt failed: ${err}`);
    }
  }
  healTools();
  if (!continuedWithQueue) {
    broadcastToSession(sessionId, { type: 'status', sessionId, status: 'interrupted' });
  }
}

async function handleFrontendMessage(ws: any, rawMessage: string | ArrayBuffer) {
  const text = typeof rawMessage === 'string' ? rawMessage : new TextDecoder().decode(rawMessage as ArrayBuffer);
  let msg: any;
  try {
    msg = JSON.parse(text);
  } catch {
    return;
  }

  const { type } = msg as { type: string };

  if (type === 'client_capabilities') {
    const viaHub = Boolean((ws.data as { viaHub?: boolean }).viaHub);
    if (!viaHub) {
      if (msg.browserCdp === true) browserCdpClients.add(ws);
      else browserCdpClients.delete(ws);
    }
    if (msg.remoteForward === true) remoteForwardClients.add(ws);
    else remoteForwardClients.delete(ws);
    return;
  }

  // ---- remote_forward_response (from desktop frontend) ---------------------
  // Reply to a `remote_forward_request` issued by `ui_forward_port`. The hop
  // back from viewer → Electron main → `ssh -L`. See network/viewer-forward.
  if (type === 'remote_forward_response') {
    handleViewerForwardResponse(msg as { requestId?: string; localPort?: number; unsupported?: boolean; error?: string });
    return;
  }

  // ---- get_sessions --------------------------------------------------------
  if (type === 'get_sessions') {
    ws.send(sessionListMessage(ws));
    return;
  }

  // ---- get_session_state ---------------------------------------------------
  if (type === 'get_session_state') {
    const { sessionId } = msg as { sessionId: string };
    if (!sessionId) return;
    const state = getStateForClient(sessionId);
    ws.send(JSON.stringify({ type: 'session_state', sessionId, state }));
    return;
  }

  // ---- subscribe -----------------------------------------------------------
  if (type === 'subscribe') {
    // `state: false` asks for a lite snapshot: everything but the message
    // history, which the client fetches with `get_session_state` once the tab
    // is opened. Histories run to megabytes, and a remote client subscribing to
    // every open tab at once would otherwise queue all of them down one tunnel.
    const { sessionId, state: wantState } = msg as { sessionId: string; state?: boolean };
    if (!sessionId) return;
    let subs = subscriptions.get(ws);
    if (!subs) { subs = new Set(); subscriptions.set(ws, subs); }
    subs.add(sessionId);

    // Status first: it's tiny, and it's what the sidebar dot waits on.
    const session = sessions.get(sessionId);
    if (session) {
      // A fresh session has no provider by design and takes a message as is,
      // so it reads as ready rather than offline.
      const status = session.ready || isFreshSession(session) ? 'connected' : session.runtimeStatus === 'starting' ? 'starting' : 'disconnected';
      ws.send(JSON.stringify({ type: 'status', sessionId, status }));
    }

    const state = getStateForClient(sessionId);
    ws.send(JSON.stringify({
      type: 'session_state', sessionId,
      state: wantState === false ? { ...state, messages: [], partialText: '', partialThinking: '', lite: true } : state,
    }));
    // The floating bubble voice mode spawns subscribes a beat after voice
    // started; without this it would miss the state it came up to show.
    const voice = voiceStateOf(sessionId);
    if (voice !== 'off') ws.send(JSON.stringify({ type: 'voice_state', sessionId, state: voice }));
    return;
  }

  // ---- unsubscribe ---------------------------------------------------------
  if (type === 'unsubscribe') {
    const { sessionId } = msg as { sessionId: string };
    if (!sessionId) return;
    subscriptions.get(ws)?.delete(sessionId);
    return;
  }

  // ---- active_tab_change ---------------------------------------------------
  // Focusing a tab never spawns its provider: a stopped session starts when a
  // message is sent (`send_message` auto-starts it) or when the user starts
  // typing (the client resumes it to have it warm). Focus only fills the `/`
  // picker when nothing has reported commands yet.
  // Frontend tells us which tab is in focus. Boots the session's provider on
  // demand so we don't resume 20 Claude processes at once when the app first
  // connects — the persisted list is shown immediately, but each provider is
  // only spawned (and a `claude --resume` is only issued) when the user
  // actually opens that tab. Already-running providers are a no-op.
  if (type === 'active_tab_change') {
    const { sessionId } = msg as { sessionId: string };
    if (!sessionId) return;
    const session = sessions.get(sessionId);
    if (!session) return;
    if (session.providerSession) return;
    primeSlashCommands(session);
    return;
  }

  // ---- send_message --------------------------------------------------------
  if (type === 'send_message') {
    const {
      sessionId,
      id: msgId,
      text: msgText = '',
      images,
      interrupt: msgInterrupt,
      client,
    } = msg as {
      sessionId: string;
      id?: string;
      text: string;
      images?: { media_type: string; data: string }[];
      interrupt?: boolean;
      client?: { kind?: unknown; device?: unknown; transport?: unknown };
    };
    if (!sessionId || (!msgText && !images?.length)) return;
    const wsOrigin = clientOrigin(ws);
    const origin: MessageOrigin | null = wsOrigin
      ? buildMessageOrigin(wsOrigin, { client: client?.kind, device: client?.device, transport: client?.transport })
      : null;

    const session = sessions.get(sessionId);
    if (!session) return;
    // Files the user attached are readable the moment the message lands.
    grantAttachedPaths(session, msgText);
    // A message typed mid-turn stops the agent when barge-in is enabled, or
    // queues inside ProviderSessionBase when queue mode is active.
    await bargeIn(sessionId, typeof msgInterrupt === 'boolean' ? msgInterrupt : undefined);
    // Auto-start the provider if the session is idle (e.g. after a stop, SDK
    // exit, or pre-resume race). Messages would otherwise be silently dropped.
    if (!session.providerSession) {
      log(`[${session.id.slice(0, 8)}] Auto-starting provider on send_message (session was stopped/idle)`);
      startProviderSession(session, server.port, session.claudeSessionId ?? null);
      saveSessions();
    }
    if (!session.providerSession) {
      log(`[${session.id.slice(0, 8)}] Auto-start failed — dropping message`);
      return;
    }
    session.replayDone = true;

    // Intercept /model command — switch model via provider session.
    const modelMatch = msgText.match(/^\/model(?:\s+(.+))?$/);
    if (modelMatch) {
      const userMsg: ChatMessage = {
        id: msgId || randomUUID(),
        role: 'user',
        content: msgText,
        timestamp: Date.now(),
        images,
        ...(origin ? { origin } : {}),
      };
      if (addMessage(sessionId, userMsg)) {
        broadcastToSession(sessionId, { type: 'message', sessionId, message: userMsg });
      }
      const finishIntercept = (confirmText: string) => {
        const reply: ChatMessage = {
          id: randomUUID(),
          role: 'system',
          content: confirmText,
          timestamp: Date.now(),
        };
        if (addMessage(sessionId, reply)) {
          broadcastToSession(sessionId, { type: 'message', sessionId, message: reply });
        }
        updateSessionState(sessionId, s => ({ ...s, isStreaming: false, partialText: '' }));
        broadcastToSession(sessionId, { type: 'status', sessionId, status: 'turn_complete' });
      };

      const arg = (modelMatch[1] || '').trim();
      if (!arg) {
        const current = session.model || 'default';
        finishIntercept(`Current model: ${current}\nUsage: /model <opus|sonnet|haiku|claude-opus-4-7|default>`);
        return;
      }
      const newModel = arg.toLowerCase() === 'default' ? null : arg;
      session.model = newModel;
      saveSessions();
      broadcastSessionList();

      let confirmText = `Model preference saved: ${newModel ?? 'default'}`;
      try {
        await session.providerSession!.setModel(effectiveModel(session));
        confirmText = `Model set to: ${newModel ?? `default (${effectiveModel(session) ?? 'provider default'})`}`;
      } catch (err) {
        confirmText = `Failed to switch model: ${err}`;
      }
      finishIntercept(confirmText);
      return;
    }

    // The provider's system prompt is fixed at spawn, so a user who opened
    // this session from another machine after it started would otherwise never
    // learn that `localhost` URLs are useless to them. Fires only when the
    // viewer actually moved since the last briefing.
    const outgoingText = withContextNotices(sessionId, msgText, origin);

    try {
      await session.providerSession!.sendUserMessage({
        id: msgId,
        text: outgoingText,
        displayText: msgText,
        images,
        meta: origin ? { origin } : undefined,
      });
    } catch (err) {
      log(`[${sessionId.slice(0, 8)}] sendUserMessage failed: ${err}`);
    }
    return;
  }

  // ---- task_stop / task_background (Agents panel) --------------------------
  // Controls for the SDK's background tasks: stop one sub-agent, or move a
  // foreground one to the background so the main turn carries on.
  if (type === 'task_stop' || type === 'task_background') {
    const { sessionId, taskId, toolUseId } = msg as { sessionId?: string; taskId?: string; toolUseId?: string };
    const provider = sessionId ? sessions.get(sessionId)?.providerSession : null;
    if (!provider) return;
    try {
      if (type === 'task_stop' && taskId) await provider.stopTask?.(taskId);
      if (type === 'task_background') await provider.backgroundTask?.(toolUseId || undefined);
    } catch (err) {
      log(`[${sessionId!.slice(0, 8)}] ${type} failed: ${err instanceof Error ? err.message : err}`);
    }
    return;
  }

  // ---- permission_response -------------------------------------------------
  if (type === 'permission_response') {
    const { sessionId, requestId, allow, updatedInput } = msg as {
      sessionId: string;
      requestId: string;
      allow: boolean;
      updatedInput?: Record<string, unknown>;
    };
    if (!sessionId || !requestId) return;
    const session = sessions.get(sessionId);
    if (!session) return;

    resolvePermissionDecision(
      requestId,
      allow
        ? { allow: true, updatedInput: updatedInput || {} }
        : { allow: false, interrupt: true },
      'app',
    );

    // When user denies a tool, also interrupt so the model stops retrying.
    if (!allow && session.providerSession) {
      try { await session.providerSession.interrupt({ clearQueue: true }); } catch {}
    }

    // AskUserQuestion doesn't produce a normal tool_result from the SDK — the
    // answer lives only in the permission updatedInput. Persist it as a
    // synthetic tool_result so reloads can show which option was selected.
    // Works for both live (permRequest still set) and stale (permission lost
    // but tool_use still in history) cases.
    if (
      allow &&
      updatedInput &&
      updatedInput.answers &&
      typeof updatedInput.answers === 'object'
    ) {
      const state = getSessionState(sessionId);
      const isAsk =
        state.permRequest?.toolName === 'AskUserQuestion' ||
        state.messages.some(m => m.id === requestId && m.toolName === 'AskUserQuestion');
      if (isAsk) {
        const already = state.messages.some(m => m.isToolResult && m.toolUseId === requestId);
        if (!already) {
          const resultMsg: ChatMessage = {
            id: randomUUID(),
            role: 'assistant',
            content: JSON.stringify({ answers: updatedInput.answers }),
            timestamp: Date.now(),
            isToolResult: true,
            toolUseId: requestId,
          };
          if (addMessage(sessionId, resultMsg)) {
            broadcastToSession(sessionId, { type: 'message', sessionId, message: resultMsg });
          }
        }
      }
    }

    // Handle ExitPlanMode approval — transition out of plan mode
    if (allow) {
      const state = getSessionState(sessionId);
      if (state.permRequest?.toolName === 'ExitPlanMode' && session.permissionMode === 'plan') {
        session.permissionMode = 'acceptEdits';
        saveSessions();
        broadcastSessionList();
        if (session.providerSession) {
          try { await session.providerSession.setPermissionMode('acceptEdits'); } catch {}
        }
        log(`[${session.id.slice(0, 8)}] ExitPlanMode approved — switched to acceptEdits`);
      }
    }

    // Clear permission request from state and notify ALL subscribed clients
    // (including the one that responded — its own UI may have already cleared
    // optimistically; for any other connected client this is the only signal).
    updateSessionState(sessionId, s => ({ ...s, permRequest: null }));
    broadcastToSession(sessionId, { type: 'permission_cancelled', sessionId, requestId });

    // Update the original Telegram alert (if any) in place so the message
    // becomes "✅ Approved" / "❌ Denied" instead of staying as a stale
    // "🔔 Permission needed" record.
    notifyPermissionResolved(requestId, { allow });
    return;
  }

  // ---- browser_response (from desktop frontend) ----------------------------
  // Reply to a `browser_request` issued by an SDK browser_* tool. The CDP
  // round-trip is bridge → frontend → Electron main → CDP; this is the
  // last hop back. Non-desktop viewers never send these — `cdpRequest`
  // times out and the tool reports failure.
  if (type === 'browser_response') {
    handleBrowserResponse(msg as { requestId?: string; result?: unknown; error?: string });
    return;
  }

  // ---- interrupt -----------------------------------------------------------
  if (type === 'interrupt') {
    const { sessionId } = msg as { sessionId: string };
    if (!sessionId) return;
    await interruptSession(sessionId);
    return;
  }

  // ---- cancel_queued_message -----------------------------------------------
  if (type === 'cancel_queued_message') {
    const { sessionId, messageId } = msg as { sessionId?: string; messageId?: string };
    if (!sessionId || !messageId) return;
    const session = sessions.get(sessionId);
    session?.providerSession?.cancelQueuedMessage?.(messageId);
    return;
  }

  // ---- terminal_attach -----------------------------------------------------
  // Re-attach a viewer to a live PTY (tab switch / bubble remount / reload).
  // Terminals are CREATED over REST (`POST /sessions/:id/terminals`), so this
  // never spawns — it only replays the authoritative buffer + resizes.
  if (type === 'terminal_attach') {
    const { sessionId, procId, cols, rows } = msg as { sessionId: string; procId: string; cols?: number; rows?: number };
    if (!sessionId || !procId) return;
    const attached = attachTerminal(sessionId, procId, Number(cols) || 120, Number(rows) || 30);
    if (!attached) {
      // The PTY is gone (exited / GC'd). Tell the viewer to render as exited
      // so it stops waiting for a replay that will never come.
      broadcastToSession(sessionId, { type: 'terminal_exit', sessionId, procId, code: -1 });
    }
    return;
  }

  // ---- terminal_input ------------------------------------------------------
  // Write raw keystrokes (already encoded by xterm) to an interactive PTY.
  if (type === 'terminal_input') {
    const { procId, data } = msg as { procId: string; data: string };
    if (!procId || typeof data !== 'string') return;
    const tp = trackedProcesses.get(procId);
    if (!tp || tp.kind !== 'pty' || tp.exitCode !== null) return;
    tp.pty?.write(data);
    return;
  }

  // ---- terminal_resize -----------------------------------------------------
  if (type === 'terminal_resize') {
    const { procId, cols, rows } = msg as { procId: string; cols: number; rows: number };
    if (!procId || !Number.isFinite(cols) || !Number.isFinite(rows)) return;
    const tp = trackedProcesses.get(procId);
    if (!tp || tp.kind !== 'pty' || tp.exitCode !== null) return;
    tp.cols = cols; tp.rows = rows;
    tp.pty?.resize(cols, rows);
    return;
  }

  // Terminal lifecycle (create / kill) is handled over REST — see the
  // `/sessions/:id/terminals` CRUD routes below. The WS carries live I/O only.

  // ---- update_ui_state -----------------------------------------------------
  if (type === 'update_ui_state') {
    const { sessionId, state } = msg as { sessionId: string; state: Record<string, unknown> };
    if (!sessionId || !state) return;
    updateUIState(sessionId, state);
    return;
  }

  // ---- set_model -----------------------------------------------------------
  if (type === 'set_model') {
    const { sessionId, model } = msg as { sessionId: string; model: string };
    if (!sessionId) return;
    const session = sessions.get(sessionId);
    if (!session) return;
    session.model = model || null;
    saveSessions();
    if (session.providerSession) {
      try { await session.providerSession.setModel(effectiveModel(session)); } catch {}
    }
    const fallback = effectiveModel(session);
    const modelChangedMessage: ChatMessage = {
      id: randomUUID(),
      role: 'system',
      content: `Modelo cambiado a ${session.model ?? (fallback ? `default (${fallback})` : 'default')}`,
      timestamp: Date.now(),
    };
    if (addMessage(sessionId, modelChangedMessage)) {
      broadcastToSession(sessionId, { type: 'message', sessionId, message: modelChangedMessage });
    }
    // Notify all subscribed clients
    broadcastToSession(sessionId, {
      type: 'session_state',
      sessionId,
      state: getStateForClient(sessionId),
    });
    return;
  }

  // ---- set_effort ----------------------------------------------------------
  // Reasoning effort is a spawn-time SDK option (the Agent SDK's Query has no
  // setEffort control request, unlike setModel), so applying a change to a
  // live session means respawning the provider with the resume token — same
  // path as a manual restart, history preserved.
  if (type === 'set_effort') {
    const { sessionId, effort } = msg as { sessionId: string; effort: string };
    if (!sessionId) return;
    const session = sessions.get(sessionId);
    if (!session) return;
    const EFFORT_LEVELS = session.provider === 'codex'
      ? (await getCodexInfo()).models.flatMap(model => model.efforts)
      : ['low', 'medium', 'high', 'xhigh', 'max'];
    const next = effort && EFFORT_LEVELS.includes(effort) ? effort : null;
    if (session.effort === next) return;
    session.effort = next;
    saveSessions();
    if (session.providerSession) {
      try { await session.providerSession.close(); } catch {}
      session.providerSession = null;
      clearPendingDecisionsForSession(sessionId, 'Effort changed — session restarting');
      if (session.claudeSessionId) {
        session.replayDone = false;
        startProviderSession(session, PORT, session.claudeSessionId);
      } else {
        session.replayDone = true;
        startProviderSession(session, PORT);
      }
    }
    const effortChangedMessage: ChatMessage = {
      id: randomUUID(),
      role: 'system',
      content: `Effort cambiado a ${session.effort ?? 'default'}`,
      timestamp: Date.now(),
    };
    if (addMessage(sessionId, effortChangedMessage)) {
      broadcastToSession(sessionId, { type: 'message', sessionId, message: effortChangedMessage });
    }
    broadcastSessionList();
    return;
  }

  // ---- set_permission_mode -------------------------------------------------
  if (type === 'set_permission_mode') {
    const { sessionId, mode } = msg as { sessionId: string; mode: string };
    if (!sessionId || !mode) return;
    const session = sessions.get(sessionId);
    if (!session) return;
    session.permissionMode = mode;
    saveSessions();
    if (session.providerSession) {
      try { await session.providerSession.setPermissionMode(mode as any); } catch {}
    }
    broadcastSessionList();
    return;
  }
}

// ---------------------------------------------------------------------------
// Mobile auth + static asset serving
// ---------------------------------------------------------------------------

// Don't cache the token in a module-level constant — it can be rotated via
// POST /mobile/pair/regenerate, and a captured copy would keep accepting the
// old value until process restart. `loadOrCreateMobileToken()` reads the
// in-memory cache that `regenerateMobileToken()` invalidates.
loadOrCreateMobileToken();

// ---------------------------------------------------------------------------
// HTTP + WebSocket server
// ---------------------------------------------------------------------------

// Auto-enable HTTPS when cert + key are present under ~/.codiby/tls/
const TLS = resolveTls();

// ===========================================================================
// HTTP routing (Hono).
//
// Every HTTP route and WebSocket upgrade lives in a router of its own under
// api/routes/ (one file per entity); this only assembles them, in the order
// they are evaluated:
//
//   1. request context (auth flags) and the CORS preflight
//   2. public routes: /health and the agent's routes (each agent route gates
//      itself: some are public webhooks)
//   3. `requireAuth`: localhost trust or the bearer token, for everything below
//   4. the API routers; stricter gates (`ownerOnly`, `loopbackOnly`,
//      `localUiOnly`, api/access.ts) sit on the routes that need them
//
// Routes use GET to read and POST for everything else (`POST /things` to
// create, `POST /things/:id/<action>` to change); the previous PUT/PATCH/DELETE
// paths still answer as deprecated aliases (api/router.ts `alias`).
//
// The gates and validators are tagged, so /docs/openapi.json is generated
// from these registrations (api/openapi.ts) with each route's docs
// (api/docs/, api/route-docs.ts).
// ===========================================================================
const app = withSchemas(new Hono<BridgeEnv>(), routeDocs);

/** What the routers need from this module. `server` is read at request time. */
const routeDeps = {
  port: () => server.port!,
  sessions,
  frontendClients,
  subscriptions,
  broadcastSessionList,
  broadcastToSession,
  broadcastFocusSession,
  broadcastRemoteList,
  broadcastPrLinks,
  broadcastKeybindings,
  buildFullSessionList,
  autoGroupLooseSessions,
  maybeAutoGroupSession,
  updatePreferences,
  applyDefaultModels,
  primeSlashCommands,
  sendMessageToSession,
};

// ── 1. Request context + CORS preflight ──────────────────────────────────────
app.use('*', requestContext);
// Always allowed; auth is checked on the actual request.
app.options('*', () => new Response(null, { status: 204, headers: corsHeaders }));

// ── 2. Public routes ─────────────────────────────────────────────────────────
app.route('/', createHealthRouter());
// Codiby Agent (packages/core/agent). Its webhook and OAuth routes are public
// and authenticate themselves; every other agent route carries its own gate.
app.route('/', createAgentApi());

// ── 3. Everything below needs the bridge's auth ──────────────────────────────
app.use('*', requireAuth);

// Log requests (skip noisy endpoints). Clients pass the bearer token as ?t=…;
// the log keeps the request, never the token.
const QUIET_PATHS = new Set(['/health', '/files/index', '/file-index', '/git/changes', '/git-modified']);
app.use('*', async (c, next) => {
  const url = new URL(c.req.url);
  if (!QUIET_PATHS.has(url.pathname)) {
    log(`${c.req.method} ${url.pathname}${url.search.replace(/([?&])t=[^&]*/g, '$1t=••••')}`);
  }
  await next();
});

// ── 4. API ───────────────────────────────────────────────────────────────────
for (const router of [
  createHostRouter(),
  // Before sessions: the old `GET /debug/:id` alias must not catch /debug/targets.
  createDebugRouter(),
  createSessionsRouter(routeDeps),
  createResourcesRouter(),
  createTerminalsRouter(),
  createPublishedPortsRouter(),
  createRequirementsRouter(),
  createNotebookRouter(),
  createBoardsRouter(),
  createAutomationsRouter(),
  createStatsRouter(),
  createFilesRouter(),
  createGitRouter(),
  createPrsRouter(routeDeps),
  createLspRouter(),
  createSettingsRouter(routeDeps),
  createSkillsRouter(),
  createMemoryRouter(),
  createMcpRouter(),
  createProvidersRouter(),
  createCommsRouter(),
  createVoiceRouter(),
  createRemotesRouter(routeDeps),
  createPeersRouter(),
  createTunnelsRouter(),
  createPluginsRouter(),
  createMobileRouter(routeDeps),
  createHubLinkRouter(),
  createWebSocketsRouter(),
]) {
  app.route('/', router);
}

// API docs: Swagger UI at /docs and the spec generated from this app.
app.route('/docs', createDocsApp(() => server.port!, () => app));

app.notFound(() => new Response('Not found', { status: 404 }));

// A handler that throws answers JSON, like the handlers' own errors: 400 when
// the body wasn't JSON, 500 otherwise.
app.onError((err, c) => {
  if (err instanceof SyntaxError) return Response.json({ error: 'Request body must be JSON' }, { status: 400, headers: corsHeaders });
  logError(`[http] ${c.req.method} ${c.req.path} failed: ${err instanceof Error ? err.stack || err.message : err}`);
  return Response.json({ error: err instanceof Error ? err.message : String(err) }, { status: 500, headers: corsHeaders });
});

// ---------------------------------------------------------------------------
// WebSocket handlers. Shared by Bun.serve and the hub link (link/client.ts),
// which replays a device's `/ws` through them with a socket adapter.
// ---------------------------------------------------------------------------
const websocketHandlers: WebSocketHandler<any> = {
  open(ws) {
    const { type, sessionId, procId } = ws.data as { type: string; sessionId?: string; procId?: string };

    // Multiplexed frontend WebSocket
    if (type === 'frontend') {
      frontendClients.add(ws);
      subscriptions.set(ws, new Set());
      const origin = (ws.data as { origin?: ClientOrigin }).origin;
      if (origin) registerClientOrigin(ws, origin);
      log(
        `[/ws] Frontend client connected from ${origin?.address || 'unknown'}` +
          `${origin?.remote ? ' (remote — sessions get the port-forward briefing)' : ''}` +
          ` (${frontendClients.size} total)`,
      );
      // Welcome message first so the client knows whether to auto-resume
      // every stopped session (service mode — sessions are already up) or
      // wait for `active_tab_change` to spawn lazily (app mode).
      // `viewerIsRemote` is the same socket-level fact that decides whether
      // the agent gets the port-forward briefing. The UI could guess from
      // `location.hostname`, but then the chip and the agent could disagree.
      ws.send(JSON.stringify({ type: 'welcome', spawnMode: SPAWN_MODE, viewerIsRemote: origin?.remote ?? false }));
      // Preferences must arrive before the sessions list — the client uses
      // tabOrder/tabGroups/etc to decide which tabs to
      // show, so receiving the session list first would race the prefs and
      // briefly render every persisted session as an open tab.
      ws.send(JSON.stringify({ type: 'preferences', preferences: loadPreferences() }));
      ws.send(sessionListMessage(ws));
      return;
    }

    // Legacy per-session browser WebSocket (kept for compatibility with the
    // older frontend socket; new clients use the multiplexed /ws endpoint).
    if (type === 'browser') {
      const session = sessions.get(sessionId!);
      if (!session) { ws.close(4001, 'Session not found'); return; }
      session.browserWs.add(ws);
      log(`[${sessionId!.slice(0, 8)}] Legacy browser WS connected (${session.browserWs.size} total)`);
      if (session.ready) {
        ws.send(JSON.stringify({ type: 'bridge', status: 'claude_connected' }) + '\n');
      }
      return;
    }

    if (type === 'voice') {
      openVoice(ws, sessionId!);
      return;
    }

    if (type === 'dictation') {
      openDictation(ws, (ws.data as { sampleRate: number }).sampleRate);
      return;
    }

    if (type === 'phone') {
      openPhone(ws);
      return;
    }

    if (type === 'tcp-tunnel') {
      openTcpTunnel(ws, (ws.data as { port: number }).port);
      return;
    }

    if (type === 'remote-shell') {
      const d = ws.data as { cwd?: string | null; cols?: number; rows?: number; cmd?: string | null; tty?: boolean };
      openRemoteShell(ws, d);
      return;
    }

    if (type === 'remote-xfer') {
      const d = ws.data as { canWrite?: () => boolean };
      openRemoteXfer(ws, { canWrite: d.canWrite ?? (() => true) });
      return;
    }

    // LSP WebSocket
    if (type === 'lsp') {
      const { sessionId: sid, languageId } = ws.data as any;
      const lsp = getOrCreateLsp(sid, languageId);
      if (!lsp) { ws.close(4002, 'No language server available'); return; }
      addLspClient(lsp, ws);
      log(`[LSP] Client connected session=${sid?.slice(0, 8)} lang=${languageId}`);
      return;
    }

    // CDP Debug WebSocket
    if (type === 'cdp') {
      const { connectionId } = ws.data as any;
      const conn = getConnection(connectionId);
      if (!conn) { ws.close(4003, 'Debug connection not found'); return; }
      addCdpClient(conn, ws);
      log(`[CDP] Client connected to ${connectionId}`);
      return;
    }

  },

  message(ws, message) {
    const { type, sessionId, procId } = ws.data as { type: string; sessionId?: string; procId?: string };

    if (type === 'voice') {
      voiceMessage(ws, message as string | Uint8Array);
      return;
    }

    if (type === 'dictation') {
      dictationMessage(ws, message as string | Uint8Array);
      return;
    }

    if (type === 'phone') {
      phoneMessage(ws, message as string | Uint8Array);
      return;
    }

    if (type === 'tcp-tunnel') {
      tcpTunnelMessage(ws, message as string | Uint8Array | ArrayBuffer);
      return;
    }

    if (type === 'remote-shell') {
      remoteShellMessage(ws, message as string | Uint8Array | ArrayBuffer);
      return;
    }

    if (type === 'remote-xfer') {
      remoteXferMessage(ws, message as string | Uint8Array | ArrayBuffer);
      return;
    }

    // CDP — forward message to debug target
    if (type === 'cdp') {
      const { connectionId } = ws.data as any;
      const conn = getConnection(connectionId);
      if (!conn) return;
      const data = typeof message === 'string' ? message : new TextDecoder().decode(message as ArrayBuffer);
      sendCdpMessage(conn, data);
      return;
    }

    // LSP — forward message to language server stdin
    if (type === 'lsp') {
      const { sessionId: sid, languageId } = ws.data as any;
      const lsp = getOrCreateLsp(sid, languageId);
      if (!lsp) return;
      try {
        const json = JSON.parse(typeof message === 'string' ? message : new TextDecoder().decode(message as ArrayBuffer));
        sendToLsp(lsp, json);
      } catch {}
      return;
    }

    // Multiplexed frontend WebSocket
    if (type === 'frontend') {
      handleFrontendMessage(ws, message as string | ArrayBuffer);
      return;
    }

    // Legacy per-session browser WebSocket — messages are ignored.
    // New clients use the multiplexed frontend socket; this endpoint remains
    // open only for older clients that expect a one-way event feed.
  },

  close(ws) {
    const { type, sessionId, procId } = ws.data as { type: string; sessionId?: string; procId?: string };

    if (type === 'frontend') {
      frontendClients.delete(ws);
      subscriptions.delete(ws);
      browserCdpClients.delete(ws);
      remoteForwardClients.delete(ws);
      forgetClientOrigin(ws);
      log(`[/ws] Frontend client disconnected (${frontendClients.size} remaining)`);
      return;
    }

    if (type === 'voice') {
      closeVoice(ws);
      return;
    }

    if (type === 'dictation') {
      closeDictation(ws);
      return;
    }

    if (type === 'phone') {
      closePhone(ws);
      return;
    }

    if (type === 'tcp-tunnel') {
      closeTcpTunnel(ws);
      return;
    }

    if (type === 'remote-shell') {
      closeRemoteShell(ws);
      return;
    }

    if (type === 'remote-xfer') {
      closeRemoteXfer(ws);
      return;
    }

    if (type === 'cdp') {
      const { connectionId } = ws.data as any;
      const conn = getConnection(connectionId);
      if (conn) removeCdpClient(conn, ws);
      log(`[CDP] Client disconnected from ${connectionId}`);
      return;
    }

    if (type === 'lsp') {
      const { sessionId: sid, languageId } = ws.data as any;
      const lsp = getOrCreateLsp(sid, languageId);
      if (lsp) removeLspClient(lsp, ws);
      log(`[LSP] Client disconnected session=${sid?.slice(0, 8)} lang=${languageId}`);
      return;
    }

    const session = sessions.get(sessionId!);
    if (!session) return;

    if (type === 'browser') {
      session.browserWs.delete(ws);
      log(`[${sessionId!.slice(0, 8)}] Legacy browser WS disconnected (${session.browserWs.size} remaining)`);
      return;
    }
  },
};

const server = Bun.serve({
  port: PORT,
  hostname: HOST,
  ...(TLS ? { tls: TLS } : {}),
  // Bun's default is 10s, and it counts a request that is waiting on a human
  // as idle. An MCP tool that blocks for approval (ExitPlanMode) got its
  // socket reaped ten seconds in, so the agent saw "socket connection closed
  // unexpectedly" and called the tool again — one plan, a queue of approval
  // cards. 255 is Bun's maximum; the tools also heartbeat while they wait
  // (see `keepAlive` in mcp.ts), so this is the backstop, not the mechanism.
  idleTimeout: 255,

  fetch(req, server) {
    return app.fetch(req, { server });
  },

  websocket: websocketHandlers,
});

setSessionsSource(() => buildFullSessionList());
// The hub's other hosts as remotes for the desktop app (phase 6).
onHubRemotesChange(() => broadcastRemoteList());
startHubRemotes();
// Link to the hub when config.json names one (docs/hub.md). The hub's
// requests run through this same app and WebSocket handlers, checked against
// the scopes of the routes registered above.
startHubMemory();
startHubLink({
  fetch: (req, env) => app.fetch(req, env),
  websocket: websocketHandlers,
  scopeOf: scopeLookup(app, routeDocs),
  hello: () => ({
    version: APP_VERSION,
    name: hostname(),
    providers: enabledProviders(listProviders()),
    ...(process.env.CODIBY_HUB_AGENT === '1' ? { agent: true } : {}),
    sessionsSummary: { total: sessions.size, running: [...sessions.values()].filter((s) => s.ready).length },
  }),
});

// ---------------------------------------------------------------------------
// Startup log
// ---------------------------------------------------------------------------

// Write port file for service discovery. Must match the path the desktop
// frontend reads via `electron/bridge_server.ts`:
//   - Explicit override: $CODIBY_CODE_PORT_FILE (used by the macOS LaunchAgent
//     and the Windows SCM wrapper).
//   - macOS:   ~/.codiby/server.port         (launchd)
//   - Windows: %PROGRAMDATA%\codiby\server.port (CodibyCodeBridge)
//   - Linux:   $XDG_CONFIG_HOME/codiby/port  (fallback ~/.config/codiby/port)
function resolvePortFile(): string {
  const override = process.env.CODIBY_CODE_PORT_FILE;
  if (override && override.trim()) return override.trim();

  if (process.platform === 'darwin') {
    return join(homedir(), '.codiby', 'server.port');
  }
  if (process.platform === 'win32') {
    const programData = process.env.PROGRAMDATA || 'C:\\ProgramData';
    return join(programData, 'codiby', 'server.port');
  }
  const base = process.env.XDG_CONFIG_HOME || join(homedir(), '.config');
  return join(base, 'codiby', 'port');
}

const PORT_FILE = resolvePortFile();
try {
  mkdirSync(dirname(PORT_FILE), { recursive: true });
  writeFileSync(PORT_FILE, String(server.port));
} catch {}
process.on('exit', () => { try { unlinkSync(PORT_FILE); } catch {} });
process.on('SIGINT', () => { flushNotebooks(); try { unlinkSync(PORT_FILE); } catch {}; process.exit(0); });
process.on('SIGTERM', () => { flushNotebooks(); try { unlinkSync(PORT_FILE); } catch {}; process.exit(0); });

// No secrets in these lines (see lib/startup-log.ts): the mobile token is masked.
for (const line of startupLogLines({
  scheme: TLS ? 'https' : 'http',
  port: server.port ?? PORT,
  host: HOST,
  tls: !!TLS,
  claudeBin: CLAUDE_BIN,
  cwd: CWD,
  spawnMode: SPAWN_MODE,
  lanIp: getLanIp(),
})) log(line);
console.log(`BRIDGE_SERVER_PORT:${server.port}`);
setMcpDeps({
  port: server.port,
  sendMessageToSession,
  broadcastSessionList,
  broadcastToSession,
  sendBrowserRequest,
  updatePreferences,
  loadPreferences,
  maybeAutoGroupSession,
  sendForwardRequest,
  async setSessionPermissionMode(sessionId, mode) {
    const session = sessions.get(sessionId);
    if (!session) return false;
    session.permissionMode = mode;
    saveSessions();
    if (session.providerSession) {
      try { await session.providerSession.setPermissionMode(mode); } catch {}
    }
    broadcastSessionList();
    return true;
  },
});
// interruptSession: a targeted run (one aimed at an existing session such as
// the agent's) is timed out or cancelled by stopping its turn, not the session.
configureAutomationRunner({ port: server.port!, sendMessage: sendMessageToSession, broadcastSessionList, interruptSession });
startAutomationScheduler();
// Project replication between paired bridges.
setProjectSyncStore(loadPreferences, (p) => { savePreferences(p); broadcastPreferences(p); });
startProjectSync();
// The bridge owns the window's SSH tunnels: drop control sockets a previous
// run left behind, or the next master can't bind its socket.
cleanupStaleControlSockets();
void startAgent({
  port: server.port!,
  sendMessage: (sessionId, text, images, opts) => sendMessageToSession(sessionId, text, images, { source: opts?.source }),
  interruptSession,
  broadcastToSession,
  broadcastSessionList,
}).catch(err => logError(`[agent] start failed: ${err instanceof Error ? err.stack || err.message : err}`));

/** Never talked to and not running: its provider waits for the first message. */
function isFreshSession(session: Session): boolean {
  return !session.providerSession && !session.claudeSessionId && getSessionState(session.id).messages.length === 0;
}

/** Fill a provider-less session's `/` picker from a short-lived probe (Claude
 *  only). Its own provider reports the real list once it runs. */
function primeSlashCommands(session: Session): void {
  if ((session.provider || DEFAULT_PROVIDER) !== 'claude') return;
  claudeSlashCommands(session.cwd).then(commands => {
    if (session.providerSession || !sessions.has(session.id)) return;
    const prev = getSessionState(session.id).initInfo;
    if (prev?.slashCommands?.length) return;
    const initInfo = prev
      ? { ...prev, slashCommands: commands }
      : { tools: [], cwd: session.cwd, version: '', slashCommands: commands, model: session.model || '', permissionMode: session.permissionMode || 'default' };
    updateSessionState(session.id, st => ({ ...st, initInfo }));
    broadcastToSession(session.id, { type: 'init_info', sessionId: session.id, info: initInfo });
  }).catch(err => log(`[slash-probe] ${session.id.slice(0, 8)}: ${err instanceof Error ? err.message : err}`));
}

// Lazy spawn: sessions are persisted and shown in the UI immediately, but each
// provider is only booted (and `claude --resume` is only issued) when the user
// activates the tab via `active_tab_change`, or when a message arrives via
// `send_message`/Telegram/MCP. No bulk boot at startup — keeps Claude's auth
// backend from rate-limiting 20 simultaneous handshakes and avoids spawning
// processes the user may never open.
