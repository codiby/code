/**
 * Bridge server entry point.
 *
 * Run as HTTP server (default): bun run server/index.ts
 * Run as MCP server (stdio):    bun run server/index.ts --mcp
 */

import { readFileSync, writeFileSync, unlinkSync, mkdirSync, existsSync, statSync } from 'fs';
import { dirname, join, extname } from 'path';
import { homedir } from 'os';
import { randomUUID } from 'crypto';

import { PORT, HOST, CLAUDE_BIN, corsHeaders, CWD, CODIBY_DIR, loadOrCreateMobileToken, getLanIp, resolveTls } from './config/config';
import { handleMobilePair, handleMobilePairRegenerate, handleMobileNotifyTest } from './handlers/mobile';
import { notifyPermissionResolved } from './integrations/notify';
import { log, logError, registerGlobalErrorHandlers } from './lib/logger';
import { startupLogLines } from './lib/startup-log';
import { sessions, loadSessions, saveSessions, sessionToJSON, setStatusBroadcaster } from './session/sessions';
import { grantAttachedPaths } from './session/granted-paths';
import { loadRemotes, getRemote } from './network/remotes';
import { migrateToCodiby } from './lib/migrate-to-codiby';
import {
  handleListRemotes,
  handleAddRemote,
  handleUpdateRemote,
  handleRemoveRemote,
  handleTestRemote,
  handleListWslDistros,
  handleInstallWsl,
} from './handlers/remotes';
import { remoteTunnelsApi } from './handlers/remote-tunnels';
import { cleanupStaleControlSockets } from './network/ssh-tunnel';
// Remote traffic is no longer proxied by bun — the renderer connects directly
// to each remote's tunnelled bridge (Electron main owns the SSH tunnels), so
// the former gateway/ssh-tunnel imports are gone.
import { isRemoteGroupId } from './network/remote-groups-cache';
import {
  bindSubscriptionMap,
  clientOrigin,
  describeClientOrigin,
  forgetClientOrigin,
  registerClientOrigin,
} from './network/client-origin';
import type { ClientOrigin } from './network/client-origin';
import { OWNER_VERIFICATION_ERROR, callerInput, isLocalUiRequest, isLocalhostRequest as isLocalhostCaller, isOwnerVerifiedRequest, isProxiedRequest, presentsToken } from './network/local-trust';
import { viewerLocationReminder } from './network/remote-viewer';
import { buildMessageOrigin, messageOriginFromRequest, messageOriginReminder, type MessageOrigin } from './network/message-origin';
import { setPortForwardListener } from './network/port-forward';
import {
  handleAddPublishedPort,
  handleListPublishedPorts,
  handleRemovePublishedPort,
  publishedPortsFor,
} from './handlers/published-ports';
import { handleCreateSession, handleBranchSession, handleResumeSession, handleRestartSession, handleSwitchProvider, handleRenameSession, handleStopSession, handleDeleteSession, handleClearSession } from './handlers/sessions';
import {
  handleCancelAutomationRun,
  handleCreateAutomation,
  handleDeleteAutomation,
  handleGetAutomation,
  handleGetAutomationRun,
  handleListAutomationRuns,
  handleListAutomations,
  handleAutomationWebhook,
  handleRunAutomation,
  handleUpdateAutomation,
} from './handlers/automations';
import {
  handleAddBoardSession,
  handleCreateBoard,
  handleCreateStatus,
  handleCreateTransition,
  handleDeleteBoard,
  handleDeleteStatus,
  handleDeleteTransition,
  handleGetBoard,
  handleGetSessionBoard,
  handleListBoards,
  handleMoveBoardSession,
  handleRemoveBoardSession,
  handleReorderStatuses,
  handleSetSessionStatus,
  handleUpdateBoard,
  handleUpdateStatus,
} from './handlers/boards';
import { linkInboxSession, listOpenInbox, getInboxItem, markInboxDone, markInboxRead, pruneInbox, setInboxBroadcaster } from './inbox/store';
import { configureSlack, disconnectSlack, moveSlackConnection, setSlackBroadcaster, slackOpenDm, slackReact, slackReply, slackStatuses, slackThread, SLACK_MANIFEST, startSlack } from './inbox/slack';
import { searchEmoji } from './inbox/emoji';
import { declineReview, pollPullRequests, startPullRequestPolling } from './inbox/github';
import { handlePeerProjects, onLocalWrite as onProjectsWrite, setProjectSyncStore, startProjectSync } from './projects/sync';
import { buildOverview } from './stats/overview';
import { configureAutomationRunner, completeAutomationRun, failAutomationRun } from './automation/runner';
import { startAutomationScheduler } from './automation/scheduler';
import {
  handleAddRequirements,
  handleCreateProposal,
  handleDeleteRequirement,
  handleGetRequirements,
  handleListRequirementEvents,
  handleResolveProposal,
  handleRunRequirements,
  handleSetTarget,
  handleUpdateRequirement,
} from './handlers/requirements';
import { configureRequirementsRunner } from './requirements/runner';
import { listBrowserPreviews } from './provider/sdk-tools';
import { handleListMcpServers, handleAddMcpServer, handleRemoveMcpServer } from './handlers/mcp-servers';
import { forgetCodexInfo, getCodexInfo } from './handlers/codex-info';
import { handleSessionNotes } from './handlers/session-notes';
import { forgetOpencodeInfo, getOpencodeInfo } from './handlers/opencode-info';
import { getClaudeInfo } from './handlers/claude-info';
import { getClaudeVersionStatus, runClaudeUpdate } from './handlers/claude-update';
import { loadInterruptedTurns, getInterruptedTurns, clearInterruptedTurns } from './session/interrupted';
import { listCodexThreads, importCodexThread } from './session/codex-import';
import { getDefaultPermissionMode } from './session/default-permission-mode';
import {
  getClaudeAuthStatus,
  getClaudeLoginFlow,
  startClaudeLogin,
  submitClaudeLoginCode,
  cancelClaudeLogin,
  claudeLogout,
  type ClaudeLoginMethod,
} from './handlers/claude-auth';
import { getUsageSnapshot } from './handlers/usage';
import { ClaudeAdapter } from './provider/adapters/claude';
import { CodexAdapter } from './provider/adapters/codex';
import { OpenCodeAdapter } from './provider/adapters/opencode';
import { AntigravityAdapter } from './provider/adapters/antigravity';
import {
  getAntigravityInfo,
  getAntigravityLoginFlow,
  startAntigravityLogin,
  submitAntigravityLoginCode,
  cancelAntigravityLogin,
  antigravityLogout,
} from './handlers/antigravity-auth';
import { registerProvider } from './provider/registry';
import { setBridgeDeps, startProviderSession } from './provider/lifecycle';
import { claudeSlashCommands } from './provider/slash-probe';
import { DEFAULT_PROVIDER } from './provider/registry';
import type { Session } from './types';
import { effectiveModel, getDefaultModels } from './provider/default-model';
import { resolvePermissionDecision, clearPendingDecisionsForSession } from './provider/bridge';
import { handleBrowserResponse, setDesktopBrowserProbe } from './provider/browser-cdp';
import { handleViewerForwardResponse } from './network/viewer-forward';
import { handleListDirs, handleBrowseDirs, handleListFiles, handleFileIndex, handleDeletePath, handleRenamePath, handleCreateFile, handleCreateDir, handleRevealInFinder } from './handlers/files';
import { handleListSkills, handleGetSkill, handleCreateSkill, handleUpdateSkill, handleDeleteSkill } from './handlers/skills';
import { handleListMemory, handleReadMemory, handleWriteMemory, handleDeleteMemory, handleMemorySettings } from './handlers/memory';
import { handleListResources, handleGetResource, handleGetResourceRaw, createResource, handleUpdateResource, handleDeleteResource, purgeSessionResources, saveResource } from './handlers/resources';
import { startProcessMonitor, pokeProcessMonitor } from './process/process-monitor';
import { listWindowsShells } from './process/shells';
import { trackedProcesses, restoreProcessRegistry } from './handlers/processes';
import {
  setTerminalBroadcaster,
  createTerminal,
  attachTerminal,
  listTerminals,
  getTerminal,
  getTerminalOutput,
  removeTerminal,
} from './handlers/terminals';
import { handleGitModified, handleGitInfo, handleGhPrs, handleGitBranches, handleGitDiscard, handleGitStage, baseDiffRef, git, runShell } from './handlers/git';
import { handleGitCheckout, type CheckoutRequest } from './handlers/git-checkout';
import { APP_VERSION } from './config/version';
import { BOOT_COMMIT, handleSelfUpdate, selfUpdateSupport } from './handlers/self-update';
import { handlePrComment, handlePrDetail, handlePrDiff, handlePrMerge, handlePrReviewThreads } from './handlers/pr';
import { handleSearch } from './handlers/search';
import { handleSessionSearch } from './handlers/session-search';
import { handleCreateWorktree, handleRemoveWorktree, rootRepoOf, WORKTREE_CWD_RE } from './handlers/worktree';
import { planAutoGroup, planAutoGroupExisting, type AutoGroup } from './config/auto-group';
import { DISPOSABLES_GROUP_ID, expiredDisposables, placeInDisposables, refileDisposables } from './session/disposables';
import { idleSessions } from './session/idle-shutdown';
import { dedupePreferenceGroups } from './config/group-dedupe';
import { getOrCreateLsp, sendToLsp, addLspClient, removeLspClient, killSessionLsp, supportedLanguages } from './handlers/lsp';
import { discoverTargets, connectToTarget, getConnection, disconnectTarget, addCdpClient, removeCdpClient, sendCdpMessage } from './handlers/cdp';
import { registerShutdownHandlers } from './lib/shutdown';
import { telegramSettingsView, applyTelegramSettings } from './integrations/telegram';
import { startAgent, createAgentApi } from './agent';
import { ensureMcpConfig } from './mcp/ensure-mcp-config';
import * as pluginHost from './plugin-host/index';
import { getHostIdentity } from './network/host-identity';
import { pairings, pairingDefaults, startPairingMaintenance } from './network/pairings';
import { createPeerHandler, isLoopback } from './network/peer-protocol';
import { peerReceipts } from './network/peers';
import { handleMcpRequest, setMcpDeps, executeLocalMcpTool } from './mcp/mcp';
import {
  getSessionState,
  getNewerMessages,
  updateSessionState,
  addMessage,
  healOrphanedToolUses,
  updateUIState,
  getStateForClient,
  getOlderMessages,
  clearSessionState,
  getLastActivityAt,
  getTaskMessages,
  isSubagentChatter,
} from './session/state';
import type { ChatMessage } from './session/state';
import { onChecklistTurnEnd, takeChecklistNotices, getChecklist, commitChecklist, refreshChecklistSignals } from './session/checklist-store';
import { applyUserOp, checklistToJSON, type UserOp } from './session/checklist';
import { loadPRLinks, addPRLink, setPRLinks, removePRLink, getPRLinks, loadPreferences, savePreferences, loadKeybindings, saveKeybindings, loadTailscaleSettings, saveTailscaleSettings } from './session/storage';
import type { PRLink } from './session/storage';
import { handleMobileHome } from './handlers/mobile-home';
import { readClaudeHooks, writeClaudeHooks, type ClaudeHooks } from './config/claude-settings';
import { createDocsApp } from './api/swagger';
import { Hono, type Context } from 'hono';
import { gate, peerAddress, upgradeWebSocket, type BridgeEnv } from './api/http';
import { routeDocs } from './api/route-docs';
import { withSchemas } from './api/validate';
import { transcribeAudioBuffer, listAuraVoices, deepgramSettingsView, applyDeepgramSettings } from './integrations/deepgram';
import { openVoice, voiceMessage, closeVoice, speakTurnResult, setVoiceDeps, voiceStateOf, voiceSettingsView, applyVoiceSettings } from './integrations/voice';
import { openDictation, dictationMessage, closeDictation, parseSampleRate } from './integrations/dictation';
import { openPhone, phoneMessage, closePhone } from './integrations/phone';
import { listElevenLabsVoices, SPEED_RANGE } from './integrations/tts';
import { isTailscaleAvailable, getTailscaleHostname, getFunnelStatus, enableFunnel, disableFunnel } from './network/tailscale';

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
function buildFullSessionList(): any[] {
  // Local sessions only. Remote sessions are discovered by the renderer over
  // its DIRECT connection to each remote's tunnelled bridge — bun no longer
  // proxies or mirrors them.
  return [...sessions.values()].map(s => {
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

/** Broadcast the full session list to all connected frontend clients */
function broadcastSessionList() {
  const msg = JSON.stringify({ type: 'sessions', sessions: buildFullSessionList() });
  for (const ws of frontendClients) {
    try { ws.send(msg); } catch {}
  }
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
  const checklistNotice = opts.origin ? null : takeChecklistNotices(sessionId);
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
    if (msg.browserCdp === true) browserCdpClients.add(ws);
    else browserCdpClients.delete(ws);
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
    ws.send(JSON.stringify({ type: 'sessions', sessions: buildFullSessionList() }));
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

/**
 * Treat the request as "trusted" if it comes from localhost. The Electron
 * desktop app always uses localhost, so this preserves zero-config desktop
 * usage while requiring the bearer token from any LAN client. The rules (Host,
 * socket peer, Origin, proxy headers) live in network/local-trust.ts.
 */
function isLocalhostRequest(req: Request, peer: string | null | undefined): boolean {
  const h = req.headers;
  return isLocalhostCaller({ host: h.get('host'), peer, origin: h.get('origin'), proxied: isProxiedRequest(h) });
}

/**
 * The bearer token, or the bridge's own UI on this machine — never a bare
 * localhost CLI. Gates owner changes the agent's own shell must not make with
 * a `curl localhost:…` (see network/local-trust.ts and agent/routes.ts).
 */
function isOwnerVerified(req: Request, url: URL, peer: string | null | undefined): boolean {
  return isOwnerVerifiedRequest(callerInput(req, url, peer), loadOrCreateMobileToken());
}

/** The desktop UI on this machine (not a CLI): what may read or rotate the phone token. */
function isLocalUiPage(req: Request, peer: string | null | undefined): boolean {
  return isLocalhostRequest(req, peer) && isLocalUiRequest(req.headers.get('origin'), req.headers.get('sec-fetch-site'));
}

/** Routes that must remain reachable without the bearer token. */
function isPublicRoute(pathname: string): boolean {
  if (pathname === '/health') return true;
  if (pathname === '/manifest.webmanifest') return true;
  if (pathname === '/favicon.ico' || pathname === '/favicon.svg') return true;
  if (pathname.startsWith('/brand/')) return true;
  // Desktop UI — served by the same bridge that owns the API + WS.
  // Auth (when required) happens client-side; LAN / Funnel browsers bring
  // the bearer token into `/sessions` / `/ws/*` calls.
  if (pathname === '/' || pathname === '/index.html') return true;
  // The mobile page itself is public — auth happens client-side via the token
  // in localStorage / URL fragment before WebSocket / HTTP calls are made.
  if (pathname === '/m' || pathname === '/m/' || pathname === '/m/index.html') return true;
  // PWA service worker — must be reachable without auth so the browser can
  // register it on every page load.
  if (pathname === '/sw.js') return true;
  // Hashed asset chunks produced by `bun build` (was `/_astro/` under Astro).
  if (pathname.startsWith('/assets/')) return true;
  // Shared React runtime bundles referenced by the importmap. Loaded by
  // <script> tags from /m and /, which can't carry the bearer token.
  if (pathname.startsWith('/runtime/')) return true;
  return false;
}

function authCheck(req: Request, url: URL, peer: string | null | undefined): boolean {
  if (isLocalhostRequest(req, peer)) return true;
  if (isPublicRoute(url.pathname)) return true;
  // Read the current token live so rotation takes effect without a restart.
  // Accepted as `Authorization: Bearer`, `?t=`, or `Sec-WebSocket-Protocol`
  // (the only header browsers allow on a WS upgrade).
  return presentsToken(callerInput(req, url, peer), loadOrCreateMobileToken());
}

// Serve built static files (desktop + mobile UI) from `dist/`. Produced by
// `bun build` via `scripts/build.ts`. We probe a few common locations so
// this works from source (`bun run server/index.ts`), from a bundled
// `server.js` next to `dist/` (the ~/.codiby service install).
const DIST_CANDIDATES = (() => {
  const candidates: string[] = [];
  try {
    const scriptDir = dirname(process.argv[1] || '');
    if (scriptDir) {
      candidates.push(join(scriptDir, 'dist'));        // bundled alongside server.js
      candidates.push(join(scriptDir, '..', 'dist'));  // server in /server, dist in /
    }
  } catch {}
  // Source tree
  try {
    const here = dirname(new URL(import.meta.url).pathname);
    candidates.push(join(here, '..', 'dist'));
  } catch {}
  candidates.push(join(process.cwd(), 'dist'));
  return candidates;
})();

function findDist(): string | null {
  for (const p of DIST_CANDIDATES) {
    try { if (existsSync(p)) return p; } catch {}
  }
  return null;
}

const STATIC_MIME: Record<string, string> = {
  '.html': 'text/html; charset=utf-8',
  '.js':   'application/javascript; charset=utf-8',
  '.mjs':  'application/javascript; charset=utf-8',
  '.css':  'text/css; charset=utf-8',
  '.svg':  'image/svg+xml',
  '.png':  'image/png',
  '.jpg':  'image/jpeg',
  '.jpeg': 'image/jpeg',
  '.ico':  'image/x-icon',
  '.json': 'application/json; charset=utf-8',
  '.webmanifest': 'application/manifest+json; charset=utf-8',
  '.woff':  'font/woff',
  '.woff2': 'font/woff2',
  '.map':   'application/json',
};

async function serveStaticFromDist(pathname: string): Promise<Response | null> {
  const dist = findDist();
  if (!dist) return null;
  // Map URL → file
  let rel: string;
  if (pathname === '/' || pathname === '/index.html') rel = 'index.html';
  else if (pathname === '/m' || pathname === '/m/' || pathname === '/m/index.html') rel = 'm/index.html';
  else rel = pathname.replace(/^\//, '');
  const filePath = join(dist, rel);
  // Prevent directory traversal
  if (!filePath.startsWith(dist)) return null;
  try {
    if (!existsSync(filePath)) return null;
    const ext = filePath.slice(filePath.lastIndexOf('.')).toLowerCase();
    const mime = STATIC_MIME[ext] || 'application/octet-stream';
    const file = Bun.file(filePath);
    return new Response(file, {
      headers: {
        'Content-Type': mime,
        'Cache-Control': pathname.startsWith('/assets/') ? 'public, max-age=31536000, immutable' : 'no-cache',
        ...corsHeaders,
      },
    });
  } catch {
    return null;
  }
}

// ---------------------------------------------------------------------------
// HTTP + WebSocket server
// ---------------------------------------------------------------------------

// Auto-enable HTTPS when cert + key are present under ~/.codiby/tls/
const TLS = resolveTls();

// ===========================================================================
// HTTP routing (Hono).
//
// Every HTTP route and every WebSocket upgrade is a route on this one Hono
// app; `Bun.serve`'s fetch only hands requests to it. The order of
// registration is the order of evaluation:
//
//   1. request context (auth flags) and the CORS preflight
//   2. public routes: /health, the UI shell and its assets, and the agent's
//      routes (each agent route gates itself: some are public webhooks)
//   3. `requireAuth`: localhost trust or the bearer token, for everything below
//   4. the API, with stricter gates (`ownerOnly`, `loopbackOnly`,
//      `localUiOnly`) where a route needs them
//
// The gates are tagged (api/http.ts), so the OpenAPI spec served at
// /docs/openapi.json is generated from these registrations (api/openapi.ts,
// api/route-docs.ts) and states who may call each route.
//
// Handlers receive the raw Request via `c.req.raw` and close over module
// state (`server`, `sessions`, broadcasters, …); `server` is assigned below
// and only dereferenced at request time.
// ===========================================================================
// `withSchemas` puts each route's zod validator (from its doc) before its handler.
const app = withSchemas(new Hono<BridgeEnv>(), routeDocs);

// ── 1. Request context + CORS preflight ──────────────────────────────────────
app.use('*', async (c, next) => {
  const req = c.req.raw;
  const url = new URL(req.url);
  const peer = peerAddress(c);
  c.set('authenticated', authCheck(req, url, peer));
  c.set('ownerVerified', isOwnerVerified(req, url, peer));
  await next();
});
// Always allowed; auth is checked on the actual request.
app.options('*', () => new Response(null, { status: 204, headers: corsHeaders }));

// ── 2. Public routes ─────────────────────────────────────────────────────────
app.get('/health', () => Response.json({ status: 'ok', sessions: sessions.size }, { headers: corsHeaders }));

/** The desktop and mobile shells: a 503 with a hint when the UI isn't built. */
const UI_SHELLS = new Set(['/', '/index.html', '/m', '/m/', '/m/index.html']);

/** Serves a file from dist/ for the requested path, or a 404. */
async function serveUi(c: Context<BridgeEnv>): Promise<Response> {
  const resp = await serveStaticFromDist(c.req.path);
  if (resp) return resp;
  if (UI_SHELLS.has(c.req.path) && c.req.path !== '/m/index.html') {
    return new Response(
      'UI not built. Run `bun run build-server` first.',
      { status: 503, headers: { 'Content-Type': 'text/plain', ...corsHeaders } },
    );
  }
  return c.notFound();
}

// The UI shells, the PWA manifest and service worker, favicons, hashed asset
// chunks and the shared React runtime for the importmap. They load through
// <script>/<link> tags that can't carry the bearer token; the UI does its own
// auth before it calls the API.
for (const path of [
  ...UI_SHELLS, '/manifest.webmanifest', '/favicon.svg', '/favicon.ico', '/sw.js',
  '/brand/*', '/assets/*', '/runtime/*',
]) {
  app.get(path, serveUi);
}

// Codiby Agent (packages/core/agent). Its webhook and OAuth routes are public
// and authenticate themselves; every other agent route carries its own gate.
app.route('/', createAgentApi());

// ── 3. Everything below needs the bridge's auth ──────────────────────────────
const requireAuth = gate(
  'bridge',
  (c) => c.get('authenticated'),
  () => new Response('Unauthorized', { status: 401, headers: corsHeaders }),
);
app.use('*', requireAuth);

/** Owner changes: the bearer token or the bridge's own UI, not a bare localhost CLI. */
const ownerOnly = gate(
  'owner',
  (c) => c.get('ownerVerified'),
  () => Response.json({ error: OWNER_VERIFICATION_ERROR }, { status: 403, headers: corsHeaders }),
);

/** A real loopback (or SSH-tunnelled) socket: not merely a localhost Host header or the token. */
const loopbackOnly = (error: string) => gate(
  'loopback',
  (c) => isLoopback(peerAddress(c)),
  () => Response.json({ error }, { status: 403, headers: corsHeaders }),
);

/** The desktop UI page on this machine (not a CLI): what may read or rotate the phone token. */
const localUiOnly = gate(
  'local-ui',
  (c) => isLocalUiPage(c.req.raw, peerAddress(c)),
  () => new Response('Forbidden', { status: 403, headers: corsHeaders }),
);

/**
 * The request's JSON body when it is an object, else null: for handlers that
 * read fields off the body, so a missing, malformed, `null` or array body
 * answers 400 (`badBody()`) instead of throwing.
 */
async function jsonObject<T extends object = Record<string, unknown>>(c: Context<BridgeEnv>): Promise<T | null> {
  try {
    const body = await c.req.raw.json();
    return body && typeof body === 'object' && !Array.isArray(body) ? body as T : null;
  } catch {
    return null;
  }
}
const badBody = () => Response.json({ error: 'A JSON object body is required' }, { status: 400, headers: corsHeaders });

// Log requests (skip noisy endpoints). Clients pass the bearer token as ?t=…;
// the log keeps the request, never the token.
const QUIET_PATHS = new Set(['/health', '/file-index', '/git-modified', '/fonts.css']);
app.use('*', async (c, next) => {
  const url = new URL(c.req.url);
  if (!QUIET_PATHS.has(url.pathname) && !url.pathname.startsWith('/fonts/')) {
    log(`${c.req.method} ${url.pathname}${url.search.replace(/([?&])t=[^&]*/g, '$1t=••••')}`);
  }
  await next();
});

// ── 4. API ───────────────────────────────────────────────────────────────────

// Self-hosted typefaces: `fonts.css` holds the @font-face rules and `/fonts/*`
// the woff2 files, copied verbatim from public/ into dist/.
app.get('/fonts.css', serveUi);
app.get('/fonts/*', serveUi);

// ── Automations ────────────────────────────────────────────────────────────
app.get('/automations', () => handleListAutomations());
app.post('/automations', (c) => handleCreateAutomation(c.req.raw));
app.get('/automations/:id', (c) => handleGetAutomation(c.req.param('id')));
app.patch('/automations/:id', (c) => handleUpdateAutomation(c.req.param('id'), c.req.raw));
app.delete('/automations/:id', (c) => handleDeleteAutomation(c.req.param('id')));
app.post('/automations/:id/run', (c) => handleRunAutomation(c.req.param('id')));
app.post('/automations/:id/webhook', (c) => handleAutomationWebhook(c.req.param('id'), c.req.raw));
app.get('/automations/:id/runs', (c) => handleListAutomationRuns(c.req.param('id'), c.req.raw));
app.get('/automations/:id/runs/:runId', (c) => handleGetAutomationRun(c.req.param('id'), c.req.param('runId')));
app.get('/automations/:id/runs/:runId/result', (c) => handleGetAutomationRun(c.req.param('id'), c.req.param('runId'), true));
app.post('/automations/:id/runs/:runId/cancel', (c) => handleCancelAutomationRun(c.req.param('id'), c.req.param('runId')));

// ── Inbox ──────────────────────────────────────────────────────────────────
app.get('/inbox', () => Response.json(listOpenInbox(), { headers: corsHeaders }));
// An unknown item is a 404. `ok: false` on a known one means it already was
// done / read (the calls are idempotent).
const inboxItemMissing = (id: string) => !getInboxItem(id) && Response.json({ error: 'Inbox item not found' }, { status: 404, headers: corsHeaders });
app.post('/inbox/:id/done', (c) => inboxItemMissing(c.req.param('id')) || Response.json({ ok: markInboxDone(c.req.param('id')) }, { headers: corsHeaders }));
app.post('/inbox/:id/read', (c) => inboxItemMissing(c.req.param('id')) || Response.json({ ok: markInboxRead(c.req.param('id')) }, { headers: corsHeaders }));
app.post('/inbox/:id/session', async (c) => {
  const missing = inboxItemMissing(c.req.param('id'));
  if (missing) return missing;
  const body = await c.req.json().catch(() => ({})) as { sessionId?: string };
  if (!body?.sessionId) return Response.json({ error: 'sessionId required' }, { status: 400, headers: corsHeaders });
  return Response.json({ ok: linkInboxSession(c.req.param('id'), body.sessionId) }, { headers: corsHeaders });
});
app.post('/inbox/refresh', async () => { await pollPullRequests(); return Response.json({ ok: true }, { headers: corsHeaders }); });

// Slack (Socket Mode). Tokens never leave this machine: the status endpoint
// reports who is connected, not the credentials.
app.get('/integrations/slack', () => Response.json({ connections: slackStatuses(), manifest: SLACK_MANIFEST }, { headers: corsHeaders }));
app.put('/integrations/slack/:id', async (c) => {
  try {
    const body = await c.req.json() as { appToken?: string; userToken?: string };
    return Response.json(await configureSlack(c.req.param('id'), body.appToken ?? '', body.userToken ?? ''), { headers: corsHeaders });
  } catch (e) {
    return Response.json({ error: (e as Error).message }, { status: 400, headers: corsHeaders });
  }
});
app.delete('/integrations/slack/:id', (c) => { disconnectSlack(c.req.param('id')); return Response.json({ ok: true }, { headers: corsHeaders }); });
app.post('/integrations/slack/:id/move', async (c) => {
  try {
    const body = await c.req.json() as { to?: string };
    if (!body.to) throw new Error('to is required');
    return Response.json(moveSlackConnection(c.req.param('id'), body.to), { headers: corsHeaders });
  } catch (e) {
    return Response.json({ error: (e as Error).message }, { status: 400, headers: corsHeaders });
  }
});
app.get('/integrations/slack/:id/thread', async (c) => {
  const u = new URL(c.req.url);
  if (!u.searchParams.get('channel') || !u.searchParams.get('ts')) {
    return Response.json({ error: 'channel and ts are required' }, { status: 400, headers: corsHeaders });
  }
  try {
    const limit = Number(u.searchParams.get('limit')) || undefined;
    const msgs = await slackThread(c.req.param('id'), u.searchParams.get('channel') ?? '', u.searchParams.get('ts') ?? '', u.searchParams.get('threadTs') || null, limit);
    return Response.json(msgs, { headers: corsHeaders });
  } catch (e) {
    return Response.json({ error: (e as Error).message }, { status: 400, headers: corsHeaders });
  }
});
app.post('/integrations/slack/:id/reply', async (c) => {
  try {
    const body = await c.req.json() as { channel?: string; threadTs?: string | null; text?: string; itemId?: string };
    if (!body.channel || !body.text?.trim()) throw new Error('channel and text are required');
    await slackReply(c.req.param('id'), body.channel, body.threadTs ?? null, body.text);
    if (body.itemId) markInboxDone(body.itemId);
    return Response.json({ ok: true }, { headers: corsHeaders });
  } catch (e) {
    return Response.json({ error: (e as Error).message }, { status: 400, headers: corsHeaders });
  }
});
app.post('/integrations/slack/:id/react', async (c) => {
  try {
    const b = await c.req.json() as { channel?: string; ts?: string; name?: string; remove?: boolean };
    if (!b.channel || !b.ts || !b.name) throw new Error('channel, ts and name are required');
    await slackReact(c.req.param('id'), b.channel, b.ts, b.name, !!b.remove);
    return Response.json({ ok: true }, { headers: corsHeaders });
  } catch (e) {
    return Response.json({ error: (e as Error).message }, { status: 400, headers: corsHeaders });
  }
});
app.post('/integrations/slack/:id/dm', async (c) => {
  try {
    const b = await c.req.json() as { user?: string };
    if (!b.user) throw new Error('user is required');
    return Response.json(await slackOpenDm(c.req.param('id'), b.user), { headers: corsHeaders });
  } catch (e) {
    return Response.json({ error: (e as Error).message }, { status: 400, headers: corsHeaders });
  }
});
app.get('/integrations/slack-emoji', (c) => Response.json(searchEmoji(new URL(c.req.url).searchParams.get('q') ?? ''), { headers: corsHeaders }));
// Decline a review request: take yourself off the PR's reviewers on GitHub,
// then close the item.
app.post('/inbox/:id/decline-review', async (c) => {
  const missing = inboxItemMissing(c.req.param('id'));
  if (missing) return missing;
  try {
    await declineReview(c.req.param('id'));
    return Response.json({ ok: true }, { headers: corsHeaders });
  } catch (e) {
    return Response.json({ error: (e as Error).message }, { status: 400, headers: corsHeaders });
  }
});

// ── Overview stats ─────────────────────────────────────────────────────────
// POST so the scope (a project's session ids) travels in the body.
app.post('/stats/overview', async (c) => {
  try {
    const body = await c.req.json() as { sessionIds?: unknown; days?: unknown };
    const sessionIds = Array.isArray(body.sessionIds) ? body.sessionIds.filter((x): x is string => typeof x === 'string') : [];
    const days = typeof body.days === 'number' ? body.days : 7;
    return Response.json(await buildOverview({ sessionIds, days }), { headers: corsHeaders });
  } catch (e) {
    return Response.json({ error: (e as Error).message }, { status: 400, headers: corsHeaders });
  }
});

// ── Boards ─────────────────────────────────────────────────────────────────
app.get('/boards', () => handleListBoards());
app.post('/boards', (c) => handleCreateBoard(c.req.raw));
app.get('/boards/:id', (c) => handleGetBoard(c.req.param('id')));
app.patch('/boards/:id', (c) => handleUpdateBoard(c.req.param('id'), c.req.raw));
app.delete('/boards/:id', (c) => handleDeleteBoard(c.req.param('id')));
app.post('/boards/:id/statuses', (c) => handleCreateStatus(c.req.param('id'), c.req.raw));
app.put('/boards/:id/statuses/order', (c) => handleReorderStatuses(c.req.param('id'), c.req.raw));
app.patch('/boards/:id/statuses/:statusId', (c) => handleUpdateStatus(c.req.param('id'), c.req.param('statusId'), c.req.raw));
app.delete('/boards/:id/statuses/:statusId', (c) => handleDeleteStatus(c.req.param('id'), c.req.param('statusId'), c.req.raw));
app.post('/boards/:id/transitions', (c) => handleCreateTransition(c.req.param('id'), c.req.raw));
app.delete('/boards/:id/transitions/:transitionId', (c) => handleDeleteTransition(c.req.param('id'), c.req.param('transitionId')));
app.post('/boards/:id/sessions', (c) => handleAddBoardSession(c.req.param('id'), c.req.raw));
app.post('/boards/:id/sessions/:sessionId/move', (c) => handleMoveBoardSession(c.req.param('id'), c.req.param('sessionId'), c.req.raw));
app.delete('/boards/:id/sessions/:sessionId', (c) => handleRemoveBoardSession(c.req.param('id'), c.req.param('sessionId')));
app.get('/sessions/:id/board', (c) => handleGetSessionBoard(c.req.param('id')));
app.post('/sessions/:id/board/status', (c) => handleSetSessionStatus(c.req.param('id'), c.req.raw));

// ── Requirements ───────────────────────────────────────────────────────────
// Approving, deleting, waiving and resolving proposals are user-only routes.
// The agent's equivalents live in the SDK MCP server and are append-only.
app.get('/sessions/:id/requirements', (c) => handleGetRequirements(c.req.param('id')));
app.post('/sessions/:id/requirements', (c) => handleAddRequirements(c.req.param('id'), c.req.raw));
app.put('/sessions/:id/requirements/target', (c) => handleSetTarget(c.req.param('id'), c.req.raw));
app.get('/sessions/:id/requirements/events', (c) => handleListRequirementEvents(c.req.param('id'), c.req.raw));
app.post('/sessions/:id/requirements/run', (c) => handleRunRequirements(c.req.param('id'), c.req.raw));
app.patch('/sessions/:id/requirements/:rid', (c) => handleUpdateRequirement(c.req.param('id'), c.req.param('rid'), c.req.raw));
app.delete('/sessions/:id/requirements/:rid', (c) => handleDeleteRequirement(c.req.param('id'), c.req.param('rid')));
app.post('/sessions/:id/requirements/:rid/proposals', (c) => handleCreateProposal(c.req.param('id'), c.req.param('rid'), c.req.raw));
app.post('/sessions/:id/proposals/:pid/approve', (c) => handleResolveProposal(c.req.param('id'), c.req.param('pid'), 'approved'));
app.post('/sessions/:id/proposals/:pid/reject', (c) => handleResolveProposal(c.req.param('id'), c.req.param('pid'), 'rejected'));

// ── Published ports ────────────────────────────────────────────────────────
// The same forwards the agent opens through `ui_forward_port`, so the user can
// publish one it missed or take one down without asking it to.
app.get('/sessions/:id/published-ports', (c) => handleListPublishedPorts(c.req.param('id')));
app.post('/sessions/:id/published-ports', (c) => handleAddPublishedPort(c.req.param('id'), c.req.raw));
app.delete('/sessions/:id/published-ports/:publicPort', (c) =>
  handleRemovePublishedPort(c.req.param('id'), Number(c.req.param('publicPort'))));

// ── Sessions ───────────────────────────────────────────────────────────────
// Registered ahead of `/sessions/:id` so the literal segment can never be read
// as a session id.
app.get('/sessions/auto-group', () => Response.json(autoGroupLooseSessions(false), { headers: corsHeaders }));
// Body (optional): `{ dryRun?: boolean, remote?: { id, cwd }[] }`. No body = apply, local sessions only.
app.post('/sessions/auto-group', async (c) => {
  const body = await c.req.json().catch(() => ({})) as { dryRun?: boolean; remote?: unknown };
  const remote = Array.isArray(body.remote)
    ? body.remote.filter((r): r is { id: string; cwd: string } =>
      !!r && typeof (r as { id?: unknown }).id === 'string' && typeof (r as { cwd?: unknown }).cwd === 'string')
    : [];
  return Response.json(autoGroupLooseSessions(body.dryRun !== true, remote), { headers: corsHeaders });
});

app.get('/sessions', () => {
  return Response.json(buildFullSessionList(), { headers: corsHeaders });
});

// Transcript search — `?q=…&status=archived|open` (default: every session),
// most recently updated first. See handlers/session-search.ts.
app.get('/sessions/search', (c) => {
  const url = new URL(c.req.url);
  const status = url.searchParams.get('status');
  const ids = [...sessions.values()]
    .filter((s) => !status || (s.status ?? 'open') === status)
    .sort((a, b) => (b.updatedAt ?? 0) - (a.updatedAt ?? 0))
    .map((s) => s.id);
  return handleSessionSearch(url.searchParams.get('q') ?? '', ids);
});

// One compact, gzipped, ETagged snapshot for the Android Home.
app.get('/mobile/home', (c) => handleMobileHome(c.req.raw, buildFullSessionList(), loadPreferences(), getHostIdentity().hostId));

app.post('/sessions', async (c) => {
  const req = c.req.raw;
  const url = new URL(req.url);
  // Remote sessions are created by the renderer DIRECTLY on the remote bridge
  // (through its tunnel), so this endpoint is local-only now.
  const resp = await handleCreateSession(req, server.port);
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
          updatePreferences(placeInDisposables(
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
            updatePreferences({ tabGroupMap: map });
          }
        } else if (!created.ungrouped) {
          const groupingCwd = created.group_cwd || created.cwd;
          if (groupingCwd) maybeAutoGroupSession(created.id, groupingCwd, created.cwd || groupingCwd);
        }
      }
    } catch {}
  }
  broadcastSessionList();
  const createdSession = createdId ? sessions.get(createdId) : undefined;
  if (createdSession && !createdSession.providerSession) primeSlashCommands(createdSession);
  if (url.searchParams.get('focus') === '1' && createdId) {
    broadcastFocusSession(createdId);
  }
  return resp;
});

// Codex threads started in a terminal, importable as sessions so they can be
// continued here (see session/codex-import.ts).
app.get('/codex/threads', (c) => {
  const limit = Math.min(Number(c.req.query('limit')) || 50, 200);
  return Response.json(listCodexThreads(limit), { headers: corsHeaders });
});

app.post('/codex/threads/:id/import', (c) => {
  const result = importCodexThread(c.req.param('id'), { permissionMode: getDefaultPermissionMode() });
  if (!result) return Response.json({ error: 'Codex thread not found' }, { status: 404, headers: corsHeaders });
  const { session, added, created } = result;
  if (created) maybeAutoGroupSession(session.id, session.cwd);
  else for (const message of added) broadcastToSession(session.id, { type: 'message', sessionId: session.id, message });
  broadcastSessionList();
  return Response.json({ session: sessionToJSON(session, server.port), added: added.length, created }, { headers: corsHeaders });
});

app.post('/sessions/:id/branch', async (c) => {
  const sourceId = c.req.param('id');
  const resp = handleBranchSession(sourceId, server.port);
  if (resp.ok) {
    const { id } = await resp.clone().json() as { id: string };
    // Same folder as the source, so it files beside it in the sidebar.
    const prefs = loadPreferences();
    const map = (prefs.tabGroupMap as Record<string, string>) || {};
    if (map[sourceId]) updatePreferences({ tabGroupMap: { ...map, [id]: map[sourceId] } });
    broadcastSessionList();
  }
  return resp;
});

app.post('/sessions/:id/resume', (c) => {
  const sid = c.req.param('id');
  const resp = handleResumeSession(sid, server.port);
  broadcastSessionList();
  return resp;
});

app.get('/providers/codex/info', async () => Response.json(await getCodexInfo(), { headers: corsHeaders }));

app.get('/providers/opencode/info', async () => {
  const info = await getOpencodeInfo();
  return Response.json(info, { headers: corsHeaders });
});

app.get('/providers/claude/info', () => {
  return Response.json(getClaudeInfo(), { headers: corsHeaders });
});

app.get('/providers/claude/version', async () => {
  return Response.json(await getClaudeVersionStatus(), { headers: corsHeaders });
});

app.post('/providers/claude/update', async () => {
  return Response.json(await runClaudeUpdate(), { headers: corsHeaders });
});

// In-app `/login` for the Claude Code CLI on this host. See handlers/claude-auth.ts.
app.get('/providers/claude/auth', async () => {
  return Response.json(await getClaudeAuthStatus(), { headers: corsHeaders });
});

app.get('/providers/claude/login', () => {
  return Response.json(getClaudeLoginFlow(), { headers: corsHeaders });
});

app.post('/providers/claude/login', async (c) => {
  const body = await c.req.json().catch(() => ({})) as { method?: string };
  const method: ClaudeLoginMethod = body.method === 'console' ? 'console' : 'claudeai';
  try {
    return Response.json(await startClaudeLogin(method), { headers: corsHeaders });
  } catch (err) {
    return Response.json({ error: err instanceof Error ? err.message : String(err) }, { status: 500, headers: corsHeaders });
  }
});

app.post('/providers/claude/login/code', async (c) => {
  const body = await c.req.json().catch(() => ({})) as { code?: string };
  try {
    return Response.json(await submitClaudeLoginCode(String(body.code ?? '')), { headers: corsHeaders });
  } catch (err) {
    return Response.json({ error: err instanceof Error ? err.message : String(err) }, { status: 400, headers: corsHeaders });
  }
});

app.delete('/providers/claude/login', () => {
  return Response.json(cancelClaudeLogin(), { headers: corsHeaders });
});

app.post('/providers/claude/logout', async () => {
  return Response.json(await claudeLogout(), { headers: corsHeaders });
});

// Antigravity (`agy`): status + models, and in-app sign-in. See handlers/antigravity-auth.ts.
app.get('/providers/antigravity/info', async (c) => {
  const refresh = new URL(c.req.url).searchParams.get('refresh') === '1';
  return Response.json(await getAntigravityInfo(refresh), { headers: corsHeaders });
});

app.get('/providers/antigravity/login', () => {
  return Response.json(getAntigravityLoginFlow(), { headers: corsHeaders });
});

app.post('/providers/antigravity/login', async () => {
  try {
    return Response.json(await startAntigravityLogin(), { headers: corsHeaders });
  } catch (err) {
    return Response.json({ error: err instanceof Error ? err.message : String(err) }, { status: 500, headers: corsHeaders });
  }
});

app.post('/providers/antigravity/login/code', async (c) => {
  const body = await c.req.json().catch(() => ({})) as { code?: string };
  try {
    return Response.json(await submitAntigravityLoginCode(String(body.code ?? '')), { headers: corsHeaders });
  } catch (err) {
    return Response.json({ error: err instanceof Error ? err.message : String(err) }, { status: 400, headers: corsHeaders });
  }
});

app.delete('/providers/antigravity/login', () => {
  return Response.json(cancelAntigravityLogin(), { headers: corsHeaders });
});

app.post('/providers/antigravity/logout', async () => {
  return Response.json(await antigravityLogout(), { headers: corsHeaders });
});

// Plan usage for every signed-in provider. `?refresh=1` skips the TTL cache
// so the popover's manual refresh button reports live numbers.
app.get('/providers/usage', async (c) => {
  const refresh = new URL(c.req.url).searchParams.get('refresh') === '1';
  return Response.json(await getUsageSnapshot(refresh), { headers: corsHeaders });
});

app.post('/sessions/:id/stop', async (c) => {
  const sid = c.req.param('id');
  const resp = await handleStopSession(sid);
  broadcastSessionList();
  return resp;
});

app.get('/sessions/:id/notes', c => handleSessionNotes(c.req.param('id'), c.req.raw));
app.put('/sessions/:id/notes', c => handleSessionNotes(c.req.param('id'), c.req.raw));

app.post('/sessions/:id/restart', async (c) => {
  const sid = c.req.param('id');
  // A restart is how the user picks up models released since the catalogs
  // were read: let the next /providers/*/info ask the CLIs again. Claude's
  // list arrives on its own once the new runtime is up (supported_models).
  forgetCodexInfo();
  forgetOpencodeInfo();
  const resp = await handleRestartSession(sid, server.port);
  broadcastSessionList();
  return resp;
});

// Move a session to another provider in place (the Rust app's provider menu).
app.post('/sessions/:id/provider', async (c) => {
  const sid = c.req.param('id');
  const body = await c.req.raw.json().catch(() => ({})) as { provider?: unknown };
  const provider = typeof body.provider === 'string' ? body.provider : '';
  const before = sessions.get(sid)?.provider;
  const resp = await handleSwitchProvider(sid, provider, server.port);
  const after = sessions.get(sid)?.provider;
  if (resp.ok && after && after !== before) {
    // The new runtime starts without the earlier turns; say so in the thread.
    const message: ChatMessage = {
      id: randomUUID(), role: 'system', timestamp: Date.now(),
      content: `Switched to ${after}. It continues from the messages above; tool results and file contents from before are not carried over.`,
    };
    if (addMessage(sid, message)) broadcastToSession(sid, { type: 'message', sessionId: sid, message });
  }
  broadcastSessionList();
  return resp;
});

app.post('/sessions/:id/clear', async (c) => {
  const sid = c.req.param('id');
  const resp = await handleClearSession(sid);
  if (!resp.ok) return resp;
  // Tell every connected UI to drop its in-memory chat for this session
  // before pushing the updated session list.
  const clearedMsg = JSON.stringify({ type: 'session_cleared', sessionId: sid });
  for (const ws of frontendClients) { try { ws.send(clearedMsg); } catch {} }
  broadcastSessionList();
  return resp;
});

app.patch('/sessions/:id', async (c) => {
  const req = c.req.raw;
  const sid = c.req.param('id');
  const wasDisposable = !!sessions.get(sid)?.disposableTtlMs;
  const resp = await handleRenameSession(sid, req, server.port!);
  // A kept disposable leaves the Disposables folder and sits loose, like any
  // session started outside a project.
  if (wasDisposable && !sessions.get(sid)?.disposableTtlMs) {
    const prefs = loadPreferences();
    const map = { ...((prefs.tabGroupMap as Record<string, string>) || {}) };
    if (map[sid] === DISPOSABLES_GROUP_ID) {
      delete map[sid];
      updatePreferences({ tabGroupMap: map });
    }
  }
  broadcastSessionList();
  return resp;
});

// Per-session port forwards moved to the Electron main process (it owns the
// SSH ControlMaster). The renderer drives them via IPC — no bun route.

// ── Terminals (CRUD) ─────────────────────────────────────────────────────────
// Single source of truth for terminal lifecycle, shared by the UI and the MCP
// tools. Live I/O stays on the /ws multiplexer (terminal_input / terminal_data).

// Page of chat history older than `before_seq`. Subscribe replays only the
// last MAX_CLIENT_MESSAGES; the "Show older" button pages the rest in from
// here so the renderer never holds the full transcript.
/**
 * Tres respuestas que el usuario puede enviar de un toque, para el cliente
 * móvil. Se pide bajo demanda al terminar un turno y no se guarda: cuesta una
 * llamada corta y queda obsoleta en cuanto alguien escribe.
 *
 * Un fallo devuelve `[]` con 200, no un error. La fila de chips es un extra;
 * si no se puede generar, simplemente no aparece.
 */
app.get('/sessions/:id/suggestions', async (c) => {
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

  const { suggestReplies } = await import('./suggestions/suggest');
  const suggestions = await suggestReplies({ lastMessage: lastText, cwd: session.cwd });
  return Response.json({ suggestions }, { headers: corsHeaders });
});

app.get('/sessions/:id/messages', (c) => {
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

// One sub-agent's whole conversation (prompt, thoughts, text, tools) for the
// Agents window. Its own text is kept out of the chat window, so this is the
// only place it is served from.
app.get('/sessions/:id/tasks/:taskId/messages', (c) => {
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
app.get('/sessions/:id/tasks/:taskId/agents', async (c) => {
  const sessionId = c.req.param('id');
  if (!sessions.has(sessionId)) {
    return Response.json({ error: 'session not found' }, { status: 404, headers: corsHeaders });
  }
  const task = getSessionState(sessionId).tasks?.[c.req.param('taskId')];
  if (!task) return Response.json({ error: 'task not found' }, { status: 404, headers: corsHeaders });
  const { listWorkflowAgents, resolveWorkflowDir } = await import('./session/workflow-agents');
  const dir = resolveWorkflowDir(sessionId, task, { messages: getSessionState(sessionId).messages });
  if (!dir) return Response.json({ found: false, agents: [] }, { headers: corsHeaders });
  return Response.json({ found: true, agents: await listWorkflowAgents(dir, task.status) }, { headers: corsHeaders });
});

// One workflow agent's conversation. `?after_seq=N` returns only what came
// after N — the window polls with it while the agent runs.
app.get('/sessions/:id/tasks/:taskId/agents/:agentId/messages', async (c) => {
  const sessionId = c.req.param('id');
  if (!sessions.has(sessionId)) {
    return Response.json({ error: 'session not found' }, { status: 404, headers: corsHeaders });
  }
  const task = getSessionState(sessionId).tasks?.[c.req.param('taskId')];
  if (!task) return Response.json({ error: 'task not found' }, { status: 404, headers: corsHeaders });
  const { listWorkflowAgents, readWorkflowAgentMessages, resolveWorkflowDir } = await import('./session/workflow-agents');
  const dir = resolveWorkflowDir(sessionId, task, { messages: getSessionState(sessionId).messages });
  const agentId = c.req.param('agentId');
  const raw = new URL(c.req.url).searchParams.get('after_seq');
  const afterSeq = raw === null ? undefined : Number(raw);
  const transcript = dir ? await readWorkflowAgentMessages(dir, agentId, { afterSeq }) : null;
  if (!dir || !transcript) return Response.json({ error: 'agent not found' }, { status: 404, headers: corsHeaders });
  const [agent] = await listWorkflowAgents(dir, task.status, { only: agentId });
  return Response.json({ agent: agent ?? null, ...transcript }, { headers: corsHeaders });
});

// List every terminal for a session. The UI fetches this as soon as it
// subscribes so open terminals repopulate the dock on (re)connect.
app.get('/sessions/:id/terminals', (c) => {
  return Response.json({ terminals: listTerminals(c.req.param('id')) }, { headers: corsHeaders });
});

// Create a terminal. Spawns the PTY, then broadcasts `terminal_created` — the
// UI adds the tab only when that broadcast arrives (never optimistically).
app.post('/sessions/:id/terminals', async (c) => {
  const sessionId = c.req.param('id');
  let body: { command?: string; cwd?: string; cols?: number; rows?: number; label?: string; terminalName?: string } = {};
  try { body = await c.req.raw.json() as typeof body; } catch {}

  const session = sessions.get(sessionId);
  const cwd = body.cwd || session?.cwd || process.env.HOME || '/';

  const result = createTerminal({
    sessionId,
    cwd,
    cols: body.cols,
    rows: body.rows,
    command: body.command,
    label: body.label,
    terminalName: body.terminalName,
  });
  if (!result.ok) {
    return Response.json({ error: result.error }, { status: 500, headers: corsHeaders });
  }
  return Response.json({ terminal: result.info }, { headers: corsHeaders });
});

// Read one terminal. `?output=1` also returns the buffered scrollback.
app.get('/sessions/:id/terminals/:procId', (c) => {
  const sessionId = c.req.param('id');
  const procId = c.req.param('procId');
  const info = getTerminal(sessionId, procId);
  if (!info) return Response.json({ error: 'not found' }, { status: 404, headers: corsHeaders });
  const wantOutput = new URL(c.req.url).searchParams.get('output') === '1';
  const output = wantOutput ? getTerminalOutput(sessionId, procId) : undefined;
  return Response.json({ terminal: info, output }, { headers: corsHeaders });
});

// Delete (kill) a terminal. Close === kill; broadcasts `terminal_removed`.
app.delete('/sessions/:id/terminals/:procId', (c) => {
  const removed = removeTerminal(c.req.param('id'), c.req.param('procId'));
  if (!removed) return Response.json({ error: 'not found' }, { status: 404, headers: corsHeaders });
  return Response.json({ ok: true }, { headers: corsHeaders });
});

// POST /sessions/:id/messages — HTTP path a remote bridge serves when the
// renderer sends a message to a remote session directly through its tunnel.
app.post('/sessions/:id/messages', async (c) => {
  const req = c.req.raw;
  const sid = c.req.param('id');
  let body: { text?: string; images?: { media_type: string; data: string }[] } = {};
  try { body = await req.json() as typeof body; } catch {}
  // A photo on its own is a whole message: the phone sends images with no text.
  if (!body.text && !body.images?.length) return Response.json({ error: 'text or images required' }, { status: 400, headers: corsHeaders });
  // The phone and remote renderers post here: a person typing, so barge in.
  const origin = messageOriginFromRequest(req, server.requestIP(req)?.address);
  const result = await sendMessageToSession(sid, body.text ?? '', body.images, { bargeIn: true, origin });
  // A failed send is an error status, not a 200 with `ok: false`: clients that
  // only check the status (the phone) would otherwise report it as sent.
  const status = result.ok ? 200 : result.error === 'Session not found' ? 404 : 503;
  return Response.json(result, { status, headers: corsHeaders });
});

// Sessions the previous run left mid-turn (see session/interrupted.ts). The
// UI asks once on launch; restoring sends a plain "continue", which also
// respawns the provider with its resume id.
// Shared with agent/dispatch.ts, which recognises a resumed turn by this exact text.
import { RESUME_PROMPT } from './agent/dispatch';

app.get('/interrupted-sessions', () => {
  const list = getInterruptedTurns().flatMap(({ sessionId, at }) => {
    const s = sessions.get(sessionId);
    return s ? [{ id: s.id, name: s.name, cwd: s.cwd, interruptedAt: at }] : [];
  });
  return Response.json(list, { headers: corsHeaders });
});

app.post('/interrupted-sessions/resume', async (c) => {
  const body = await c.req.json().catch(() => ({})) as { ids?: string[] };
  const offered = new Set(getInterruptedTurns().map(t => t.sessionId));
  const ids = (Array.isArray(body.ids) ? body.ids : []).filter(id => typeof id === 'string' && offered.has(id));
  clearInterruptedTurns(ids);
  const results = await Promise.all(ids.map(async (id) => ({ id, ...(await sendMessageToSession(id, RESUME_PROMPT)) })));
  return Response.json(results, { headers: corsHeaders });
});

app.post('/interrupted-sessions/dismiss', async (c) => {
  const body = await c.req.json().catch(() => ({})) as { ids?: unknown };
  // No `ids`: dismiss them all. Otherwise only the string ids in the list.
  clearInterruptedTurns(Array.isArray(body?.ids) ? body.ids.filter((id): id is string => typeof id === 'string') : undefined);
  return Response.json({ ok: true }, { headers: corsHeaders });
});

app.delete('/sessions/:id', async (c) => {
  const req = c.req.raw;
  const url = new URL(req.url);
  const sid = c.req.param('id');
  // ?purge=1 → also delete the on-disk chat history + UI state.
  // ?worktree=1 → also remove the git worktree (when cwd looks like one).
  const purge = url.searchParams.get('purge') === '1';
  const removeWorktree = url.searchParams.get('worktree') === '1';
  const resp = await handleDeleteSession(sid, purge, removeWorktree);
  // A refused delete (unknown session, the main session) keeps everything.
  if (!resp.ok) return resp;
  // Drop the session's resource folder (photos/mockups/…) along with it.
  purgeSessionResources(sid);
  broadcastSessionList();
  return resp;
});

app.post('/save-commands', async (c) => {
  const body = await jsonObject<{ sessionId?: string; commands?: unknown }>(c);
  if (!body?.sessionId) return Response.json({ error: 'sessionId required' }, { status: 400, headers: corsHeaders });
  if (body.commands !== undefined && !(Array.isArray(body.commands) && body.commands.every((x) => typeof x === 'string'))) {
    return Response.json({ error: 'commands must be a list of strings' }, { status: 400, headers: corsHeaders });
  }
  const session = sessions.get(body.sessionId);
  if (!session) return Response.json({ error: 'not found' }, { status: 404, headers: corsHeaders });
  session.savedCommands = (body.commands as string[] | undefined) ?? [];
  saveSessions();
  return Response.json({ ok: true }, { headers: corsHeaders });
});

// ── Remotes ────────────────────────────────────────────────────────────────
app.get('/pairings', () => Response.json({ pairings: pairings.list(), defaults: pairingDefaults() }, { headers: corsHeaders }));

// `appVersion` rides along so a desktop app can tell when a remote bridge is
// older than itself, `canSelfUpdate` whether it may offer `/self-update`, and
// `commit` when the restart that follows has actually landed. Peers ignore them.
app.get('/host', () => {
  const update = selfUpdateSupport();
  return Response.json({
    ...getHostIdentity(),
    appVersion: APP_VERSION,
    commit: BOOT_COMMIT,
    canSelfUpdate: update.canSelfUpdate,
    ...(update.canSelfUpdate ? {} : { selfUpdateBlocker: update.reason }),
  }, { headers: corsHeaders });
});
app.post('/self-update', () => handleSelfUpdate());

app.get('/remotes', () => handleListRemotes());
app.post('/remotes', async (c) => {
  const resp = await handleAddRemote(c.req.raw);
  broadcastRemoteList();
  return resp;
});
app.patch('/remotes/:id', async (c) => {
  const resp = await handleUpdateRemote(c.req.param('id'), c.req.raw);
  broadcastRemoteList();
  return resp;
});
app.delete('/remotes/:id', async (c) => {
  const resp = await handleRemoveRemote(c.req.param('id'));
  broadcastRemoteList();
  broadcastSessionList();
  return resp;
});
app.post('/remotes/:id/test', (c) => handleTestRemote(c.req.param('id')));
app.get('/remotes/wsl/distros', () => handleListWslDistros());
app.post('/remotes/wsl/install', async (c) => {
  const resp = await handleInstallWsl(c.req.raw);
  broadcastRemoteList();
  return resp;
});

// ── Skills ─────────────────────────────────────────────────────────────────
// CRUD over skills from every agent convention (claude / opencode / .agent),
// at user or project scope. `source` is a field on each object, not a route
// segment; a skill is addressed by the opaque `id` the list returns.
app.get('/skills', (c) => {
  const q = new URL(c.req.url).searchParams;
  return handleListSkills(q.get('scope'), q.get('root'));
});
app.get('/skills/:id', (c) => handleGetSkill(c.req.param('id')));
app.post('/skills', async (c) => {
  const q = new URL(c.req.url).searchParams;
  let body: any = {};
  try { body = await c.req.raw.json(); } catch {}
  return handleCreateSkill(q.get('scope'), q.get('root'), body);
});
app.put('/skills/:id', async (c) => {
  let body: any = {};
  try { body = await c.req.raw.json(); } catch {}
  return handleUpdateSkill(c.req.param('id'), body);
});
app.delete('/skills/:id', (c) => handleDeleteSkill(c.req.param('id')));

// ── Agent memory ───────────────────────────────────────────────────────────
// This host's memory files: each agent's global instructions plus Claude's
// per-project auto-memory. The UI calls every host directly and syncs between
// them itself, so there is no cross-host logic here.
app.get('/memory', () => handleListMemory());
app.get('/memory/file', (c) => handleReadMemory(new URL(c.req.url).searchParams));
app.put('/memory/file', async (c) => {
  let body: any = {};
  try { body = await c.req.raw.json(); } catch {}
  return handleWriteMemory(new URL(c.req.url).searchParams, body);
});
app.delete('/memory/file', (c) => handleDeleteMemory(new URL(c.req.url).searchParams));
app.put('/memory/settings', async (c) => {
  let body: any = {};
  try { body = await c.req.raw.json(); } catch {}
  return handleMemorySettings(body);
});

// ── Session resources ────────────────────────────────────────────────────────
// Everything a session accumulates that isn't chat — photos, mockups, snippets,
// uploaded files — stored under ~/.codiby/sessions/<id>/{images,mockups,…}/.
app.get('/sessions/:id/resources', (c) => {
  const kind = new URL(c.req.url).searchParams.get('kind');
  return handleListResources(c.req.param('id'), kind);
});
app.get('/sessions/:id/resources/:rid', (c) => handleGetResource(c.req.param('id'), c.req.param('rid')));
app.get('/sessions/:id/resources/:rid/raw', (c) => handleGetResourceRaw(c.req.param('id'), c.req.param('rid')));
app.post('/sessions/:id/resources', async (c) => {
  const sid = c.req.param('id');
  const ct = c.req.raw.headers.get('content-type') || '';
  // Multipart: real binary file upload from a file picker.
  if (ct.includes('multipart/form-data')) {
    try {
      const form = await c.req.raw.formData();
      const file = form.get('file');
      if (!(file instanceof File)) return Response.json({ error: 'file field required' }, { status: 400, headers: corsHeaders });
      const bytes = new Uint8Array(await file.arrayBuffer());
      return createResource(sid, {
        bytes,
        name: (form.get('name') as string) || file.name,
        kind: (form.get('kind') as string) || undefined,
        mime: (form.get('mime') as string) || file.type || undefined,
      });
    } catch (e: any) {
      return Response.json({ error: e.message }, { status: 500, headers: corsHeaders });
    }
  }
  // JSON: base64 `data` (photos) or text `content` (mockups/snippets).
  let body: any = {};
  try { body = await c.req.raw.json(); } catch {}
  return createResource(sid, body);
});
app.patch('/sessions/:id/resources/:rid', async (c) => {
  let body: any = {};
  try { body = await c.req.raw.json(); } catch {}
  return handleUpdateResource(c.req.param('id'), c.req.param('rid'), body);
});
app.delete('/sessions/:id/resources/:rid', (c) => handleDeleteResource(c.req.param('id'), c.req.param('rid')));

// ── Files ──────────────────────────────────────────────────────────────────
app.get('/ls', (c) => {
  const prefix = new URL(c.req.url).searchParams.get('prefix') || '/';
  return handleListDirs(prefix);
});
// The new-session folder picker: one folder's subfolders, with git branches.
app.get('/browse-dirs', (c) => handleBrowseDirs(new URL(c.req.url).searchParams.get('path')));
app.get('/user-home', () => {
  return Response.json({ home: homedir() }, { headers: corsHeaders });
});
app.get('/files', (c) => {
  const dirPath = new URL(c.req.url).searchParams.get('path') || '/';
  return handleListFiles(dirPath);
});
app.get('/file-index', (c) => {
  const root = new URL(c.req.url).searchParams.get('root');
  if (!root) return Response.json({ error: 'root required' }, { status: 400, headers: corsHeaders });
  return handleFileIndex(root);
});
// Reading a huge file into a JS string (and later JSON.stringify-ing the
// response) can blow past Blink's partition allocator and SIGTRAP-crash the
// renderer — this isn't a V8 heap OOM (it stays small), it's a native abort.
// Cap it here so a growing log/output file an editor tab is watching can't
// take the whole window down.
const FILE_CONTENT_MAX_BYTES = 10 * 1024 * 1024;
const FILE_RAW_MAX_BYTES = 50 * 1024 * 1024;

app.get('/file-content', (c) => {
  const filePath = new URL(c.req.url).searchParams.get('path');
  if (!filePath) return Response.json({ error: 'path required' }, { status: 400, headers: corsHeaders });
  try {
    const { size } = statSync(filePath);
    if (size > FILE_CONTENT_MAX_BYTES) {
      return Response.json(
        { error: `File too large to open (${(size / 1048576).toFixed(1)}MB > ${FILE_CONTENT_MAX_BYTES / 1048576}MB limit)`, size, tooLarge: true },
        { status: 413, headers: corsHeaders },
      );
    }
    const content = readFileSync(filePath, 'utf-8');
    return Response.json({ path: filePath, content }, { headers: corsHeaders });
  } catch {
    return Response.json({ error: 'Cannot read file' }, { status: 404, headers: corsHeaders });
  }
});
// Serve a file's raw bytes with a best-effort content-type. Used by the image
// preview tab, which needs binary (png/jpg/gif/…) that `/file-content` would
// corrupt by decoding as utf-8.
const RAW_MIME: Record<string, string> = {
  '.png': 'image/png', '.jpg': 'image/jpeg', '.jpeg': 'image/jpeg',
  '.gif': 'image/gif', '.webp': 'image/webp', '.bmp': 'image/bmp',
  '.ico': 'image/x-icon', '.avif': 'image/avif', '.svg': 'image/svg+xml',
};
app.get('/file-raw', (c) => {
  const filePath = new URL(c.req.url).searchParams.get('path');
  if (!filePath) return Response.json({ error: 'path required' }, { status: 400, headers: corsHeaders });
  try {
    const { size } = statSync(filePath);
    if (size > FILE_RAW_MAX_BYTES) {
      return Response.json(
        { error: `File too large to open (${(size / 1048576).toFixed(1)}MB > ${FILE_RAW_MAX_BYTES / 1048576}MB limit)`, size, tooLarge: true },
        { status: 413, headers: corsHeaders },
      );
    }
    const bytes = readFileSync(filePath);
    const mime = RAW_MIME[extname(filePath).toLowerCase()] || 'application/octet-stream';
    return new Response(bytes, { headers: { ...corsHeaders, 'content-type': mime } });
  } catch {
    return Response.json({ error: 'Cannot read file' }, { status: 404, headers: corsHeaders });
  }
});
app.put('/file-content', async (c) => {
  try {
    const body = await c.req.raw.json() as { path: string; content: string };
    if (!body.path) return Response.json({ error: 'path required' }, { status: 400, headers: corsHeaders });
    writeFileSync(body.path, body.content, 'utf-8');
    return Response.json({ ok: true }, { headers: corsHeaders });
  } catch (e: any) {
    return Response.json({ error: e.message }, { status: 500, headers: corsHeaders });
  }
});
// Write a file's raw bytes — the binary counterpart to `PUT /file-content`.
// Used by the file-explorer "Upload" action; on remote sessions the request is
// proxied over the SSH tunnel by the `?remoteId=` catchall, so the bytes land
// on the remote filesystem.
app.put('/file-raw', async (c) => {
  const filePath = new URL(c.req.url).searchParams.get('path');
  if (!filePath) return Response.json({ error: 'path required' }, { status: 400, headers: corsHeaders });
  try {
    const bytes = Buffer.from(await c.req.raw.arrayBuffer());
    writeFileSync(filePath, bytes);
    return Response.json({ ok: true, path: filePath }, { headers: corsHeaders });
  } catch (e: any) {
    return Response.json({ error: e.message }, { status: 500, headers: corsHeaders });
  }
});
app.delete('/file-content', (c) => {
  const filePath = new URL(c.req.url).searchParams.get('path');
  if (!filePath) return Response.json({ error: 'path required' }, { status: 400, headers: corsHeaders });
  return handleDeletePath(filePath);
});
// Persist a pasted code snippet under ~/.codiby/<sessionId>/<uuid><ext>. The
// composer calls this when a paste is too large to inline; the returned path
// is referenced from the chat message as a clickable badge.
app.post('/snippet', async (c) => {
  try {
    const body = await c.req.raw.json() as { sessionId: string; content: string; ext?: string };
    if (!body.sessionId || body.content == null) {
      return Response.json({ error: 'sessionId and content required' }, { status: 400, headers: corsHeaders });
    }
    // Sanitize the extension to a short alnum token so we never build a weird path.
    const ext = (body.ext || '').replace(/[^a-z0-9]/gi, '').slice(0, 12);
    const uuid = randomUUID();
    const name = ext ? `${uuid}.${ext}` : uuid;
    const dir = join(CODIBY_DIR, body.sessionId);
    mkdirSync(dir, { recursive: true });
    const filePath = join(dir, name);
    writeFileSync(filePath, body.content, 'utf-8');
    return Response.json({ path: filePath, name, uuid }, { headers: corsHeaders });
  } catch (e: any) {
    return Response.json({ error: e.message }, { status: 500, headers: corsHeaders });
  }
});
app.post('/file-rename', async (c) => {
  try {
    const body = await c.req.raw.json() as { from: string; to: string };
    if (!body.from || !body.to) return Response.json({ error: 'from and to required' }, { status: 400, headers: corsHeaders });
    return handleRenamePath(body.from, body.to);
  } catch (e: any) {
    return Response.json({ error: e.message }, { status: 500, headers: corsHeaders });
  }
});
app.post('/file-new', async (c) => {
  try {
    const body = await jsonObject<{ path?: string; kind?: string }>(c);
    if (!body?.path) return Response.json({ error: 'path required' }, { status: 400, headers: corsHeaders });
    // Older clients (the native app's "new file") send only the path: a file.
    const kind = body.kind ?? 'file';
    if (kind !== 'file' && kind !== 'dir') return Response.json({ error: 'kind must be "file" or "dir"' }, { status: 400, headers: corsHeaders });
    return kind === 'dir' ? handleCreateDir(body.path) : handleCreateFile(body.path);
  } catch (e: any) {
    return Response.json({ error: e.message }, { status: 500, headers: corsHeaders });
  }
});
app.post('/file-reveal', async (c) => {
  try {
    const body = await c.req.raw.json() as { path: string };
    if (!body.path) return Response.json({ error: 'path required' }, { status: 400, headers: corsHeaders });
    return handleRevealInFinder(body.path);
  } catch (e: any) {
    return Response.json({ error: e.message }, { status: 500, headers: corsHeaders });
  }
});

// ── Git ──────────────────────────────────────────────────────────────────────
app.get('/file-original', async (c) => {
  const url = new URL(c.req.url);
  const filePath = url.searchParams.get('path');
  if (!filePath) return Response.json({ error: 'path required' }, { status: 400, headers: corsHeaders });
  // When `base` is given, diff against the merge-base of that branch and HEAD;
  // otherwise against the working tree's HEAD.
  const base = url.searchParams.get('base');
  try {
    const cwd = dirname(filePath);
    // argv, not a shell: `path` and `base` come from the caller.
    const relPath = (await git(['ls-files', '--full-name', '--', filePath], cwd)).trim();
    if (!relPath) return Response.json({ path: filePath, content: '' }, { headers: corsHeaders });
    let ref = 'HEAD';
    if (base) ref = (await baseDiffRef(cwd, base)) || 'HEAD';
    const content = await git(['show', `${ref}:${relPath}`], cwd, 15000);
    return Response.json({ path: filePath, content }, { headers: corsHeaders });
  } catch {
    return Response.json({ path: filePath, content: '' }, { headers: corsHeaders });
  }
});
app.get('/git-modified', async (c) => {
  const url = new URL(c.req.url);
  const root = url.searchParams.get('root');
  if (!root) return Response.json({ error: 'root required' }, { status: 400, headers: corsHeaders });
  return await handleGitModified(root, url.searchParams.get('base'));
});
/** `files` as a non-empty list of strings, or null. */
const fileList = (files: unknown): string[] | null =>
  Array.isArray(files) && files.length && files.every((f) => typeof f === 'string') ? files : null;

app.post('/git-stage', async (c) => {
  const body = await jsonObject<{ root?: unknown; files?: unknown; unstage?: unknown }>(c);
  const files = fileList(body?.files);
  if (!body || typeof body.root !== 'string' || !body.root || !files) return Response.json({ error: 'root and files required' }, { status: 400, headers: corsHeaders });
  return await handleGitStage(body.root, files, body.unstage === true);
});
app.post('/git-discard', async (c) => {
  const body = await jsonObject<{ root?: unknown; files?: unknown }>(c);
  const files = fileList(body?.files);
  if (!body || typeof body.root !== 'string' || !body.root || !files) return Response.json({ error: 'root and files required' }, { status: 400, headers: corsHeaders });
  return await handleGitDiscard(body.root, files);
});
app.get('/git-info', async (c) => {
  const dirPath = new URL(c.req.url).searchParams.get('path');
  if (!dirPath) return Response.json({ error: 'path required' }, { status: 400, headers: corsHeaders });
  return await handleGitInfo(dirPath);
});
app.get('/git-branches', async (c) => {
  const cwd = new URL(c.req.url).searchParams.get('cwd');
  if (!cwd) return Response.json({ error: 'cwd required' }, { status: 400, headers: corsHeaders });
  return await handleGitBranches(cwd);
});
app.post('/git-checkout', async (c) => {
  const body = await jsonObject<CheckoutRequest & { cwd: string }>(c);
  if (!body) return badBody();
  const { cwd, ...req } = body;
  if (!cwd || !req.branch) return Response.json({ error: 'cwd and branch required' }, { status: 400, headers: corsHeaders });
  return await handleGitCheckout(cwd, req);
});
app.get('/gh-prs', async (c) => {
  const url = new URL(c.req.url);
  const cwd = url.searchParams.get('cwd');
  const sessionName = url.searchParams.get('session') || '';
  if (!cwd) return Response.json({ error: 'cwd required' }, { status: 400, headers: corsHeaders });
  return await handleGhPrs(cwd, sessionName);
});
// The PR panel's routes all live in handlers/pr.ts, which spawns `gh` with an
// argv array rather than through a shell — comment bodies and merge subjects
// are free-text and must never reach `sh -c`.
app.get('/pr-detail', (c) => {
  const url = new URL(c.req.url);
  return handlePrDetail(url.searchParams.get('number'), url.searchParams.get('cwd') || CWD);
});
app.get('/pr-diff', (c) => {
  const url = new URL(c.req.url);
  return handlePrDiff(url.searchParams.get('number'), url.searchParams.get('cwd') || CWD);
});
app.get('/pr-review-threads', (c) => {
  const url = new URL(c.req.url);
  return handlePrReviewThreads(url.searchParams.get('number'), url.searchParams.get('cwd') || CWD);
});
app.post('/pr-comment', async (c) => {
  const body = await jsonObject(c);
  return body ? handlePrComment(body as Parameters<typeof handlePrComment>[0]) : badBody();
});
app.post('/pr-merge', async (c) => {
  const body = await jsonObject(c);
  return body ? handlePrMerge(body as Parameters<typeof handlePrMerge>[0]) : badBody();
});

// ── PR Links ─────────────────────────────────────────────────────────────────
// A session holds a *list* of PRs, not one: work that spans two repos produces
// two pull requests and both belong on the same tab. Writes broadcast so the
// badge repaints when the agent links a PR through `ui_link_pr` rather than the
// user picking one from the dropdown.
app.get('/pr-links', () => Response.json(loadPRLinks(), { headers: corsHeaders }));
app.get('/pr-link/:sessionId', (c) => {
  return Response.json({ links: getPRLinks(c.req.param('sessionId')) }, { headers: corsHeaders });
});
app.put('/pr-link/:sessionId', async (c) => {
  const sessionId = c.req.param('sessionId');
  const body = await jsonObject<PRLink | { links: PRLink[] }>(c);
  if (!body) return badBody();
  const isLink = (l: unknown) => !!l && typeof l === 'object' && Number.isInteger((l as PRLink).prNumber) && (l as PRLink).prNumber > 0;
  const list = (body as { links?: unknown }).links;
  if (Array.isArray(list) ? !list.every(isLink) : !isLink(body)) {
    return Response.json({ error: 'Each link needs a positive integer prNumber' }, { status: 400, headers: corsHeaders });
  }
  // `{ links: [...] }` replaces the list wholesale; a bare link is an upsert.
  const links = Array.isArray((body as { links?: PRLink[] }).links)
    ? setPRLinks(sessionId, (body as { links: PRLink[] }).links)
    : addPRLink(sessionId, body as PRLink);
  broadcastPrLinks();
  // A linked PR may tick the checklist's PR/CI/review/merge steps.
  void refreshChecklistSignals(sessionId);
  return Response.json({ ok: true, links }, { headers: corsHeaders });
});

// ── Session checklist (user edits) ──────────────────────────────────────────
// The agent writes the checklist through its tools (provider/checklist-tools.ts);
// these are the user's edits from the pinned strip: tick/untick a step, add
// one, or undo the agent's last change to the plan. The agent hears about them
// at the start of its next turn (takeChecklistNotices).
app.post('/session-checklist/:sessionId', async (c) => {
  const sessionId = c.req.param('sessionId');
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
});
app.get('/session-checklist/:sessionId', (c) => {
  if (!sessions.has(c.req.param('sessionId'))) return Response.json({ error: 'Session not found' }, { status: 404, headers: corsHeaders });
  return Response.json({ checklist: checklistToJSON(getChecklist(c.req.param('sessionId'))) }, { headers: corsHeaders });
});
app.delete('/pr-link/:sessionId', (c) => {
  const url = new URL(c.req.url);
  const prNumber = parseInt(url.searchParams.get('prNumber') || '', 10);
  const links = Number.isFinite(prNumber)
    ? removePRLink(c.req.param('sessionId'), { prNumber, repo: url.searchParams.get('repo') || undefined })
    : removePRLink(c.req.param('sessionId'));
  broadcastPrLinks();
  return Response.json({ ok: true, links }, { headers: corsHeaders });
});

// ── MCP servers (config CRUD) ────────────────────────────────────────────────
app.get('/mcp-servers', (c) => handleListMcpServers(new URL(c.req.url).searchParams.get('cwd')));
app.post('/mcp-servers', (c) => handleAddMcpServer(c.req.raw));
app.delete('/mcp-servers/:name', (c) => {
  const url = new URL(c.req.url);
  const name = c.req.param('name'); // Hono already URL-decodes path params.
  // A mistyped scope must not fall through to deleting from the user config.
  const scopeParam = url.searchParams.get('scope') ?? 'user';
  if (scopeParam !== 'user' && scopeParam !== 'project') return Response.json({ error: 'scope must be "user" or "project"' }, { status: 400, headers: corsHeaders });
  const scope = scopeParam;
  return handleRemoveMcpServer(name, scope, url.searchParams.get('cwd'));
});
// The bridge's own MCP server (Streamable HTTP transport) — all methods.
app.all('/mcp', (c) => handleMcpRequest(c.req.raw));

// ── Search ────────────────────────────────────────────────────────────────────
app.get('/search', (c) => {
  const url = new URL(c.req.url);
  const root = url.searchParams.get('root');
  const query = url.searchParams.get('q') || '';
  const caseParam = url.searchParams.get('case');
  const caseMode = caseParam === 'sensitive' || caseParam === 'insensitive' ? caseParam : 'smart';
  const ignoreParam = url.searchParams.get('ignore') || '';
  const ignoreGlobs = ignoreParam
    .split(',')
    .map(s => s.trim())
    .filter(Boolean)
    .slice(0, 32);
  if (!root || !query) return Response.json({ results: [] }, { headers: corsHeaders });
  return handleSearch(root, query, caseMode, ignoreGlobs);
});

// ── Worktree ──────────────────────────────────────────────────────────────────
app.post('/worktree', (c) => handleCreateWorktree(c.req.raw));
app.post('/worktree/remove', (c) => handleRemoveWorktree(c.req.raw));

// ── Telegram ──────────────────────────────────────────────────────────────────
// Mapped onto the agent's first Telegram channel; the token is write-only.
app.get('/telegram/settings', () => Response.json(telegramSettingsView(), { headers: corsHeaders }));
// The legacy Telegram form adds owner chats — an owner change, held to the
// same bar as the agent's own settings (agent/routes.ts).
app.put('/telegram/settings', ownerOnly, async (c) => {
  const body = await c.req.raw.json().catch(() => ({}));
  const res = await applyTelegramSettings(body);
  return Response.json(res, { status: res.ok ? 200 : 400, headers: corsHeaders });
});

// ── Deepgram ──────────────────────────────────────────────────────────────────
// API keys are write-only, like the Telegram token: any localhost caller (the
// agent's own shell included) can read these GETs. An empty key on PUT keeps
// the saved one; `clearApiKey: true` removes it.
app.get('/deepgram/settings', () => Response.json(deepgramSettingsView(), { headers: corsHeaders }));
app.put('/deepgram/settings', async (c) => {
  const body = await c.req.raw.json().catch(() => ({}));
  return Response.json(applyDeepgramSettings(body), { headers: corsHeaders });
});
app.get('/voice/settings', () => Response.json({ ...voiceSettingsView(), speedRange: SPEED_RANGE }, { headers: corsHeaders }));
app.put('/voice/settings', async (c) => {
  const body = await c.req.raw.json().catch(() => ({}));
  applyVoiceSettings(body && typeof body === 'object' ? body : {});
  return Response.json({ ok: true }, { headers: corsHeaders });
});
app.get('/elevenlabs/voices', async () => {
  try {
    return Response.json({ voices: await listElevenLabsVoices() }, { headers: corsHeaders });
  } catch (err) {
    const msg = err instanceof Error ? err.message : String(err);
    return Response.json({ voices: [], error: msg }, { status: 502, headers: corsHeaders });
  }
});
app.get('/deepgram/voices', async () => {
  try {
    return Response.json({ voices: await listAuraVoices() }, { headers: corsHeaders });
  } catch (err) {
    const msg = err instanceof Error ? err.message : String(err);
    return Response.json({ voices: [], error: msg }, { status: 502, headers: corsHeaders });
  }
});
app.post('/deepgram/transcribe', async (c) => {
  try {
    const buf = new Uint8Array(await c.req.raw.arrayBuffer());
    if (buf.byteLength === 0) {
      return Response.json({ error: 'empty audio body' }, { status: 400, headers: corsHeaders });
    }
    const { transcript, detectedLanguage, durationSec } = await transcribeAudioBuffer(buf);
    return Response.json({ transcript, detectedLanguage, durationSec }, { headers: corsHeaders });
  } catch (err) {
    const msg = err instanceof Error ? err.message : String(err);
    return Response.json({ error: msg }, { status: 500, headers: corsHeaders });
  }
});

// ── Tailscale Funnel ───────────────────────────────────────────────────────────
app.get('/tailscale/settings', () => {
  const settings = loadTailscaleSettings();
  const available = isTailscaleAvailable();
  const hostname = available ? getTailscaleHostname() : null;
  const status = available ? getFunnelStatus() : { active: false, ports: [] };
  return Response.json({
    funnelEnabled: settings.funnelEnabled,
    available,
    hostname,
    funnelActive: status.active,
    funnelPorts: status.ports,
    funnelUrl: settings.funnelEnabled && hostname ? `https://${hostname}` : null,
  }, { headers: corsHeaders });
});
app.put('/tailscale/settings', async (c) => {
  const body = await jsonObject<{ funnelEnabled?: boolean }>(c);
  if (!body) return badBody();
  const enabled = !!body.funnelEnabled;
  let error: string | null = null;
  if (enabled) {
    const res = enableFunnel(PORT);
    if (!res.ok) error = res.error;
  } else {
    const res = disableFunnel();
    if (!res.ok && isTailscaleAvailable()) error = res.error;
  }
  // Persist intent even if the CLI call fails so the UI reflects the user's
  // choice and we can surface the underlying error.
  saveTailscaleSettings({ funnelEnabled: enabled && !error });
  const hostname = isTailscaleAvailable() ? getTailscaleHostname() : null;
  const status = isTailscaleAvailable() ? getFunnelStatus() : { active: false, ports: [] };
  return Response.json({
    ok: !error,
    error,
    funnelEnabled: enabled && !error,
    available: isTailscaleAvailable(),
    hostname,
    funnelActive: status.active,
    funnelPorts: status.ports,
    funnelUrl: enabled && !error && hostname ? `https://${hostname}` : null,
  }, { status: error ? 400 : 200, headers: corsHeaders });
});

// ── Preferences ───────────────────────────────────────────────────────────────
app.get('/preferences', () => Response.json(loadPreferences(), { headers: corsHeaders }));
app.put('/preferences', async (c) => {
  const body = await jsonObject(c);
  if (!body) return badBody();
  const before = 'defaultModels' in body ? getDefaultModels() : null;
  updatePreferences(body);
  if (before) void applyDefaultModels(before);
  return Response.json({ ok: true }, { headers: corsHeaders });
});

// ── Terminal shell (Windows only; macOS/Linux use $SHELL) ─────────────────────
app.get('/terminal-shells', () => Response.json({
  platform: process.platform,
  shells: process.platform === 'win32' ? listWindowsShells() : [],
}, { headers: corsHeaders }));

// ── Keyboard shortcuts (user overrides; defaults live in the frontend) ──────────
app.get('/keybindings', () => Response.json(loadKeybindings(), { headers: corsHeaders }));
app.put('/keybindings', async (c) => {
  // PUT replaces the whole overrides map (not a merge) so removing a key on the
  // client genuinely deletes the override. The body is the full overrides
  // object: command id → chord, or null to force-unbind.
  const body = await jsonObject<Record<string, string | null>>(c);
  if (!body || !Object.values(body).every((v) => v === null || typeof v === 'string')) {
    return Response.json({ error: 'Body must map command ids to a chord string or null' }, { status: 400, headers: corsHeaders });
  }
  saveKeybindings(body);
  broadcastKeybindings(body);
  return Response.json({ ok: true }, { headers: corsHeaders });
});

// ── Claude hooks (read/write ~/.claude/settings.json and project) ──────────────
app.get('/claude-hooks', (c) => {
  const url = new URL(c.req.url);
  const scope = (url.searchParams.get('scope') || 'global') as 'global' | 'project';
  const cwd = url.searchParams.get('cwd') || undefined;
  try {
    const result = readClaudeHooks(scope, cwd);
    return Response.json(result, { headers: corsHeaders });
  } catch (e) {
    return Response.json({ error: String(e) }, { status: 400, headers: corsHeaders });
  }
});
app.put('/claude-hooks', async (c) => {
  const body = await jsonObject<{ scope?: 'global' | 'project'; cwd?: string; hooks?: ClaudeHooks }>(c);
  if (!body) return badBody();
  try {
    const result = writeClaudeHooks(body.scope || 'global', body.cwd, body.hooks || {});
    return Response.json({ ok: true, ...result }, { headers: corsHeaders });
  } catch (e) {
    return Response.json({ error: String(e) }, { status: 400, headers: corsHeaders });
  }
});

// ── LSP ────────────────────────────────────────────────────────────────────────
app.get('/lsp/languages', () => Response.json(supportedLanguages(), { headers: corsHeaders }));

// ── Debug (CDP) ──────────────────────────────────────────────────────────────────
app.get('/debug/targets', async (c) => {
  const url = new URL(c.req.url);
  const host = url.searchParams.get('host') || '127.0.0.1';
  const port = parseInt(url.searchParams.get('port') || '9229', 10);
  const targets = await discoverTargets(host, port);
  return Response.json(targets, { headers: corsHeaders });
});
app.post('/debug/connect', async (c) => {
  // An empty body connects to the default target (127.0.0.1:9229).
  const body = await jsonObject(c) ?? {};
  const host = (body.host as string) || '127.0.0.1';
  const port = (body.port as number) || 9229;
  const targetId = body.targetId as string | undefined;
  const conn = await connectToTarget(host, port, targetId);
  if (!conn) return Response.json({ error: 'Failed to connect' }, { status: 502, headers: corsHeaders });
  return Response.json({ connectionId: conn.id, host: conn.host, port: conn.port, targetId: conn.targetId }, { headers: corsHeaders });
});
app.post('/debug/disconnect', async (c) => {
  const body = await jsonObject(c);
  if (!body) return badBody();
  const connectionId = body.connectionId as string;
  if (connectionId) disconnectTarget(connectionId);
  return Response.json({ ok: true }, { headers: corsHeaders });
});

// ── API docs ──────────────────────────────────────────────────────────────────
// Swagger UI mounted on the bridge itself, so it lives on the same port as the
// API (default 3111) at `/docs`. The spec's server URL is pinned to the live
// bridge port at request time. (`server` is initialized further below; the
// closure only reads it once a request arrives, well after startup.)
app.route('/docs', createDocsApp(() => server.port, () => app));
app.post('/ui-log', async (c) => {
  try {
    const body = await c.req.raw.json() as { msg: string };
    log(`[UI] ${body.msg}`);
  } catch {}
  return Response.json({ ok: true }, { headers: corsHeaders });
});

// Diagnostic snapshot of a session's runtime state. Registered last so the
// static `/debug/targets` route wins (Hono prefers static over `:param`).
app.get('/debug/:sessionId', (c) => {
  const id = c.req.param('sessionId');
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
    frontendClientsCount: frontendClients.size,
    subscribedCount: [...subscriptions.values()].filter(subs => subs.has(id)).length,
  }, { headers: corsHeaders });
});

// ── Bridge-to-bridge (peers, pairing) ───────────────────────────────────────

// Project replication. Same trust as /peer/tools: a real loopback/SSH
// connection, a write pairing, and the sender's identity.
app.post('/peer/projects', loopbackOnly('Peer operations require a local or SSH connection'), async (c) => {
  try {
    const body = await c.req.raw.json() as { protocolVersion?: number; targetHostId?: string; source?: { hostId?: string } };
    pairings.authorizeWrite(c.req.raw, body.source?.hostId);
    const local = getHostIdentity();
    if (body.protocolVersion !== local.protocolVersion || body.targetHostId !== local.hostId) {
      return Response.json({ error: 'Target host identity mismatch or incompatible protocol' }, { status: 409, headers: corsHeaders });
    }
    return Response.json(handlePeerProjects(body as Parameters<typeof handlePeerProjects>[0]), { headers: corsHeaders });
  } catch (error: any) {
    return Response.json({ error: error.message }, { status: 403, headers: corsHeaders });
  }
});

app.post('/peer/tools', async (c) => {
  const req = c.req.raw;
  try { pairings.authorize(req, await req.clone().json()); }
  catch (error: any) { return Response.json({ error: error.message }, { status: 403, headers: corsHeaders }); }
  return createPeerHandler(getHostIdentity, peerReceipts, executeLocalMcpTool)(req, peerAddress(c));
});

// Enrollment mutates trust/configuration, so it requires a real loopback/SSH
// connection, not merely a localhost Host header or a mobile bearer token.
const pairingGate = loopbackOnly('Pairing requires a local or SSH connection');

/** Pairing bodies are small JSON objects; anything else is refused before parsing. */
async function readPairingBody(req: Request): Promise<{ body: unknown } | { error: Response }> {
  if (!req.headers.get('content-type')?.startsWith('application/json')) return { error: new Response('JSON POST required', { status: 405 }) };
  const raw = await req.text();
  if (raw.length > 16_384) return { error: new Response('Pairing request too large', { status: 413 }) };
  return { body: JSON.parse(raw) };
}

app.post('/remotes/:id/pair', pairingGate, async (c) => {
  try {
    const read = await readPairingBody(c.req.raw);
    if ('error' in read) return read.error;
    return Response.json(await pairings.pair(c.req.param('id'), read.body as any), { headers: corsHeaders });
  } catch (error: any) { return Response.json({ error: error.message }, { status: 400, headers: corsHeaders }); }
});
app.post('/peer/pair/:step{prepare|configure|commit|cancel}', pairingGate, async (c) => {
  try {
    const read = await readPairingBody(c.req.raw);
    if ('error' in read) return read.error;
    return Response.json(await pairings.receive(c.req.param('step') as any, read.body as any), { headers: corsHeaders });
  } catch (error: any) { return Response.json({ error: error.message }, { status: 400, headers: corsHeaders }); }
});
app.delete('/pairings/:id{[a-f0-9-]+}', pairingGate, async (c) => {
  try { return Response.json(await pairings.unpair(c.req.param('id')), { headers: corsHeaders }); }
  catch (error: any) { return Response.json({ error: error.message }, { status: 400, headers: corsHeaders }); }
});

// SSH tunnels to remotes: the bridge runs them on its host and the window
// connects to the returned port directly. They spawn processes and open
// ports, so only a real loopback connection may drive them.
app.use('/remote-tunnels/*', loopbackOnly('Tunnels require a local connection'));
app.route('/', remoteTunnelsApi);

// ── Plugins ─────────────────────────────────────────────────────────────────
// Sideloaded plugins (`~/.codiby/plugins/<id>/`): the manifest list for the
// frontend loader, and the routes and static assets each plugin registers.
app.get('/plugins', () => new Response(JSON.stringify(pluginHost.getPluginListEntries()), {
  headers: { 'Content-Type': 'application/json', ...corsHeaders },
}));
app.all('/plugins/*', async (c) => {
  const resp = await pluginHost.dispatch(c.req.raw, new URL(c.req.url));
  return resp ?? c.notFound();
});

// ── Mobile pairing ──────────────────────────────────────────────────────────
// The page asking must be the desktop UI itself: the token is the key to
// everything owner-verified, and a localhost CLI (the agent's own shell among
// them) could otherwise read it with one curl and present it.
app.get('/mobile/pair', localUiOnly, () => handleMobilePair());
app.post('/mobile/pair/regenerate', localUiOnly, async () => {
  const res = await handleMobilePairRegenerate();
  // Kick already-authenticated WebSockets so they reconnect with the new
  // token. Localhost clients (the desktop UI) bypass auth and reconnect
  // transparently; remote clients (mobile) will fail re-auth until they
  // re-pair via QR.
  for (const ws of [...frontendClients]) {
    try { ws.close(4401, 'Token rotated'); } catch {}
  }
  for (const tp of trackedProcesses.values()) {
    for (const ws of [...tp.viewers]) {
      try { ws.close(4401, 'Token rotated'); } catch {}
    }
  }
  return res;
});
app.post('/mobile/notify-test', (c) => handleMobileNotifyTest(c.req.raw));

// ── WebSocket upgrades ──────────────────────────────────────────────────────

// Single multiplexed frontend WebSocket.
app.get('/ws', (c) => {
  // Capture where this client actually is at upgrade time: the socket peer
  // says whether their browser runs on this machine, and the Host header
  // says what name they reached us under. Both are gone by the time the
  // `websocket.open` handler runs, so they ride along in `data`. See
  // network/client-origin.ts for what the agent does with it.
  const origin = describeClientOrigin(peerAddress(c), c.req.header('host') ?? null, c.req.raw.headers);
  return upgradeWebSocket(c, { type: 'frontend', origin });
});

// Phone agent — the Android app dials in so agents can read and drive the
// phone. See integrations/phone.ts.
app.get('/phone/ws', (c) => upgradeWebSocket(c, { type: 'phone' }));

// Legacy per-session browser WebSocket. Remote sessions connect to their
// remote bridge's own /browser/ws directly through the tunnel, so this is
// local-only now.
app.get('/browser/ws/:sessionId', (c) => {
  const sessionId = c.req.param('sessionId');
  if (!sessions.get(sessionId)) return new Response('Session not found', { status: 404 });
  return upgradeWebSocket(c, { type: 'browser', sessionId });
});

// Voice mode: mic audio in, spoken replies out; see integrations/voice.ts.
app.get('/voice/ws/:sessionId', (c) => {
  const sessionId = c.req.param('sessionId');
  if (!sessions.has(sessionId)) return new Response('Session not found', { status: 404 });
  return upgradeWebSocket(c, { type: 'voice', sessionId });
});

// Composer dictation: PCM16 in, live transcript out; see integrations/dictation.ts.
app.get('/dictation/ws', (c) => upgradeWebSocket(c, { type: 'dictation', sampleRate: parseSampleRate(c.req.query('sample_rate') ?? null) }));

// Language server proxy.
app.get('/lsp/ws/:sessionId/:languageId', (c) => upgradeWebSocket(c, {
  type: 'lsp', sessionId: c.req.param('sessionId'), languageId: c.req.param('languageId'),
}));

// Chrome DevTools Protocol relay.
app.get('/debug/ws/:connectionId{.+}', (c) => {
  const connectionId = c.req.param('connectionId');
  if (!getConnection(connectionId)) return new Response('Debug connection not found', { status: 404 });
  return upgradeWebSocket(c, { type: 'cdp', connectionId });
});

app.notFound(() => new Response('Not found', { status: 404 }));

// A handler that throws answers JSON, like the handlers' own errors: 400 when
// the body wasn't JSON, 500 otherwise.
app.onError((err, c) => {
  if (err instanceof SyntaxError) return Response.json({ error: 'Request body must be JSON' }, { status: 400, headers: corsHeaders });
  logError(`[http] ${c.req.method} ${c.req.path} failed: ${err instanceof Error ? err.stack || err.message : err}`);
  return Response.json({ error: err instanceof Error ? err.message : String(err) }, { status: 500, headers: corsHeaders });
});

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

  // -------------------------------------------------------------------------
  // WebSocket handlers
  // -------------------------------------------------------------------------

  websocket: {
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
        ws.send(JSON.stringify({ type: 'sessions', sessions: buildFullSessionList() }));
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
  },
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
process.on('SIGINT', () => { try { unlinkSync(PORT_FILE); } catch {}; process.exit(0); });
process.on('SIGTERM', () => { try { unlinkSync(PORT_FILE); } catch {}; process.exit(0); });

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
startPairingMaintenance(server.port!, broadcastRemoteList);
// interruptSession: a targeted run (one aimed at an existing session such as
// the agent's) is timed out or cancelled by stopping its turn, not the session.
configureAutomationRunner({ port: server.port!, sendMessage: sendMessageToSession, broadcastSessionList, interruptSession });
startAutomationScheduler();
// Inbox sources: Slack in real time over Socket Mode, PRs polled with gh.
{
  const toWindows = (msg: Record<string, unknown>) => {
    const data = JSON.stringify(msg);
    for (const ws of frontendClients) { try { ws.send(data); } catch {} }
  };
  setInboxBroadcaster(toWindows);
  // Project replication between paired bridges.
  setProjectSyncStore(loadPreferences, (p) => { savePreferences(p); broadcastPreferences(p); });
  startProjectSync();
  // The bridge owns the window's SSH tunnels: drop control sockets a previous
  // run left behind, or the next master can't bind its socket.
  cleanupStaleControlSockets();
  setSlackBroadcaster(toWindows);
  pruneInbox();
  startSlack();
  startPullRequestPolling();
}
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
