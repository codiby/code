/**
 * Codiby Code Client — one WebSocket per bridge. There is always a LOCAL
 * connection (to the bun sidecar) plus one DIRECT connection per remote,
 * reached through an SSH tunnel that the Electron main process owns. The
 * client routes each session's REST/WS to the connection its remote belongs
 * to. All state lives on the bridges; the client is a stateless viewer.
 */
import { getNative, isNative } from './native';
import { Conn } from './conn';
import { mergeSessionsByOwner } from './merge-sessions';
import { emptyProgress } from './requirements';
import type {
  Requirement,
  RequirementEvent,
  RequirementProgress,
  RequirementProposal,
  RequirementsSnapshot,
} from './requirements';

/** What voice mode is doing for a session (see core/integrations/voice.ts). */
export type VoiceActivity = 'off' | 'listening' | 'speaking';

export async function resolveServerUrl(): Promise<string> {
  const native = (typeof window !== 'undefined') ? window.codiby : null;
  if (native) {
    try {
      const port = await native.invoke<number>('get_bridge_port');
      return `http://localhost:${port}`;
    } catch (e) {
      console.error('Bridge server not found:', e);
    }
  }
  // Mobile / browser case — use the same origin we were loaded from when
  // running outside the desktop app. Falls back to PUBLIC_CLAUDE_SERVER_URL
  // or :3111.
  if (typeof window !== 'undefined' && window.location?.origin && window.location.protocol.startsWith('http')) {
    return window.location.origin;
  }
  return (import.meta as any).env?.PUBLIC_CLAUDE_SERVER_URL || 'http://localhost:3111';
}

// ---------------------------------------------------------------------------
// Claude-hook shapes — re-declared here (instead of imported from server/)
// so the frontend bundle doesn't drag server-side modules in. Must stay in
// lock-step with server/claude-settings.ts.

export type HookScope = 'global' | 'project';

export type HookEvent =
  | 'PreToolUse'
  | 'PostToolUse'
  | 'UserPromptSubmit'
  | 'Notification'
  | 'Stop'
  | 'SubagentStop'
  | 'PreCompact'
  | 'SessionStart'
  | 'SessionEnd';

export interface HookCommand {
  type: 'command';
  command: string;
  timeout?: number;
}

export interface HookEntry {
  matcher?: string;
  hooks: HookCommand[];
}

export type ClaudeHooks = Partial<Record<HookEvent, HookEntry[]>>;

// ---------------------------------------------------------------------------
// MCP servers
// ---------------------------------------------------------------------------

export type McpServerType = 'stdio' | 'http' | 'sse' | 'sdk' | 'unknown';
export type McpServerScope = 'user' | 'project';

/** One row in the MCP manager. `source` distinguishes bridge built-ins (not
 *  removable) from user/project config entries. */
export interface McpServerView {
  name: string;
  type: McpServerType;
  url?: string;
  command?: string;
  args?: string[];
  source: McpServerScope | 'builtin';
  removable: boolean;
}

/** Payload for adding a server. Only the fields for the chosen `type` are read
 *  server-side. */
export interface McpServerInput {
  scope: McpServerScope;
  name: string;
  type: 'stdio' | 'http' | 'sse';
  command?: string;
  args?: string[];
  env?: Record<string, string>;
  url?: string;
  headers?: Record<string, string>;
  /** Required when scope is 'project' — the session cwd whose .mcp.json to write. */
  cwd?: string;
}

// ---------------------------------------------------------------------------
// Automations — prompts the bridge runs on a cron, without an open session.
//
// Mirrors packages/core/database/schema.ts (`automations`, `automation_runs`)
// and the zod input schema in packages/core/automation/types.ts. Timestamps are
// epoch millis; every nullable column is `| null` rather than optional, because
// the server always serialises the full row.
// ---------------------------------------------------------------------------

export type AutomationPermissionMode = 'default' | 'acceptEdits' | 'bypassPermissions' | 'plan';
export type AutomationEffort = 'low' | 'medium' | 'high' | 'xhigh' | 'max';
export type AutomationRunStatus =
  | 'scheduled' | 'running' | 'succeeded' | 'failed' | 'timed_out' | 'cancelled' | 'skipped';
export type AutomationRunTrigger = 'scheduled' | 'manual' | 'webhook';
/** `cron` fires on a schedule; `webhook` only when its endpoint is POSTed to;
 *  `once` a single time at `runAt`, after which it disables itself. */
export type AutomationTriggerType = 'cron' | 'webhook' | 'once';

/** Set on rows a feature owns (the agent's heartbeat, reminders): read-only here. */
export interface AutomationManagedInfo {
  by: string;
  kind: string;
  label: string;
  /** Deleting it here is allowed (a reminder: delete = cancel). */
  deletable?: boolean;
  /** Where to edit it instead, e.g. "Agent › Heartbeat". */
  editHint?: string;
}

export interface Automation {
  id: string;
  name: string;
  description: string | null;
  triggerType: AutomationTriggerType;
  /** Null for webhook automations, which have no schedule. */
  cronExpression: string | null;
  timezone: string;
  enabled: boolean;
  prompt: string;
  cwd: string;
  provider: string;
  model: string | null;
  permissionMode: AutomationPermissionMode;
  effort: AutomationEffort | null;
  concurrencyPolicy: 'skip';
  maxRuntimeMs: number | null;
  /** When the scheduler will fire next; null while disabled. */
  nextRunAt: number | null;
  /** One-shot automations: when it fires (kept after it ran, for the record). */
  runAt: number | null;
  /** Runs inside this existing session instead of a fresh one. Its folder,
   *  provider, model and permissions then come from the session. */
  targetSessionId: string | null;
  /** Display name of the target session, null when it no longer exists. */
  targetSessionName: string | null;
  managed: AutomationManagedInfo | null;
  createdAt: number;
  updatedAt: number;
  deletedAt: number | null;
}

export interface AutomationRun {
  id: string;
  automationId: string;
  automationName: string;
  /** The session the run spawned — null until it starts, or if it was skipped. */
  sessionId: string | null;
  trigger: AutomationRunTrigger;
  scheduledFor: number | null;
  status: AutomationRunStatus;
  startedAt: number | null;
  finishedAt: number | null;
  durationMs: number | null;
  resultText: string | null;
  error: string | null;
  stopReason: string | null;
  costUsd: number | null;
  inputTokens: number | null;
  outputTokens: number | null;
  createdAt: number;
}

/** Payload for POST /automations. PATCH takes any subset of the same fields. */
export interface AutomationInput {
  name: string;
  description?: string | null;
  triggerType?: AutomationTriggerType;
  /** Required for cron automations; omitted (or null) for webhook ones. */
  cronExpression?: string | null;
  /** Required for one-shot automations (epoch millis). */
  runAt?: number | null;
  /** Continue this session instead of spawning one; `cwd` is then optional. */
  targetSessionId?: string | null;
  timezone?: string;
  enabled?: boolean;
  prompt: string;
  cwd?: string;
  provider?: string;
  model?: string | null;
  permissionMode?: AutomationPermissionMode;
  effort?: AutomationEffort | null;
  maxRuntimeMs?: number | null;
}

// ---------------------------------------------------------------------------
// Skills (markdown skill docs across claude / opencode / .agent conventions)
// ---------------------------------------------------------------------------

export type SkillScope = 'user' | 'project';
export type SkillSource = 'claude' | 'opencode' | 'agent';
export type SkillFormat = 'dir' | 'file';

/** Summary shape returned by the list endpoint. */
export interface SkillSummary {
  id: string;
  name: string;
  source: SkillSource;
  scope: SkillScope;
  format: SkillFormat;
  description: string;
  allowedTools: string[];
  path: string;
}

/** Full skill (detail read) — adds the raw markdown and the body-after-frontmatter. */
export interface SkillDetail extends SkillSummary {
  content: string;
  body: string;
}

/** Payload for creating a skill. */
export interface SkillCreateInput {
  name: string;
  description?: string;
  body?: string;
  content?: string;
  source?: SkillSource;
  format?: SkillFormat;
  allowedTools?: string[];
}

/** Payload for updating a skill (field-level patch, or full `content` replace). */
export interface SkillUpdateInput {
  name?: string;
  description?: string;
  body?: string;
  content?: string;
  allowedTools?: string[];
}

// ---------------------------------------------------------------------------
// Agent memory (global instruction files + Claude's per-project auto-memory)
// ---------------------------------------------------------------------------

export type MemoryProvider = 'claude' | 'codex' | 'opencode';

export interface UserMemoryInfo {
  provider: MemoryProvider;
  path: string;
  exists: boolean;
  hash: string | null;
  size: number;
  mtime: number | null;
}

export interface MemoryFileInfo {
  name: string;
  path: string;
  hash: string;
  size: number;
  mtime: number;
  type: string | null;
  description: string | null;
}

export interface ProjectMemoryInfo {
  slug: string;
  /** Pairs the same repo across hosts — the normalized git remote, else the folder name. */
  key: string;
  name: string;
  path: string | null;
  dir: string;
  files: MemoryFileInfo[];
}

export interface HostMemory {
  hostname: string;
  shareAcrossProviders: boolean;
  user: UserMemoryInfo[];
  projects: ProjectMemoryInfo[];
}

export type MemoryTarget =
  | { scope: 'user'; provider: MemoryProvider }
  | { scope: 'project'; slug: string; name: string };

// ---------------------------------------------------------------------------
// Mobile auth token (bearer token used by phones on the LAN)
// ---------------------------------------------------------------------------

let _authToken: string | null = null;

/** Set (or clear) the bearer token sent with every HTTP/WS call. */
export function setAuthToken(token: string | null): void {
  _authToken = token && token.length > 0 ? token : null;
}

export function getAuthToken(): string | null {
  return _authToken;
}

/** Append `t=<token>` to a URL string when an auth token is set. */
function withToken(url: string): string {
  if (!_authToken) return url;
  const sep = url.includes('?') ? '&' : '?';
  return `${url}${sep}t=${encodeURIComponent(_authToken)}`;
}

// ---------------------------------------------------------------------------
// Active remote — set by the UI when the focused session lives on a remote.
// Session-agnostic endpoints (file browse, git, search, …) are re-pointed at
// the remote's DIRECT tunnel base (see `ClaudeClient.remoteUrl`) instead of
// the local bun bridge. Endpoints that resolve the remote from their own state
// (`/sessions/*`) route via the session's connection; `/remotes/*` stay local.
// ---------------------------------------------------------------------------

let _activeRemoteId: string | null = null;

export function setActiveRemoteId(id: string | null): void {
  _activeRemoteId = id && id.length > 0 ? id : null;
}

/** Build fetch init with Authorization header when a token is set. */
function authedInit(init?: RequestInit): RequestInit {
  if (!_authToken) return init || {};
  const headers = new Headers(init?.headers || {});
  if (!headers.has('Authorization')) headers.set('Authorization', `Bearer ${_authToken}`);
  return { ...(init || {}), headers };
}

/** Fetch wrapper that injects the bearer token on the way out. */
async function authedFetch(input: string, init?: RequestInit): Promise<Response> {
  return fetch(withToken(input), authedInit(init));
}

export type MessageRole = 'user' | 'assistant' | 'system';

export interface ChatMessage {
  id: string;
  role: MessageRole;
  content: string;
  timestamp: number;
  seq?: number;
  /**
   * Local-only: for notes the UI writes itself (no server `seq`), the highest
   * `seq` in the thread when the note was posted. Sorting places the note right
   * after that message instead of pinning it below everything that arrives later.
   */
  afterSeq?: number;
  images?: { media_type: string; data: string }[];
  toolName?: string;
  toolInput?: unknown;
  isToolResult?: boolean;
  toolUseId?: string;
  toolResult?: ChatMessage;
  /**
   * When this message was produced by a sub-agent (spawned via the Agent
   * tool), this is the `tool_use` id of the parent Agent invocation.
   * `groupMessages()` uses it to nest every sub-agent tool call, tool
   * result, and text bubble inside the Agent card.
   */
  parentToolUseId?: string | null;
  /** SDK agent id of the sub-agent that produced this message (= its task id). */
  agentId?: string | null;
  autoApproved?: boolean;
  isError?: boolean;
  /**
   * Local-only, computed by `groupMessages`: the live state of any ```explain
   * block this message authored — the decisions already answered and the
   * continuations they produced. Derived from later messages rather than
   * stored, so a block keeps its state across a remount or a reload.
   */
  explainParts?: import('./explain').ExplainParts;
  /**
   * Set on assistant messages whose `content` is the model's reasoning
   * summary (Anthropic `thinking` / `redacted_thinking` block). Rendered as
   * a collapsible dim bubble — distinct from regular assistant text.
   */
  isThinking?: boolean;
  /** True when the underlying block was `redacted_thinking` (content is a
   *  placeholder; the real reasoning is encrypted by the API). */
  thinkingRedacted?: boolean;
  /**
   * Local-only flag: this message is the live, still-growing block of the
   * current turn (assistant text or `isThinking` reasoning). While true its
   * `content` is replaced in place on each stream delta and the bubble renders
   * with the "live" look (pulsing sparkle / caret, auto-expanded thinking).
   * Flipped to `false` when the matching permanent block arrives, or frozen in
   * place on interrupt/turn-end. Replaces the old side-channel
   * `partialText`/`partialThinking` strings so streaming content lives in the
   * single `messages` array and never re-anchors to the bottom.
   */
  streaming?: boolean;
  /**
   * Local-only marker for a bubble born as a streaming preview. Unlike
   * `streaming` it survives freezeStreaming, so when an interrupt settles the
   * preview before its permanent server copy arrives (the server commits the
   * preview in its interrupt handler), `onMessage` can still adopt this slot
   * instead of appending a duplicate. Retired on the next user send; never
   * persisted server-side.
   */
  placeholder?: boolean;
  /**
   * Local-only React key. A message can change `id` mid-life: an optimistic
   * user send is replaced by the server's echo, and a streaming block is
   * replaced by its permanent copy when the turn closes. Both are the SAME
   * bubble to the reader, but keying off `id` remounts the node — which tears
   * down its DOM element, taking any running entrance animation and any local
   * component state (an expanded tool card, a scrolled code block) with it.
   *
   * The adopting write carries the original `uiKey` across, so React sees one
   * continuous node. `id` stays authoritative for dedupe and scroll targets.
   */
  uiKey?: string;
  isTerminal?: boolean;
  terminalCommand?: string;
  exitCode?: number;
  /** Set on `isTerminal` messages produced by the `spawn_terminal` SDK tool.
   *  These render inline in the chat (legacy `isTerminal` reattach messages
   *  without this flag stay hidden until opened from the Processes panel). */
  isManagedTerminal?: boolean;
  // Interactive PTY terminal (spawned via /terminal or /t slash command).
  isInteractiveTerminal?: boolean;
  procId?: string;
  terminalExited?: boolean;
  terminalExitCode?: number;
  terminalCwd?: string;
  /** Display name for the terminal — shown as the chat launch chip's
   *  title and as the tab label in the terminals panel. Set by tools
   *  that spawn named terminals so the chat shows "api" instead of the
   *  full command. */
  terminalName?: string;
  costUsd?: number;
  durationMs?: number;
  usage?: { input_tokens: number; output_tokens: number };
  /**
   * Local-only flag for user messages typed while a turn was still streaming.
   * Rendered as a faded "queued" bubble in the message list; flipped to
   * `false` (or stripped) when the queue drains and the message ships.
   */
  isPending?: boolean;
  /**
   * Local-only delivery lifecycle for user messages composed while the session
   * was not connected (remote bridge offline / runtime stopped). `'sending'`
   * shows a loader while we wait for the session to reconnect and accept it;
   * `'failed'` is set when the delivery timeout elapses, surfacing a Retry
   * button. Undefined once the message ships normally.
   */
  deliveryStatus?: 'sending' | 'failed';
  /**
   * Agent session only, set server-side: the channel a user message arrived
   * on (Telegram, WhatsApp, webhook…). Rendered as a "via …" badge; untrusted
   * messages (someone other than the owner) get a warning tint.
   */
  source?: { channelType: string; channelId: string; peerName?: string; trusted: boolean };
}

/** A user message waiting in the server's `ProviderSessionBase` turn queue. */
export interface QueuedMessage {
  id: string;
  content: string;
  images?: { media_type: string; data: string }[];
  timestamp: number;
  source?: { channelType: string; channelId: string; peerName?: string; trusted: boolean };
}

/**
 * A terminal as a first-class resource. Fetched from
 * `GET /sessions/:id/terminals` on connect and kept in sync via the
 * `terminal_created` / `terminal_removed` broadcasts. The terminals dock
 * renders straight from a list of these — terminals are no longer inferred
 * from chat messages. `id === procId`.
 */
export interface TerminalInfo {
  id: string;
  procId: string;
  sessionId: string;
  command: string;
  cwd: string;
  cols: number;
  rows: number;
  startedAt: number;
  exitCode: number | null;
  kind: 'oneshot' | 'pty';
  label?: string;
  terminalName?: string;
}

export interface PermissionRequest {
  requestId: string;
  toolName: string;
  displayName?: string;
  description?: string;
  input: Record<string, unknown>;
  title?: string;
}

/** Mirrors core's `InboxItem` (packages/core/inbox/store.ts). */
export interface InboxItem {
  id: string;
  source: 'slack' | 'pr';
  kind: string;
  title: string;
  body: string;
  context: Record<string, unknown>;
  url: string | null;
  occurredAt: number;
  readAt: number | null;
  doneAt: number | null;
}
export interface SlackStatus {
  state: 'off' | 'connecting' | 'connected' | 'error';
  error?: string;
  user?: string;
  team?: string;
  teamUrl?: string;
}
/** The connection a Slack item came through: a project id, or `default`. */
export const slackConnectionOf = (item: { context: Record<string, unknown> }) => String(item.context.connectionId ?? 'default');
export interface SlackLiveMessage { connectionId?: string; channel: string; threadTs: string | null; message: SlackThreadMessage }
export interface SlackReaction { name: string; count: number; mine: boolean; unicode?: string; url?: string }
export interface SlackThreadMessage { user: string; name: string; text: string; markdown?: string; ts: string; mine: boolean; bot?: boolean; reactions?: SlackReaction[]; root?: boolean; avatar?: string }
export interface SlackLiveReaction { connectionId: string; channel: string; ts: string; name: string; added: boolean; mine: boolean; unicode?: string; url?: string }
export interface EmojiMatch { name: string; unicode?: string; url?: string }

/** Mirrors core's `OverviewResponse` (packages/core/stats/overview.ts). */
export interface OverviewStats {
  days: string[];
  tokensByProvider: Record<string, number[]>;
  spend: { total: number; previous: number; daily: number[] };
  sessions: { active: number; previous: number; daily: number[] };
  lines: { additions: number; deletions: number; daily: number[] } | null;
  prs: { merged: number; opened: number; daily: number[] } | null;
  perSession: Record<string, { branch: string | null; additions: number; deletions: number }>;
}

export interface SessionInfo {
  id: string;
  name: string;
  cwd: string;
  created_at: number;
  /** Last meaningful activity (message, archive toggle, rename). Used to
   *  sort the archived list "most recent first". */
  updated_at: number;
  /** When the user last sent a message (or `created_at` if never) — the
   *  session-list order. Absent on bridges older than the field. */
  last_sent_at?: number;
  /** UI lifecycle: 'open' tabs are visible, 'archived' are hidden. */
  status: 'open' | 'archived';
  /** Live process state for the underlying provider (Claude/Codex/etc). */
  runtime_status: 'starting' | 'running' | 'stopped';
  ready: boolean;
  claude_session_id: string | null;
  ws_url: string;
  saved_commands: string[];
  model: string | null;
  /** Model inherited from this session's host/provider settings. */
  provider_default_model?: string | null;
  permission_mode: string;
  /** Reasoning-effort level. Null/absent → provider default. */
  effort?: string | null;
  provider?: string;
  /** Remote workstation this session lives on (null = local). */
  remoteId?: string | null;
  /** Display color of the remote (drives tab tint). */
  remoteColor?: string | null;
  /** Display name of the remote (shown in tooltips / labels). */
  remoteName?: string | null;
  /** Throwaway session: archived after this many ms without activity. */
  disposable_ttl_ms?: number | null;
  /** Workspace folders besides `cwd` (see the `ui_*_working_directory` tools). */
  additional_directories?: string[];
}

export interface SessionInitInfo {
  tools: string[];
  cwd: string;
  version: string;
  slashCommands: string[];
  model: string;
  permissionMode: string;
}

/**
 * Provider-side descriptor for one selectable model. Streamed in via the
 * `supported_models` WS message once the live session has reported its
 * available models; consumed by the model picker.
 */
export interface SupportedModel {
  id: string;
  label: string;
  description?: string;
}

/** A sub-agent / workflow / shell task the provider runs for a session
 *  (Claude Agent SDK task_* events, folded server-side in session/tasks.ts). */
export interface SubagentTask {
  taskId: string;
  toolUseId: string | null;
  taskType: string;
  description: string;
  subagentType: string | null;
  workflowName: string | null;
  prompt: string | null;
  status: 'pending' | 'running' | 'paused' | 'completed' | 'failed' | 'stopped' | 'killed';
  backgrounded: boolean;
  spawnDepth: number;
  startedAt: number;
  endedAt: number | null;
  totalTokens: number;
  toolUses: number;
  durationMs: number;
  lastToolName: string | null;
  progress: string | null;
  summary: string | null;
  error: string | null;
}

/** One agent inside a workflow task, read by the bridge from the SDK's
 *  transcript files (packages/core/session/workflow-agents.ts). */
export interface WorkflowAgent {
  agentId: string;
  label: string;
  phase: string | null;
  status: 'running' | 'completed' | 'stopped';
  startedAt: number | null;
  endedAt: number | null;
  toolUses: number;
  outputTokens: number;
  lastToolName: string | null;
  lastText: string | null;
  summary: string | null;
}

export interface WorkflowAgentMessages {
  agent: WorkflowAgent | null;
  /** The brief the workflow gave the agent (not repeated in `messages`). */
  prompt: string | null;
  messages: ChatMessage[];
  /** Messages in the whole transcript; `seq` runs 1…total. */
  total: number;
  /** Only the newest ones were sent. */
  truncated: boolean;
  /** `after_seq` fell before what the bridge keeps: replace, don't append. */
  gap: boolean;
}

export interface SessionState {
  messages: ChatMessage[];
  /** Sub-agent tasks by id — the Agents panel. */
  tasks?: Record<string, SubagentTask>;
  /** Snapshot sent for a `lite` subscription: no history (`messages` is empty
   *  and means nothing), just the flags the sidebar needs. */
  lite?: boolean;
  partialText: string;
  /**
   * Live-streaming thinking text. Updates with each `partial_thinking` WS
   * event as Claude reasons; cleared when the matching permanent
   * `isThinking` ChatMessage arrives or the turn ends. Rendered as a
   * transient italic bubble that morphs into the persisted ThinkingBubble.
   */
  partialThinking: string;
  isStreaming: boolean;
  isCompacting?: boolean;
  /** Set by the server when the previous turn died without onTurnComplete. */
  wasInterrupted: boolean;
  permRequest: PermissionRequest | null;
  initInfo: SessionInitInfo | null;
  /** Live model list for the picker. Empty until the provider reports in. */
  supportedModels: SupportedModel[];
  /** User messages currently waiting in the server's turn queue. */
  queuedMessages?: QueuedMessage[];
  // UI state
  input: string;
  inputHistory: string[];
  /** Open editor tabs (VSCode-style). At most one is a `preview` tab, which is
   *  replaced when the next file opens unless pinned (double-click) or modified.
   *  `content` is the on-disk/last-saved baseline; live unsaved edits live in
   *  Monaco and a host-side buffer. UI-only — preserved across server merges. */
  editorTabs: { path: string; content: string; line?: number; column?: number; dirty: boolean; preview: boolean; readOnly?: boolean; deleted?: boolean; image?: boolean }[];
  /** Path of the revealed editor tab, or null when none is open. */
  activeEditorPath: string | null;
  /** Unified "reveal this tab" signal for the PanelsWorkspace, shared by editor
   *  and browser tabs. `panelFocusSeq` bumps each time so re-focusing an already
   *  open tab still surfaces it. */
  panelFocusTabId: string | null;
  panelFocusSeq: number;
  openTerminalId: string | null;
  diffView: { path: string; original: string; modified: string } | null;
  editorFullWidth: boolean;
  reviewMode: boolean;
  reviewComments: Record<string, unknown[]>;
  reviewFiles: string[];
  reviewIndex: number;
  todos: { content: string; status: string; activeForm?: string }[];
}

export type SessionNotes = { sessionId: string; content: string; revision: number; updatedAt: number };
export type ConnectionStatus = 'connecting' | 'connected' | 'disconnected' | 'error';

/** Plan-usage snapshot — mirrors `packages/core/handlers/usage.ts`. */
export type UsageSeverity = 'normal' | 'warning' | 'critical';
export type UsageWindow = {
  id: string;
  kind: 'session' | 'weekly' | 'other';
  label?: string;
  scope?: string | null;
  percent: number;
  severity: UsageSeverity;
  resetsAt?: string | null;
  isActive?: boolean;
  windowMinutes?: number;
};
export type UsageCredits = { enabled: boolean; label: string; usedMinor?: number | null; limitMinor?: number | null; currency?: string };
export type ProviderUsage = {
  provider: 'claude' | 'codex';
  status: 'ok' | 'logged_out' | 'error';
  account?: { email?: string | null; plan?: string | null };
  windows: UsageWindow[];
  credits?: UsageCredits | null;
  breakdown?: { key: string; label: string; percent: number }[] | null;
  error?: string;
};
export type UsageSnapshot = { fetchedAt: string; providers: ProviderUsage[] };

export type ClaudeVersionStatus = {
  installed: string | null;
  latest: string | null;
  channel: string;
  updateAvailable: boolean;
};

export type ClaudeUpdateResult = { ok: boolean; output: string; status: ClaudeVersionStatus };

export type ClaudeAuthStatus = {
  loggedIn: boolean;
  authMethod: string | null;
  apiProvider: string | null;
  email: string | null;
  orgName: string | null;
  subscriptionType: string | null;
};

export type ClaudeLoginMethod = 'claudeai' | 'console';

export type InterruptedSession = { id: string; name: string; cwd: string; interruptedAt: number };

export type CodexThread = {
  id: string;
  name: string;
  cwd: string;
  /** `codex-tui` for the terminal, `codiby_code` for this app. */
  originator: string;
  createdAt: number;
  updatedAt: number;
  /** Session already holding the thread, when it was imported or started here. */
  sessionId: string | null;
};

export type ClaudeLoginFlow = {
  id: string;
  method: ClaudeLoginMethod;
  state: 'pending' | 'done' | 'error' | 'cancelled';
  /** Paste-the-code URL. Works from any device. */
  manualUrl: string;
  /** Redirects to the CLI's listener on the bridge host's 127.0.0.1:`callbackPort`. */
  automaticUrl: string;
  callbackPort: number | null;
  error: string | null;
  status: ClaudeAuthStatus | null;
  startedAt: number;
};

export type ClaudeLoginStart = ClaudeLoginFlow & {
  /**
   * Whether `automaticUrl` can reach the CLI from this viewer: the bridge is
   * on this machine, or an SSH forward now exposes its callback port here.
   * When false, only the paste-the-code path works.
   */
  automaticReachable: boolean;
};

/** True when a bridge at this hostname runs on the viewer's own machine. */
function isLoopbackHost(hostname: string): boolean {
  const h = hostname.replace(/^\[|\]$/g, '').toLowerCase();
  return h === 'localhost' || h === '::1' || /^127\.\d+\.\d+\.\d+$/.test(h);
}

/** How the bridge server was launched. Informational only — session spawn is
 *  always lazy now (the server boots a provider when the user focuses a tab
 *  via `notifyActiveTab` or a message arrives for it). Kept on the welcome
 *  message for telemetry / future use. */
export type SpawnMode = 'app' | 'service';

/** A local port this session has pushed out to every network interface so a
 *  browser on another machine can reach it. Mirrors `SessionPortForward` in
 *  the bridge's network/port-forward.ts, plus the URL the server built. */
export interface PublishedPort {
  id: string;
  sessionId: string;
  /** Port on the bridge's machine the traffic is delivered to. */
  targetPort: number;
  targetHost: string;
  /** Port bound on 0.0.0.0 — what a remote browser dials. */
  publicPort: number;
  label: string | null;
  createdAt: number;
  connections: number;
  url: string;
  /** True when no remote client was connected, so `url` uses this machine's
   *  own hostname rather than one somebody was seen reaching it on. */
  urlIsGuess: boolean;
  /** Only present on the create response: whether anything answered on the
   *  target port at that moment. */
  listening?: boolean;
}

/** A single filesystem change reported by the server-side session watcher.
 *  `path` is relative to the session cwd, POSIX-separated. Kept in lock-step
 *  with `FileChange` in server/watcher.ts. */
export type FileChangeKind = 'add' | 'change' | 'unlink' | 'addDir' | 'unlinkDir';
export type FileChange = {
  kind: FileChangeKind;
  path: string;
  isDir: boolean;
};

/** A TCP port in LISTEN owned by a session's process subtree. */
export type ListeningPort = { port: number; pid: number; command: string };

/** Live process/port activity for a session, pushed by the server-side
 *  process monitor. Drives the sidebar "running processes" / "listening ports"
 *  badges. Kept in lock-step with `SessionActivity` in
 *  server/process-monitor.ts. */
export type SessionActivity = {
  childProcessCount: number;
  processes: { pid: number; command: string; label?: string }[];
  listeningPorts: ListeningPort[];
};

/** A machine a session can be spawned on, as the composers need to name it. */
export interface RemoteTarget {
  id: string;
  name?: string | null;
  color?: string | null;
  /** Set for a WSL distro on this PC; it updates by reinstalling, not `/self-update`. */
  wsl?: { distro: string } | null;
  /** The machine's `host_…` identity, as the registry learned it when pairing. */
  hostId?: string | null;
}

type ClientCallbacks = {
  onSessions: (sessions: SessionInfo[]) => void;
  onSessionState: (sessionId: string, state: SessionState) => void;
  onMessage: (sessionId: string, msg: ChatMessage) => void;
  onPartialText: (sessionId: string, text: string) => void;
  onPartialThinking: (sessionId: string, text: string) => void;
  onCompaction?: (sessionId: string, active: boolean) => void;
  onPermissionRequest: (sessionId: string, req: PermissionRequest) => void;
  onPermissionCancelled: (sessionId: string, requestId: string) => void;
  onStatus: (sessionId: string, status: string, extra?: { hasQueued?: boolean }) => void;
  /** Server-managed turn queue changed for this session (enqueue, dequeue, cancel, clear). */
  onQueueUpdated?: (sessionId: string, queue: QueuedMessage[]) => void;
  /** Voice mode is listening, speaking or off for a session (floating bubble). */
  onVoiceState?: (sessionId: string, state: VoiceActivity) => void;
  onTerminalData: (sessionId: string, procId: string, text: string) => void;
  onTerminalExit: (sessionId: string, procId: string, code: number) => void;
  /** A terminal was created (by the user or an MCP tool). The dock adds the
   *  tab only in response to this — never optimistically on the create call. */
  onTerminalCreated?: (sessionId: string, terminal: TerminalInfo) => void;
  /** A terminal was killed / GC'd. The dock drops the tab. */
  onTerminalRemoved?: (sessionId: string, procId: string) => void;
  /** Full terminals list for a session, delivered right after (re)subscribe so
   *  the dock repopulates open terminals on connect. */
  onTerminalsSnapshot?: (sessionId: string, terminals: TerminalInfo[]) => void;
  onTodos: (sessionId: string, todos: { content: string; status: string; activeForm?: string }[]) => void;
  /** A sub-agent task started, progressed or finished (Agents panel). */
  onTaskUpdate?: (sessionId: string, task: SubagentTask) => void;
  /** A sub-agent's own text/thinking — for the Agents window, never the chat list. */
  onSubagentMessage?: (sessionId: string, msg: ChatMessage) => void;
  /** Requirements snapshot — pushed by the server before and after every check
   *  run, and on any mutation from either the agent's tools or the panel. */
  onRequirements?: (sessionId: string, snapshot: RequirementsSnapshot) => void;
  onAutoApproved: (sessionId: string, toolName: string, filePath?: string, command?: string) => void;
  onSessionName: (sessionId: string, name: string) => void;
  onInitInfo: (sessionId: string, info: SessionInitInfo) => void;
  onSupportedModels: (sessionId: string, models: SupportedModel[]) => void;
  onOpenFile: (sessionId: string, path: string, line: number | null) => void;
  onOpenMockup: (sessionId: string, name: string, html: string) => void;
  /** A named browser preview was opened or re-navigated. `name` identifies
   *  which preview within the session (multiple can co-exist). Same name +
   *  same URL reuses the existing OS-level webview; different URL navigates
   *  it; new name opens a fresh preview. `cookieJar` selects the cookie/
   *  storage partition; previews sharing a jar name share cookies, different
   *  jars are fully isolated. Defaults to "default" when the server omits it. */
  onOpenBrowser: (sessionId: string, name: string, url: string, title: string, cookieJar: string) => void;
  onCloseBrowser: (sessionId: string, name: string) => void;
  /** Server-initiated "make this preview the active tab" hint. Emitted by
   *  action-style browser_* SDK tools so the user sees which preview the
   *  agent is driving. The host should only switch when a preview with
   *  `name` is currently open in the session — otherwise ignore. */
  onFocusBrowser: (sessionId: string, name: string) => void;
  /**
   * Bridge → frontend CDP request channel. The bridge issues `browser_request`
   * over the WS when an SDK tool (browser_snapshot / browser_click / etc.)
   * runs; the desktop frontend forwards to Electron main via the
   * `window.codiby.invoke('cdp_<action>', args)` and replies with
   * `respondBrowserRequest`. Optional — non-Electron viewers can leave it
   * unimplemented; the bridge times out and the tool reports failure.
   */
  onBrowserRequest?: (req: { sessionId: string; name: string; requestId: string; action: string; args: unknown }) => void;
  onPreferences: (preferences: Record<string, unknown>) => void;
  /** Inbox (this machine's bridge only): an item arrived or changed, an item
   *  was closed, Slack's connection changed. */
  onInboxItem?: (item: InboxItem) => void;
  onInboxRemoved?: (id: string) => void;
  /** A Slack connection's status changed (`id` = project id, or `default`). */
  onSlackStatus?: (id: string, status: SlackStatus) => void;
  /** A Slack message as it happens, already formatted. */
  onSlackMessage?: (ev: SlackLiveMessage) => void;
  /** Someone (you included) reacted to, or un-reacted from, a message. */
  onSlackReaction?: (ev: SlackLiveReaction) => void;
  /** A remote bridge's own preferences. Only its tab groups are of any use
   *  here — they're folded into the sidebar by name so a project that exists on
   *  both machines reads as one folder. `{}` means the remote went away and its
   *  groups should be dropped. Optional: viewers without remote UI can omit it,
   *  and then a remote's preferences are simply ignored. */
  onRemotePreferences?: (remoteId: string, preferences: Record<string, unknown>) => void;
  /** The set of configured remotes changed. Fires on the initial `/remotes`
   *  load and on every `remotes` broadcast, so a composer can offer "where
   *  should this session run" without fetching the list itself. */
  onRemotes?: (remotes: RemoteTarget[]) => void;
  /** The keyboard-shortcut override map changed (the shortcuts editor saved,
   *  possibly in another window). */
  onKeybindings?: (overrides: Record<string, string | null>) => void;
  /** The session→PRs map changed. Fires on every write, which is what makes an
   *  agent-driven `ui_link_pr` show up in the header without a reload. Like
   *  preferences, this is the sending machine's map, so a remote's is ignored. */
  onPrLinks?: (prLinks: Record<string, unknown[]>) => void;
  onFocusSession: (sessionId: string) => void;
  /** Tunnel status for a remote changed. Used by the chat header chip to
   *  show "tunnel offline" / "reconnecting" without polling. Optional —
   *  consumers that don't show remote UI can omit it. */
  onRemoteStatus?: (remoteId: string, status: 'connecting' | 'online' | 'reconnecting' | 'offline', lastError: string | null) => void;
  /** Server broadcasts this when a session was cleared in place
   *  (`/clear` on a tab that can't be archived). The UI should drop the
   *  in-memory chat history for the session so the next replay/render
   *  starts from an empty log. */
  onSessionCleared?: (sessionId: string) => void;
  onWelcome: (info: { spawnMode: SpawnMode; viewerIsRemote: boolean }) => void;
  /** A session's published ports changed. The agent opens most of these
   *  through `ui_forward_port`, so the popover learns about them here rather
   *  than by polling. Optional — viewers without the chip can omit it. */
  onPublishedPorts?: (sessionId: string, ports: PublishedPort[]) => void;
  /** A terminal bubble was dismissed (× clicked anywhere or on another
   *  viewer). The bridge owns the dismissed set — receiving this event
   *  means the FE should drop the matching bubble from its rendered list. */
  onShellDismissed?: (info: { sessionId: string; procId: string }) => void;
  /** The server-side workspace watcher reported a batch of file/folder changes
   *  for a session. Optional — viewers that don't surface file activity can
   *  omit it. */
  /** `root` is the directory the change paths are relative to. */
  onFileChanges?: (sessionId: string, changes: FileChange[], root: string | null) => void;
  /** The server-side watcher detected the session repo's checked-out branch
   *  change (checkout, worktree HEAD move). Empty string means detached HEAD. */
  onBranchChanged?: (sessionId: string, branch: string) => void;
  /** The session's running child processes or listening ports changed. Drives
   *  the sidebar badges. Optional — viewers without the badges can omit it. */
  onSessionActivity?: (sessionId: string, activity: SessionActivity) => void;
  onConnectionChange: (status: ConnectionStatus) => void;
};

/** A terminal shell the Windows host offers — kept in lock-step with
 *  core/process/shells.ts. `path` is null when it isn't installed. */
export interface WindowsShellOption {
  id: 'auto' | 'pwsh' | 'powershell' | 'cmd' | 'git-bash' | 'wsl';
  label: string;
  path: string | null;
}

/** A browsable per-session resource — pasted image, generated mockup, file. */
export interface SessionResource {
  id: string;
  sessionId: string;
  name: string;
  kind: 'image' | 'mockup' | 'snippet' | 'file' | 'other' | string;
  mime: string;
  ext: string;
  size: number;
  createdAt: number;
  updatedAt: number;
  /** Absolute on-disk path. */
  path: string;
  /** Serve path for the raw blob, relative to the server root. */
  url: string;
}

/**
 * Who is sending, for the bridge's message origin (network/message-origin.ts):
 * the desktop app exposes `window.codiby`, anything else is a browser — the
 * route itself (LAN, Tailscale, Funnel) the bridge reads from the socket.
 */
function messageClient(): { kind: 'desktop-app' | 'browser'; device?: string } {
  if (typeof window === 'undefined') return { kind: 'browser' };
  const kind = (window as { codiby?: unknown }).codiby ? 'desktop-app' : 'browser';
  const device = typeof navigator !== 'undefined' ? navigator.platform : '';
  return device ? { kind, device } : { kind };
}

export class ClaudeClient {
  async getSessionNotes(sessionId: string): Promise<SessionNotes> {
    const base = await this.sessionBase(sessionId);
    const resp = await authedFetch(`${base}/sessions/${sessionId}/notes`);
    if (!resp.ok) throw new Error(`Unable to load notes (${resp.status})`);
    return resp.json();
  }

  async saveSessionNotes(sessionId: string, content: string, revision: number): Promise<SessionNotes> {
    const base = await this.sessionBase(sessionId);
    const resp = await authedFetch(`${base}/sessions/${sessionId}/notes`, {
      method: 'PUT', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ content, revision }),
    });
    const result = await resp.json();
    if (!resp.ok) throw new Error(result.error || `Unable to save notes (${resp.status})`);
    return result;
  }
  private sessionRestarts = new Map<string, Promise<SessionInfo>>();
  private serverUrl: string;
  private callbacks: ClientCallbacks;
  private destroyed = false;
  /** Local connection to the bun sidecar. */
  private localConn!: Conn;
  /** Direct connections to remotes, keyed by remoteId. */
  private remoteConns = new Map<string, Conn>();
  /** sessionId → remoteId for sessions that live on a remote (absent = local). */
  private sessionRemote = new Map<string, string>();
  /** Current SSH-tunnel local port per remote — the single source of truth for
   *  where a remote's bridge lives right now. Kept fresh by the tunnel-status
   *  push from Electron main, which fires on every master respawn (each one
   *  lands on a different free port). */
  private remotePorts = new Map<string, number>();
  /** In-flight tunnel-acquire per remote (single-flight only; dropped once it
   *  settles, so a later acquire is never answered with a dead port). */
  private remoteBasePromises = new Map<string, Promise<string | null>>();
  /** Remote display metadata (color/name) used to tag discovered sessions. */
  private remoteMeta = new Map<string, { color?: string | null; name?: string | null }>();
  /** Last session list received from each connection ('' = local, else remoteId).
   *  Merged into a single list for `onSessions`. */
  private sessionsByConn = new Map<string, SessionInfo[]>();
  private tunnelStatusUnlisten: (() => void) | null = null;
  // Per-procId listeners for interactive terminals (xterm.js subscribers).
  // Populated by `onTerminalDataForProc` / `onTerminalExitForProc`; fired
  // from the WS message handler so xterm receives the raw byte stream
  // without going through React state.
  private termDataSubs = new Map<string, Set<(text: string) => void>>();
  private termExitSubs = new Map<string, Set<(code: number) => void>>();
  // Fired when the server re-attaches us to an existing PTY — bubbles listen
  // so they can call term.reset() before the authoritative output buffer
  // replay arrives on top of whatever stale content they had rendered from
  // their local chat log.
  private termResetSubs = new Map<string, Set<() => void>>();
  // Visibility listener (mobile PWA) — re-checks the connection when the
  // user brings the app back to the foreground.
  private visibilityHandler: (() => void) | null = null;
  private pageHideHandler: (() => void) | null = null;
  /** Debounce timer for the background socket-teardown (see visibilityHandler). */
  private bgCloseTimer: ReturnType<typeof setTimeout> | null = null;
  private pageShowHandler: (() => void) | null = null;

  /**
   * Origin of the local bridge, e.g. `http://localhost:3111`. Exposed so the UI
   * can show callable URLs (automation webhooks) that a user pastes elsewhere.
   */
  get localServerUrl(): string {
    return this.serverUrl;
  }

  constructor(serverUrl: string, callbacks: ClientCallbacks) {
    this.serverUrl = serverUrl;
    this.callbacks = callbacks;

    // The local connection always exists; its WS status drives the app's
    // connection indicator. Remote connections are added lazily via
    // `setRemotes` / when a remote session is first used.
    this.localConn = new Conn(null, this.serverUrl, {
      resolveBase: async () => this.serverUrl,
      token: () => _authToken,
      onMessage: (msg, rid) => this.handleMessage(msg, rid),
      onStatus: (rid, status) => { if (rid === null) this.callbacks.onConnectionChange(status); },
      onOpen: (send) => send({ type: 'client_capabilities', browserCdp: isNative(), remoteForward: isNative() }),
    });

    // Discover configured remotes and open a direct connection to each.
    void this.refreshRemotes();

    // Tunnel status (owned by Electron main) → refresh the direct base URL when
    // a remote comes online on a new port, and feed the remote-status UI.
    const native = getNative();
    if (native?.onRemoteTunnelStatus) {
      this.tunnelStatusUnlisten = native.onRemoteTunnelStatus(({ remoteId, status, lastError, port }) => {
        if (port) {
          this.remotePorts.set(remoteId, port);
          this.remoteConns.get(remoteId)?.setBase(`http://127.0.0.1:${port}`);
        }
        const uiStatus = status === 'idle' ? 'offline' : status;
        this.callbacks.onRemoteStatus?.(remoteId, uiStatus as 'connecting' | 'online' | 'reconnecting' | 'offline', lastError);
      });
    }

    // Visibility / lifecycle handling — same rationale as before, applied to
    // every connection (local + each remote):
    //   • background → CLOSE the sockets so the page stays bfcache-eligible.
    //   • foreground / pageshow → reopen any that aren't open.
    if (typeof document !== 'undefined') {
      const reconnect = () => {
        if (this.destroyed) return;
        this.localConn.reopen();
        for (const c of this.remoteConns.values()) c.reopen();
      };
      const closeForBackground = () => {
        if (this.destroyed) return;
        this.localConn.closeForBackground();
        for (const c of this.remoteConns.values()) c.closeForBackground();
      };
      // Tearing every socket down the instant the window is hidden — and
      // reopening on return — makes each session's online indicator flicker on
      // a quick alt-tab / focus change. Debounce the teardown so only a
      // genuinely-backgrounded window (hidden for a while) closes its sockets;
      // a brief hide keeps them open, so `reconnect()` becomes a no-op and the
      // indicators stay steady. The immediate bfcache path is still covered by
      // `pagehide` below.
      const BACKGROUND_CLOSE_DELAY_MS = 30_000;
      const cancelBgClose = () => {
        if (this.bgCloseTimer) { clearTimeout(this.bgCloseTimer); this.bgCloseTimer = null; }
      };
      this.visibilityHandler = () => {
        if (this.destroyed) return;
        if (document.visibilityState === 'visible') {
          cancelBgClose();
          reconnect();
        } else {
          cancelBgClose();
          this.bgCloseTimer = setTimeout(() => { this.bgCloseTimer = null; closeForBackground(); }, BACKGROUND_CLOSE_DELAY_MS);
        }
      };
      document.addEventListener('visibilitychange', this.visibilityHandler);
      this.pageHideHandler = () => { cancelBgClose(); closeForBackground(); };
      this.pageShowHandler = () => reconnect();
      window.addEventListener('pagehide', this.pageHideHandler);
      window.addEventListener('pageshow', this.pageShowHandler);
    }
  }

  // ---------------------------------------------------------------------------
  // Remote connections (direct-to-tunnel)
  // ---------------------------------------------------------------------------

  /** Current http base for a remote from the last known tunnel port, or null. */
  private remoteBase(remoteId: string): string | null {
    const port = this.remotePorts.get(remoteId);
    return port ? `http://127.0.0.1:${port}` : null;
  }

  /** Bring a remote's tunnel up if needed and return its CURRENT local base.
   *
   *  The port is re-read from `remotePorts` on every call, never memoized: the
   *  ssh master picks a fresh free local port every time it respawns, and it
   *  respawns whenever the remote bridge dies or the link drops (the master
   *  eventually gives up on a bridge that refuses every channel). Electron main
   *  pushes the new port on `remote-tunnel-status`, which is what keeps
   *  `remotePorts` current. Caching the first successful acquire forever — as
   *  this used to — pinned every REST call to a port nothing listens on any
   *  more, so the WS came back after a reconnect but files, git, messages and
   *  session actions stayed dead until the whole app was reloaded.
   *
   *  The memoized promise now only single-flights a *pending* acquire (holding
   *  one refcount for the remote's lifetime, deduped again in main so several
   *  `ssh` masters can't race for the same control socket); it is dropped as
   *  soon as it settles. */
  private ensureRemoteBaseUp(remoteId: string): Promise<string | null> {
    const known = this.remoteBase(remoteId);
    if (known) return Promise.resolve(known);
    let p = this.remoteBasePromises.get(remoteId);
    if (!p) {
      p = this.acquireRemoteBase(remoteId).finally(() => {
        this.remoteBasePromises.delete(remoteId);
      });
      this.remoteBasePromises.set(remoteId, p);
    }
    return p;
  }

  private async acquireRemoteBase(remoteId: string): Promise<string | null> {
    const native = getNative();
    if (!native) return null;
    try {
      const { port } = await native.invoke<{ port: number }>('remote_tunnel_acquire', { remoteId });
      this.remotePorts.set(remoteId, port);
      const base = `http://127.0.0.1:${port}`;
      this.remoteConns.get(remoteId)?.setBase(base);
      return base;
    } catch {
      return null;
    }
  }

  /** Open (once) the direct connection to a remote's tunnelled bridge. Registers
   *  the Conn SYNCHRONOUSLY (before any await) so concurrent callers share one
   *  connection instead of each opening their own socket + acquiring. */
  private ensureRemoteConn(remoteId: string): Conn {
    let conn = this.remoteConns.get(remoteId);
    if (conn) return conn;
    conn = new Conn(remoteId, this.remoteBase(remoteId), {
      resolveBase: async () => this.remoteBase(remoteId), // cached port; no re-acquire on reconnect
      token: () => null, // the loopback tunnel is trusted; no bearer needed
      onMessage: (msg, rid) => this.handleMessage(msg, rid),
      onStatus: () => {}, // remote UI status comes from the tunnel-status push
      onOpen: (send) => send({ type: 'client_capabilities', browserCdp: isNative(), remoteForward: isNative() }),
    });
    this.remoteConns.set(remoteId, conn);
    // Bring the tunnel up once and point the connection at the resolved port.
    void this.ensureRemoteBaseUp(remoteId).then((base) => { if (base) conn!.setBase(base); });
    return conn;
  }

  private releaseRemote(remoteId: string) {
    this.remoteBasePromises.delete(remoteId);
    // Forget the port too: the remote is gone, and a later re-add must acquire
    // a fresh tunnel rather than inherit a port that is no longer forwarded.
    this.remotePorts.delete(remoteId);
    getNative()?.invoke('remote_tunnel_release', { remoteId }).catch(() => {});
  }

  /** Configure which remotes exist (from `/remotes`). Opens a connection per
   *  remote so its session list is discovered directly, and tears down any that
   *  were removed. Also records display metadata used to tag sessions. */
  setRemotes(remotes: RemoteTarget[]) {
    const ids = new Set(remotes.map((r) => r.id));
    for (const r of remotes) this.remoteMeta.set(r.id, { color: r.color, name: r.name });
    this.callbacks.onRemotes?.(remotes);
    for (const r of remotes) this.ensureRemoteConn(r.id);
    for (const [rid, conn] of [...this.remoteConns]) {
      if (!ids.has(rid)) {
        conn.destroy();
        this.remoteConns.delete(rid);
        this.sessionsByConn.delete(rid);
        // Drop its groups from the sidebar too, otherwise a removed remote
        // keeps a folder alive with no sessions left to justify it.
        this.callbacks.onRemotePreferences?.(rid, {});
        this.releaseRemote(rid);
      }
    }
  }

  /** Re-point a `${serverUrl}/…` file/git/search URL at a remote's direct
   *  tunnel base. No-op when the resolved target is local.
   *
   *  `remoteId` pins the host explicitly — `null` forces the local bridge, an
   *  id forces that remote. Omit it to follow the focused session's remote,
   *  which is what session-scoped browsing (FileExplorer, diffs, search) wants.
   *  Callers whose target is *independent* of the focused tab — the New Session
   *  folder browser above all — MUST pin, otherwise a remote tab sitting in the
   *  background silently redirects their "local" listing to that remote.
   *
   *  A pinned remote whose tunnel can't be brought up throws instead of falling
   *  back to the local bridge: answering a remote browse with local folders is
   *  exactly the mix-up this parameter exists to prevent. */
  private async remoteUrl(url: string, remoteId?: string | null): Promise<string> {
    const pinned = remoteId !== undefined;
    const rid = pinned ? remoteId : _activeRemoteId;
    if (!rid) return url;
    this.ensureRemoteConn(rid);
    const base = await this.ensureRemoteBaseUp(rid);
    if (!base) {
      if (pinned) throw new Error(`Remote ${rid} tunnel not ready`);
      return url;
    }
    return url.replace(this.serverUrl, base);
  }

  /** Sync http base for a session's bridge from the last-known tunnel port.
   *  Falls back to the local bridge for local sessions (or before the tunnel
   *  port is cached). Used where an await isn't possible — e.g. building an
   *  `<img src>` URL. */
  private baseForSession(sessionId: string): string {
    const rid = this.sessionRemote.get(sessionId);
    return (rid && this.remoteBase(rid)) || this.serverUrl;
  }

  /** http base for a specific session's bridge (session-bound REST). */
  private async sessionBase(sessionId: string): Promise<string> {
    const rid = this.sessionRemote.get(sessionId);
    if (!rid) return this.serverUrl;
    this.ensureRemoteConn(rid);
    // A remote session must NEVER fall back to the local bridge: the local
    // server doesn't own the session, so routing there returns 404 (the
    // reported "GET http://127.0.0.1:<local>/sessions/<id>/terminals" bug).
    // Prefer the freshly-acquired tunnel base, else the port the tunnel-status
    // push already cached; if neither is ready, throw so best-effort callers
    // (fetchTerminals) skip and retry once the tunnel is up — the WS snapshot /
    // `terminal_created` broadcast refills the dock.
    const base = (await this.ensureRemoteBaseUp(rid)) ?? this.remoteBase(rid);
    if (!base) throw new Error(`Remote ${rid} tunnel not ready for session ${sessionId}`);
    return base;
  }

  /** Voice-mode socket on the bridge that owns the session. A remote session
   *  talks to Deepgram with the remote's key, like its Telegram bot does. */
  async voiceSocketUrl(sessionId: string): Promise<string> {
    const base = await this.sessionBase(sessionId);
    return withToken(`${base.replace(/^http/, 'ws')}/voice/ws/${encodeURIComponent(sessionId)}`);
  }

  /** Merge each connection's last session list into one and emit it. Rows are
   *  deduplicated by id (`mergeSessionsByOwner`) — the same session reaches us
   *  over more than one connection, and concatenating painted it once per
   *  connection. */
  private emitMergedSessions() {
    this.callbacks.onSessions(mergeSessionsByOwner(this.sessionsByConn));
  }

  /** Authenticated fetch against one host's bridge — `null` is the local
   *  bridge, an id is that remote (through its tunnel). For host-scoped
   *  screens like the Agent view, whose target never follows the focused tab. */
  async hostFetch(remoteId: string | null, path: string, init?: RequestInit): Promise<Response> {
    const url = await this.remoteUrl(`${this.serverUrl}${path}`, remoteId);
    return authedFetch(url, init);
  }

  /** Configured remotes as the local bridge knows them (id + display name). */
  async listRemoteHosts(): Promise<{ id: string; name: string }[]> {
    try {
      const resp = await authedFetch(`${this.serverUrl}/remotes`);
      if (!resp.ok) return [];
      const remotes = await resp.json() as { id: string; name?: string | null; host?: string | null }[];
      return remotes.map(r => ({ id: r.id, name: r.name || r.host || r.id }));
    } catch {
      return [];
    }
  }

  /** Load the configured remotes from the local bridge and open a direct
   *  connection to each (discovering their sessions). `/remotes` CRUD +
   *  persistence still lives on the local bun sidecar. */
  async refreshRemotes(): Promise<void> {
    try {
      const resp = await authedFetch(`${this.serverUrl}/remotes`);
      if (!resp.ok) return;
      const remotes = await resp.json() as { id: string; color?: string | null; name?: string | null }[];
      this.setRemotes(remotes);
    } catch {
      // Local bridge not reachable yet — retried on the next `remotes` broadcast.
    }
  }

  private handleMessage(msg: Record<string, unknown>, remoteId: string | null = null) {
    const type = msg.type as string;
    const sessionId = msg.sessionId as string;

    switch (type) {
      case 'sessions': {
        // Each connection reports its own session list. Record the
        // sessionId→remote mapping so later REST/WS route to the right bridge.
        const sessions = (msg.sessions as SessionInfo[]) || [];
        for (const s of sessions) {
          // A session is remote if the reporting connection is a remote OR the
          // payload itself carries a remoteId (e.g. a cached/aggregated entry
          // surfaced over the local connection). Registering BOTH cases keeps
          // `sessionRemote` authoritative so a remote session never falls
          // through to the local bridge — which 404s (the terminal-open bug).
          const rid = remoteId ?? s.remoteId ?? null;
          if (!rid) continue;
          this.sessionRemote.set(s.id, rid);
          // Ensure a direct connection/tunnel exists so `sessionBase` can
          // resolve the remote's port even when the session arrived via the
          // local connection.
          this.ensureRemoteConn(rid);
          const meta = this.remoteMeta.get(rid);
          s.remoteId = rid;
          s.remoteColor = meta?.color ?? s.remoteColor ?? null;
          s.remoteName = meta?.name ?? s.remoteName ?? null;
        }
        this.sessionsByConn.set(remoteId ?? '', sessions);
        this.emitMergedSessions();
        break;
      }
      case 'remotes':
        // The configured-remotes list changed (added/removed/edited in
        // Settings). Re-open/close direct connections to match.
        this.setRemotes((msg.remotes as { id: string; color?: string | null; name?: string | null }[]) || []);
        break;
      case 'session_state':
        this.callbacks.onSessionState(sessionId, msg.state as SessionState);
        break;
      case 'message':
        this.callbacks.onMessage(sessionId, msg.message as ChatMessage);
        break;
      case 'partial_text':
        this.callbacks.onPartialText(sessionId, msg.text as string);
        break;
      case 'partial_thinking':
        this.callbacks.onPartialThinking(sessionId, (msg.text as string) || '');
        break;
      case 'compaction':
        this.callbacks.onCompaction?.(sessionId, msg.active === true);
        break;
      case 'permission_request':
        this.callbacks.onPermissionRequest(sessionId, msg.request as PermissionRequest);
        break;
      case 'permission_cancelled':
        this.callbacks.onPermissionCancelled(sessionId, msg.requestId as string);
        break;
      case 'status':
        this.callbacks.onStatus(sessionId, msg.status as string, { hasQueued: msg.hasQueued === true });
        break;
      case 'queue_updated':
        this.callbacks.onQueueUpdated?.(sessionId, (msg.queue as QueuedMessage[]) || []);
        break;
      case 'voice_state':
        this.callbacks.onVoiceState?.(sessionId, msg.state as VoiceActivity);
        break;
      case 'terminal_data': {
        const procId = msg.procId as string;
        const text = msg.text as string;
        this.callbacks.onTerminalData(sessionId, procId, text);
        const subs = this.termDataSubs.get(procId);
        if (subs) for (const cb of subs) { try { cb(text); } catch {} }
        break;
      }
      case 'terminal_exit': {
        const procId = msg.procId as string;
        const code = msg.code as number;
        this.callbacks.onTerminalExit(sessionId, procId, code);
        const subs = this.termExitSubs.get(procId);
        if (subs) for (const cb of subs) { try { cb(code); } catch {} }
        break;
      }
      case 'terminal_reset': {
        // Server is about to replay the PTY's authoritative output buffer
        // (re-attach path). The viewer should wipe its xterm first so the
        // replay doesn't land on top of stale content rendered from the
        // persisted chat log.
        const procId = msg.procId as string;
        const subs = this.termResetSubs.get(procId);
        if (subs) for (const cb of subs) { try { cb(); } catch {} }
        break;
      }
      case 'task_update':
        this.callbacks.onTaskUpdate?.(sessionId, msg.task as SubagentTask);
        break;
      case 'subagent_message':
        this.callbacks.onSubagentMessage?.(sessionId, msg.message as ChatMessage);
        break;
      case 'todos':
        this.callbacks.onTodos(sessionId, msg.todos as any[]);
        break;
      case 'requirements':
        this.callbacks.onRequirements?.(sessionId, {
          target: (msg.target as string | null) ?? null,
          requirements: (msg.requirements as Requirement[]) || [],
          proposals: (msg.proposals as RequirementProposal[]) || [],
          progress: (msg.progress as RequirementProgress) || emptyProgress(),
        });
        break;
      case 'auto_approved':
        this.callbacks.onAutoApproved(sessionId, msg.toolName as string, msg.filePath as string | undefined, msg.command as string | undefined);
        break;
      case 'session_name':
        this.callbacks.onSessionName(sessionId, msg.name as string);
        break;
      case 'init_info':
        this.callbacks.onInitInfo(sessionId, msg.info as SessionInitInfo);
        break;
      case 'supported_models':
        this.callbacks.onSupportedModels(sessionId, (msg.models as SupportedModel[]) || []);
        break;
      case 'open_file':
        this.callbacks.onOpenFile(sessionId, msg.path as string, (msg.line as number | null) ?? null);
        break;
      case 'open_mockup':
        this.callbacks.onOpenMockup(sessionId, msg.name as string, msg.html as string);
        break;
      case 'open_browser':
        this.callbacks.onOpenBrowser(
          sessionId,
          msg.name as string,
          msg.url as string,
          (msg.title as string) || '',
          (msg.cookieJar as string) || 'default',
        );
        break;
      case 'focus_browser':
        this.callbacks.onFocusBrowser(sessionId, msg.name as string);
        break;
      case 'close_browser':
        this.callbacks.onCloseBrowser(sessionId, msg.name as string);
        break;
      case 'remote_forward_request':
        void this.serveForwardRequest(
          sessionId,
          msg.requestId as string,
          msg.remotePort as number,
          (msg.label as string | null) ?? null,
        );
        break;
      case 'browser_request':
        this.callbacks.onBrowserRequest?.({
          sessionId,
          // `name` selects which preview within the session this request
          // targets; the desktop side uses it to build the OS-level
          // webview label (`browser-<sessionId>-<name>`).
          name: msg.name as string,
          requestId: msg.requestId as string,
          action: msg.action as string,
          args: msg.args,
        });
        break;
      case 'remote.status':
        this.callbacks.onRemoteStatus?.(
          msg.remoteId as string,
          msg.status as 'connecting' | 'online' | 'reconnecting' | 'offline',
          (msg.lastError as string | null) ?? null,
        );
        break;
      case 'keybindings':
        // Per-machine, like preferences below: a remote's shortcut overrides
        // are not this window's.
        if (!remoteId) this.callbacks.onKeybindings?.(msg.keybindings as Record<string, string | null>);
        break;
      case 'pr_links':
        // Per-machine, like keybindings and preferences: a remote's links are
        // keyed by its own session ids and would collide with this window's.
        if (!remoteId) this.callbacks.onPrLinks?.(msg.prLinks as Record<string, unknown[]>);
        break;
      case 'inbox_item':
        if (!remoteId && msg.item) this.callbacks.onInboxItem?.(msg.item as InboxItem);
        break;
      case 'inbox_removed':
        if (!remoteId) this.callbacks.onInboxRemoved?.(msg.id as string);
        break;
      case 'slack_message':
        if (!remoteId) this.callbacks.onSlackMessage?.(msg as unknown as SlackLiveMessage);
        break;
      case 'slack_reaction':
        if (!remoteId) this.callbacks.onSlackReaction?.(msg as unknown as SlackLiveReaction);
        break;
      case 'slack_status':
        if (!remoteId) this.callbacks.onSlackStatus?.(String(msg.id ?? 'default'), msg.status as SlackStatus);
        break;
      case 'preferences':
        // Preferences belong to the machine that sent them. Handing a remote's
        // blob to `onPreferences` replaced this window's groups, ordering and
        // pins with the remote's — and the frontend then persisted them back
        // into the local file, which is how groups with another machine's cwd
        // ended up in ~/.codiby/ui-preferences.json. A remote's groups are
        // merged separately and never persisted (see remote-groups.ts).
        if (remoteId) {
          this.callbacks.onRemotePreferences?.(remoteId, msg.preferences as Record<string, unknown>);
        } else {
          this.callbacks.onPreferences(msg.preferences as Record<string, unknown>);
        }
        break;
      case 'focus_session':
        this.callbacks.onFocusSession(msg.sessionId as string);
        break;
      case 'session_cleared':
        this.callbacks.onSessionCleared?.(msg.sessionId as string);
        break;
      case 'welcome':
        this.callbacks.onWelcome({
          spawnMode: (msg.spawnMode as SpawnMode) || 'service',
          viewerIsRemote: msg.viewerIsRemote === true,
        });
        break;
      case 'published_ports':
        this.callbacks.onPublishedPorts?.(msg.sessionId as string, (msg.ports as PublishedPort[]) || []);
        break;
      case 'shell_dismissed':
        this.callbacks.onShellDismissed?.({
          sessionId: msg.sessionId as string,
          procId: msg.procId as string,
        });
        break;
      case 'file_changes':
        this.callbacks.onFileChanges?.(sessionId, (msg.changes as FileChange[]) || [], typeof msg.root === 'string' ? msg.root : null);
        break;
      case 'branch_changed':
        this.callbacks.onBranchChanged?.(sessionId, (msg.branch as string) || '');
        break;
      case 'session_activity':
        this.callbacks.onSessionActivity?.(sessionId, (msg.activity as SessionActivity) || {
          childProcessCount: 0, processes: [], listeningPorts: [],
        });
        break;
      case 'terminal_created':
        this.callbacks.onTerminalCreated?.(sessionId, msg.terminal as TerminalInfo);
        break;
      case 'terminal_removed':
        this.callbacks.onTerminalRemoved?.(sessionId, msg.procId as string);
        break;
    }
  }

  /** Route a session-keyed WS frame to the connection owning that session
   *  (local or the session's remote). Frames without a sessionId go local. */
  private send(msg: object) {
    const sid = (msg as { sessionId?: string }).sessionId;
    const rid = sid ? this.sessionRemote.get(sid) : undefined;
    if (rid) {
      this.ensureRemoteConn(rid).send(msg);
      return;
    }
    this.localConn.send(msg);
  }

  // ---------------------------------------------------------------------------
  // Session management
  // ---------------------------------------------------------------------------

  /** `lite` skips the message history (see `hydrate`), which is what keeps a
   *  remote's dozens of open tabs from queueing megabytes down its tunnel. */
  subscribe(sessionId: string, opts: { lite?: boolean } = {}) {
    const rid = this.sessionRemote.get(sessionId);
    if (rid) this.ensureRemoteConn(rid).subscribe(sessionId, opts.lite);
    else this.localConn.subscribe(sessionId, opts.lite);
    // Repopulate the dock with whatever terminals are already alive for this
    // session, as soon as we connect. Best-effort — a not-yet-ready bridge
    // just returns an empty list; a later `terminal_created` fills it in.
    void this.fetchTerminals(sessionId)
      .then(terminals => this.callbacks.onTerminalsSnapshot?.(sessionId, terminals))
      .catch(() => {});
  }
  unsubscribe(sessionId: string) {
    const rid = this.sessionRemote.get(sessionId);
    if (rid) this.remoteConns.get(rid)?.unsubscribe(sessionId);
    else this.localConn.unsubscribe(sessionId);
  }
  getSessionState(sessionId: string) { this.send({ type: 'get_session_state', sessionId }); }
  /** Load the history of a session subscribed `lite`, and keep it loaded
   *  across reconnects. */
  hydrate(sessionId: string) {
    const rid = this.sessionRemote.get(sessionId);
    const conn = rid ? this.ensureRemoteConn(rid) : this.localConn;
    conn.markFull(sessionId);
    this.getSessionState(sessionId);
  }
  getSessions() {
    this.localConn.send({ type: 'get_sessions' });
    for (const c of this.remoteConns.values()) c.send({ type: 'get_sessions' });
  }

  /** Tell the server which tab the user is currently viewing. In app spawn
   *  mode this is the only signal that boots a session's provider; in
   *  service mode it's a no-op on the server side. Safe to call on every
   *  active-tab change — the server dedupes already-running providers. */
  notifyActiveTab(sessionId: string) {
    this.send({ type: 'active_tab_change', sessionId });
  }

  // ---------------------------------------------------------------------------
  // Chat
  // ---------------------------------------------------------------------------

  sendMessage(
    sessionId: string,
    text: string,
    images?: { media_type: string; data: string }[],
    opts?: { id?: string; interrupt?: boolean },
  ) {
    this.send({
      type: 'send_message',
      sessionId,
      text,
      images,
      client: messageClient(),
      ...(opts?.id ? { id: opts.id } : {}),
      ...(typeof opts?.interrupt === 'boolean' ? { interrupt: opts.interrupt } : {}),
    });
  }

  cancelQueuedMessage(sessionId: string, messageId: string) {
    this.send({ type: 'cancel_queued_message', sessionId, messageId });
  }

  respondToPermission(sessionId: string, requestId: string, allow: boolean, updatedInput?: Record<string, unknown>) {
    this.send({ type: 'permission_response', sessionId, requestId, allow, updatedInput });
  }

  interrupt(sessionId: string) {
    this.send({ type: 'interrupt', sessionId });
  }

  /** Stop one sub-agent / workflow task (SDK `stopTask`). */
  stopTask(sessionId: string, taskId: string) {
    this.send({ type: 'task_stop', sessionId, taskId });
  }

  /** Move a foreground task to the background so the main turn continues. */
  backgroundTask(sessionId: string, toolUseId?: string | null) {
    this.send({ type: 'task_background', sessionId, toolUseId: toolUseId ?? undefined });
  }

  /** Everything one sub-agent produced — its text is not in the chat window. */
  async fetchTaskMessages(sessionId: string, taskId: string, toolUseId?: string | null): Promise<{ task: SubagentTask | null; messages: ChatMessage[] }> {
    const base = await this.sessionBase(sessionId);
    const qs = toolUseId ? `?tool_use_id=${encodeURIComponent(toolUseId)}` : '';
    const resp = await authedFetch(`${base}/sessions/${encodeURIComponent(sessionId)}/tasks/${encodeURIComponent(taskId)}/messages${qs}`);
    if (!resp.ok) throw new Error(`Couldn't load the agent's messages (${resp.status})`);
    return resp.json();
  }

  /** The agents inside a workflow task; `found: false` until the bridge knows where its run lives. */
  async fetchWorkflowAgents(sessionId: string, taskId: string): Promise<{ found: boolean; agents: WorkflowAgent[] }> {
    const base = await this.sessionBase(sessionId);
    const resp = await authedFetch(`${base}/sessions/${encodeURIComponent(sessionId)}/tasks/${encodeURIComponent(taskId)}/agents`);
    if (!resp.ok) throw new Error(`Couldn't load the workflow's agents (${resp.status})`);
    return resp.json();
  }

  /** One workflow agent's conversation; `afterSeq` fetches only what is newer. */
  async fetchWorkflowAgentMessages(sessionId: string, taskId: string, agentId: string, afterSeq?: number): Promise<WorkflowAgentMessages> {
    const base = await this.sessionBase(sessionId);
    const qs = typeof afterSeq === 'number' ? `?after_seq=${afterSeq}` : '';
    const resp = await authedFetch(`${base}/sessions/${encodeURIComponent(sessionId)}/tasks/${encodeURIComponent(taskId)}/agents/${encodeURIComponent(agentId)}/messages${qs}`);
    if (!resp.ok) throw new Error(`Couldn't load the agent's messages (${resp.status})`);
    return resp.json();
  }

  /**
   * The bridge asking us to tunnel one of its ports back to this machine, on
   * behalf of `ui_forward_port`. It runs the exact path the "Add forward"
   * button runs — Electron main owns the SSH ControlMaster, so the agent's
   * forward and the user's are the same object, listed and closed together.
   *
   * Whether a forward is even possible is ours to answer: the bridge cannot
   * tell whether we reached it directly or through a tunnel. No remote route
   * (a local session) or no Electron main (a browser tab, the phone) means no
   * `-L`, and the bridge publishes the port instead.
   */
  private async serveForwardRequest(
    sessionId: string,
    requestId: string,
    remotePort: number,
    label: string | null,
  ) {
    const reply = (payload: { localPort?: number; unsupported?: boolean; error?: string }) =>
      this.send({ type: 'remote_forward_response', sessionId, requestId, ...payload });

    if (!this.sessionRemote.get(sessionId) || !isNative()) {
      reply({ unsupported: true });
      return;
    }
    try {
      const { localPort } = await this.addPortForward(sessionId, {
        remotePort,
        label: label ?? undefined,
      });
      reply({ localPort });
    } catch (e: any) {
      reply({ error: e?.message || 'Failed to open the forward' });
    }
  }

  /** Reply to a `browser_request` from the bridge. */
  respondBrowserRequest(
    sessionId: string,
    requestId: string,
    payload: { result?: unknown; error?: string },
  ) {
    this.send({ type: 'browser_response', sessionId, requestId, ...payload });
  }

  // ---------------------------------------------------------------------------
  // Terminal
  // ---------------------------------------------------------------------------

  // ---- Terminal CRUD (REST) ----
  // Lifecycle goes over REST; the terminal appears in the dock only when the
  // server broadcasts `terminal_created` back over the WS. Live I/O
  // (keystrokes / bytes) stays on the WS below.

  /** List every terminal for a session. Fetched on connect + on demand. */
  async fetchTerminals(sessionId: string): Promise<TerminalInfo[]> {
    const base = await this.sessionBase(sessionId);
    const resp = await authedFetch(`${base}/sessions/${encodeURIComponent(sessionId)}/terminals`);
    if (!resp.ok) return [];
    const data = await resp.json() as { terminals?: TerminalInfo[] };
    return data.terminals || [];
  }

  /** Create a terminal. Resolves with the created terminal, but callers should
   *  NOT insert it themselves — the dock adds it when `terminal_created`
   *  arrives over the WS (single source of truth). */
  async createTerminal(
    sessionId: string,
    opts?: { command?: string; cwd?: string; cols?: number; rows?: number; terminalName?: string },
  ): Promise<TerminalInfo | null> {
    const base = await this.sessionBase(sessionId);
    const resp = await authedFetch(`${base}/sessions/${encodeURIComponent(sessionId)}/terminals`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(opts || {}),
    });
    if (!resp.ok) return null;
    const data = await resp.json() as { terminal?: TerminalInfo };
    return data.terminal || null;
  }

  /** Kill + remove a terminal. Close === kill. The dock drops the tab when the
   *  matching `terminal_removed` broadcast arrives. */
  async deleteTerminal(sessionId: string, procId: string): Promise<void> {
    const base = await this.sessionBase(sessionId);
    await authedFetch(`${base}/sessions/${encodeURIComponent(sessionId)}/terminals/${encodeURIComponent(procId)}`, { method: 'DELETE' });
  }

  // ---- Terminal live I/O (WS) ----

  /** Re-attach a viewer to a live PTY (tab switch / remount / reload). Never
   *  spawns — the server replays the authoritative buffer + resizes. */
  attachTerminal(sessionId: string, procId: string, cols: number, rows: number) {
    this.send({ type: 'terminal_attach', sessionId, procId, cols, rows });
  }

  sendTerminalInput(sessionId: string, procId: string, data: string) {
    this.send({ type: 'terminal_input', sessionId, procId, data });
  }

  resizeTerminal(sessionId: string, procId: string, cols: number, rows: number) {
    this.send({ type: 'terminal_resize', sessionId, procId, cols, rows });
  }

  /** Kill a terminal (alias for deleteTerminal — close === kill). */
  killTerminal(sessionId: string, procId: string) {
    void this.deleteTerminal(sessionId, procId);
  }

  /** Subscribe to raw terminal_data chunks for a specific procId. Used by
   *  InteractiveTerminalBubble to stream bytes straight into xterm.js.
   *  Returns an unsubscribe function. */
  onTerminalDataForProc(procId: string, cb: (text: string) => void): () => void {
    let subs = this.termDataSubs.get(procId);
    if (!subs) { subs = new Set(); this.termDataSubs.set(procId, subs); }
    subs.add(cb);
    return () => {
      const s = this.termDataSubs.get(procId);
      s?.delete(cb);
      if (s && s.size === 0) this.termDataSubs.delete(procId);
    };
  }

  onTerminalExitForProc(procId: string, cb: (code: number) => void): () => void {
    let subs = this.termExitSubs.get(procId);
    if (!subs) { subs = new Set(); this.termExitSubs.set(procId, subs); }
    subs.add(cb);
    return () => {
      const s = this.termExitSubs.get(procId);
      s?.delete(cb);
      if (s && s.size === 0) this.termExitSubs.delete(procId);
    };
  }

  /** Subscribe to re-attach reset signals for a procId. Fires once per
   *  server-initiated re-attach, right before the authoritative output
   *  buffer replay comes over the data subscription. Bubbles use this to
   *  call `term.reset()` so the replay lands on a clean xterm. */
  onTerminalResetForProc(procId: string, cb: () => void): () => void {
    let subs = this.termResetSubs.get(procId);
    if (!subs) { subs = new Set(); this.termResetSubs.set(procId, subs); }
    subs.add(cb);
    return () => {
      const s = this.termResetSubs.get(procId);
      s?.delete(cb);
      if (s && s.size === 0) this.termResetSubs.delete(procId);
    };
  }

  // ---------------------------------------------------------------------------
  // UI state
  // ---------------------------------------------------------------------------

  updateUIState(sessionId: string, state: Record<string, unknown>) {
    this.send({ type: 'update_ui_state', sessionId, state });
  }

  setModel(sessionId: string, model: string) {
    this.send({ type: 'set_model', sessionId, model });
  }

  setPermissionMode(sessionId: string, mode: string) {
    this.send({ type: 'set_permission_mode', sessionId, mode });
  }

  /** Change the reasoning effort for a Claude session. Empty string → default.
   *  Takes effect via a server-side respawn-with-resume (spawn-time SDK option). */
  setEffort(sessionId: string, effort: string) {
    this.send({ type: 'set_effort', sessionId, effort });
  }

  // ---------------------------------------------------------------------------
  // REST endpoints (still needed for file ops, git, etc.)
  // ---------------------------------------------------------------------------

  async createSession(
    cwd?: string,
    opts: {
      name?: string; model?: string | null; permissionMode?: string;
      effort?: string | null;
      provider?: string; remoteId?: string | null;
      /** Override the path used for server-side autogrouping. Defaults to
       *  `cwd`. Set when the session is spawned in a worktree so it lands
       *  in the parent repo's autogroup instead of one named after the
       *  worktree branch. */
      groupCwd?: string;
      /** Put the session straight into this group. The bridge does the write,
       *  which keeps it the only writer of `tabGroupMap` on creation and stops
       *  the automatic grouping rules from racing an explicit choice. */
      groupId?: string;
      /** Keep the session loose: the bridge skips its automatic grouping. */
      ungrouped?: boolean;
      /** Record the session without spawning its provider; the first message
       *  spawns it. Bridges that predate this ignore it and spawn as before. */
      deferStart?: boolean;
      /** Start a disposable: the bridge runs it in $HOME, files it under
       *  Disposables and archives it after this long idle. */
      disposableTtlMs?: number;
    } = {},
  ): Promise<SessionInfo> {
    const remoteId = opts.remoteId ?? null;
    // Remote sessions are created DIRECTLY on the remote bridge (through its
    // tunnel) — the remote is just a normal bridge, so no remoteId in the body.
    let base = this.serverUrl;
    if (remoteId) {
      this.ensureRemoteConn(remoteId);
      const remoteBase = await this.ensureRemoteBaseUp(remoteId);
      // Same rule `remoteUrl` follows for a pinned browse: a tunnel that won't
      // come up is an error, not a reason to use the local bridge. Falling back
      // booted the session on THIS machine while the mapping below still tagged
      // it as the remote's — a tab that looks like ryzen9, runs on the Mac, and
      // sends its first message into a cwd that may not even exist here.
      if (!remoteBase) throw new Error(`Remote ${remoteId} is unreachable — its tunnel could not be opened`);
      base = remoteBase;
    }
    const resp = await authedFetch(`${base}/sessions`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({
        cwd: cwd || '/',
        name: opts.name,
        model: opts.model,
        permissionMode: opts.permissionMode,
        effort: opts.effort,
        provider: opts.provider,
        group_cwd: opts.groupCwd,
        group_id: opts.groupId,
        ungrouped: opts.ungrouped,
        defer_start: opts.deferStart,
        disposable_ttl_ms: opts.disposableTtlMs,
      }),
    });
    if (!resp.ok) {
      const detail = await resp.json().catch(() => null) as { error?: string } | null;
      throw new Error(detail?.error || `Failed to create session: ${resp.status}`);
    }
    const session = await resp.json() as SessionInfo;
    if (remoteId) {
      // Record the mapping so subsequent REST/WS route to this remote; the
      // remote's `sessions` broadcast will surface it in the merged list.
      this.sessionRemote.set(session.id, remoteId);
      const meta = this.remoteMeta.get(remoteId);
      session.remoteId = remoteId;
      session.remoteColor = meta?.color ?? null;
      session.remoteName = meta?.name ?? null;
    }
    return session;
  }

  /** Branch a session on the bridge that owns it: a copy of its transcript
   *  whose provider forks the conversation on the first message. */
  async branchSession(sessionId: string): Promise<SessionInfo> {
    const base = await this.sessionBase(sessionId);
    const resp = await authedFetch(`${base}/sessions/${sessionId}/branch`, { method: 'POST' });
    if (!resp.ok) {
      const detail = await resp.json().catch(() => null) as { error?: string } | null;
      throw new Error(detail?.error || `Failed to branch: ${resp.status}`);
    }
    const session = await resp.json() as SessionInfo;
    const remoteId = this.sessionRemote.get(sessionId);
    if (remoteId) {
      this.sessionRemote.set(session.id, remoteId);
      const meta = this.remoteMeta.get(remoteId);
      session.remoteId = remoteId;
      session.remoteColor = meta?.color ?? null;
      session.remoteName = meta?.name ?? null;
    }
    return session;
  }

  async resumeSession(sessionId: string): Promise<SessionInfo> {
    const base = await this.sessionBase(sessionId);
    const resp = await authedFetch(`${base}/sessions/${sessionId}/resume`, { method: 'POST' });
    if (!resp.ok) throw new Error(`Failed to resume: ${resp.status}`);
    return resp.json();
  }

  async renameSession(sessionId: string, name: string): Promise<SessionInfo> {
    const base = await this.sessionBase(sessionId);
    const resp = await authedFetch(`${base}/sessions/${sessionId}`, {
      method: 'PATCH',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ name }),
    });
    if (!resp.ok) throw new Error(`Failed to rename: ${resp.status}`);
    return resp.json();
  }

  async stopSession(sessionId: string): Promise<void> {
    const base = await this.sessionBase(sessionId);
    await authedFetch(`${base}/sessions/${sessionId}/stop`, { method: 'POST' });
  }

  /** Restart the provider for a session in place — closes and re-spawns it
   *  with the same id so conversation history is preserved. Used to pick up
   *  MCP-config changes (added/removed servers only load at spawn time). */
  restartSession(sessionId: string): Promise<SessionInfo> {
    const pending = this.sessionRestarts.get(sessionId);
    if (pending) return pending;
    const restart = (async () => {
      const base = await this.sessionBase(sessionId);
      const resp = await authedFetch(`${base}/sessions/${sessionId}/restart`, { method: 'POST' });
      if (!resp.ok) {
        const detail = await resp.json().catch(() => null) as { error?: string } | null;
        throw new Error(detail?.error || `Failed to restart: ${resp.status}`);
      }
      return resp.json() as Promise<SessionInfo>;
    })().finally(() => this.sessionRestarts.delete(sessionId));
    this.sessionRestarts.set(sessionId, restart);
    return restart;
  }

  async deleteSession(sessionId: string): Promise<void> {
    const base = await this.sessionBase(sessionId);
    await authedFetch(`${base}/sessions/${sessionId}`, { method: 'DELETE' });
  }

  /** Permanently remove a session: drops it from the registry and deletes
   *  its on-disk chat history + UI state. Pass `worktree: true` to also
   *  remove the underlying git worktree (when the session's cwd matches the
   *  `.worktrees/<branch>` convention, or the legacy `.wt/<branch>`). */
  async purgeSession(
    sessionId: string,
    opts: { worktree?: boolean } = {},
  ): Promise<{ ok: boolean; worktree?: { removed: boolean; method: string }; history?: boolean }> {
    const params = new URLSearchParams({ purge: '1' });
    if (opts.worktree) params.set('worktree', '1');
    const base = await this.sessionBase(sessionId);
    const resp = await authedFetch(`${base}/sessions/${sessionId}?${params}`, { method: 'DELETE' });
    if (!resp.ok) return { ok: false };
    return resp.json();
  }

  async getCodexInfo(remoteId?: string | null): Promise<import('./codex-models').CodexInfo> {
    const base = remoteId ? await this.ensureRemoteBaseUp(remoteId) : this.serverUrl;
    if (!base) throw new Error('Remote host is unavailable');
    const resp = await authedFetch(`${base}/providers/codex/info`);
    if (!resp.ok) throw new Error(`Unable to load Codex models (${resp.status})`);
    return resp.json();
  }

  async getOpencodeInfo(): Promise<{ available: boolean; models: Array<{ id: string; label: string; providerName: string }>; error?: string }> {
    const resp = await authedFetch(`${this.serverUrl}/providers/opencode/info`);
    if (!resp.ok) return { available: false, models: [] };
    return resp.json();
  }

  /**
   * Cached snapshot of the Claude Agent SDK's `supportedModels()` list,
   * captured the last time any session reported in. Empty array if the
   * bridge has never seen a Claude session boot (fresh install with no
   * prior sessions). Pickers that exist outside a live session read this
   * instead of hardcoding a model list.
   */
  async getClaudeInfo(): Promise<{ models: SupportedModel[] }> {
    const resp = await authedFetch(`${this.serverUrl}/providers/claude/info`);
    if (!resp.ok) return { models: [] };
    return resp.json();
  }

  /**
   * Installed `claude` CLI version vs. the npm dist-tag for the user's update
   * channel. `null` when the bridge couldn't answer.
   */
  async getClaudeVersion(): Promise<ClaudeVersionStatus | null> {
    const resp = await authedFetch(`${this.serverUrl}/providers/claude/version`);
    if (!resp.ok) return null;
    return resp.json();
  }

  /** Runs `claude update` on the bridge host and returns the post-update status. */
  async updateClaude(): Promise<ClaudeUpdateResult> {
    const resp = await authedFetch(`${this.serverUrl}/providers/claude/update`, { method: 'POST' });
    if (!resp.ok) throw new Error(`Update failed (${resp.status})`);
    return resp.json();
  }

  /** Bridge that owns a host's Codex threads: the local one, or the remote's tunnel. */
  private async codexBase(remoteId: string | null): Promise<string> {
    if (!remoteId) return this.serverUrl;
    this.ensureRemoteConn(remoteId);
    const base = await this.ensureRemoteBaseUp(remoteId);
    if (!base) throw new Error(`Couldn't open the tunnel to ${this.remoteMeta.get(remoteId)?.name || remoteId}.`);
    return base;
  }

  /** Codex threads on a host (terminal `codex` runs included), newest first. */
  async getCodexThreads(remoteId: string | null = null, limit = 50): Promise<CodexThread[]> {
    const resp = await authedFetch(`${await this.codexBase(remoteId)}/codex/threads?limit=${limit}`);
    // A bridge older than the importer has no such route.
    if (resp.status === 404) throw new Error('This host has no Codex importer; update its bridge.');
    if (!resp.ok) throw new Error(`Unable to list Codex threads (${resp.status})`);
    return resp.json();
  }

  /** Imports a Codex thread as a session on its host, or tops up the one already holding it. */
  async importCodexThread(threadId: string, remoteId: string | null = null): Promise<{ session: SessionInfo; added: number; created: boolean }> {
    const resp = await authedFetch(`${await this.codexBase(remoteId)}/codex/threads/${encodeURIComponent(threadId)}/import`, { method: 'POST' });
    if (!resp.ok) {
      const detail = await resp.json().catch(() => null) as { error?: string } | null;
      throw new Error(detail?.error || `Import failed (${resp.status})`);
    }
    const result = await resp.json() as { session: SessionInfo; added: number; created: boolean };
    if (remoteId) {
      // Same mapping createSession records, so REST/WS for it route to the remote.
      this.sessionRemote.set(result.session.id, remoteId);
      const meta = this.remoteMeta.get(remoteId);
      result.session.remoteId = remoteId;
      result.session.remoteColor = meta?.color ?? null;
      result.session.remoteName = meta?.name ?? null;
    }
    return result;
  }

  /** Sessions this bridge's previous run left mid-turn (app quit, crash). */
  async getInterruptedSessions(): Promise<InterruptedSession[]> {
    const resp = await authedFetch(`${this.serverUrl}/interrupted-sessions`);
    if (!resp.ok) return [];
    return resp.json();
  }

  /** Sends each session a "continue where you left off" message. */
  async resumeInterruptedSessions(ids: string[]): Promise<{ id: string; ok: boolean; error?: string }[]> {
    const resp = await authedFetch(`${this.serverUrl}/interrupted-sessions/resume`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ ids }),
    });
    if (!resp.ok) throw new Error(`Resume failed (${resp.status})`);
    return resp.json();
  }

  /** Stops offering these sessions (all of them when `ids` is omitted). */
  async dismissInterruptedSessions(ids?: string[]): Promise<void> {
    await authedFetch(`${this.serverUrl}/interrupted-sessions/dismiss`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(ids ? { ids } : {}),
    });
  }

  // ---------------------------------------------------------------------------
  // Claude Code sign-in. Each bridge host has its own CLI credentials, so every
  // call takes the remote it targets (null = the local bridge).
  // ---------------------------------------------------------------------------

  /** Login callback ports forwarded over SSH, per remote, so they can be closed when the flow ends. */
  private loginForwards = new Map<string, number>();

  private async claudeAuthBase(remoteId: string | null): Promise<string> {
    if (!remoteId) return this.serverUrl;
    this.ensureRemoteConn(remoteId);
    const base = await this.ensureRemoteBaseUp(remoteId);
    if (!base) throw new Error(`Remote ${remoteId} is unreachable — its tunnel could not be opened`);
    return base;
  }

  async getClaudeAuth(remoteId: string | null = null): Promise<ClaudeAuthStatus | null> {
    const resp = await authedFetch(`${await this.claudeAuthBase(remoteId)}/providers/claude/auth`);
    if (!resp.ok) return null;
    return resp.json();
  }

  /**
   * Starts a sign-in on the target bridge. For a remote reached over SSH the
   * CLI's callback listener sits on the remote's loopback, so the browser's
   * redirect to `localhost:<port>` would miss it; an `-L <port>:localhost:<port>`
   * over the ControlMaster fixes that. The port must stay the same because it
   * is part of the redirect_uri — if it's taken here, only the paste-the-code
   * path is offered.
   */
  async startClaudeLogin(method: ClaudeLoginMethod, remoteId: string | null = null): Promise<ClaudeLoginStart> {
    const resp = await authedFetch(`${await this.claudeAuthBase(remoteId)}/providers/claude/login`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ method }),
    });
    const body = await resp.json().catch(() => null);
    if (!resp.ok) throw new Error(body?.error || `Sign-in failed to start (${resp.status})`);
    const flow = body as ClaudeLoginFlow;

    if (!remoteId) {
      return { ...flow, automaticReachable: isLoopbackHost(new URL(this.serverUrl).hostname) };
    }
    await this.closeLoginForward(remoteId);
    const port = flow.callbackPort;
    const native = getNative();
    if (!port || !native) return { ...flow, automaticReachable: false };
    try {
      await native.invoke('remote_forward_add', { remoteId, remotePort: port, localPort: port, label: 'Claude login' });
      this.loginForwards.set(remoteId, port);
      return { ...flow, automaticReachable: true };
    } catch {
      return { ...flow, automaticReachable: false };
    }
  }

  /** Current flow on the target bridge. Closes the login forward once it's over. */
  async getClaudeLoginFlow(remoteId: string | null = null): Promise<ClaudeLoginFlow | null> {
    const resp = await authedFetch(`${await this.claudeAuthBase(remoteId)}/providers/claude/login`);
    if (!resp.ok) return null;
    const flow = (await resp.json()) as ClaudeLoginFlow | null;
    if (remoteId && flow?.state !== 'pending') await this.closeLoginForward(remoteId);
    return flow;
  }

  /** Submits the `code#state` the platform page shows after signing in. */
  async submitClaudeLoginCode(code: string, remoteId: string | null = null): Promise<ClaudeLoginFlow> {
    const resp = await authedFetch(`${await this.claudeAuthBase(remoteId)}/providers/claude/login/code`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ code }),
    });
    const body = await resp.json().catch(() => null);
    if (!resp.ok) throw new Error(body?.error || `Code rejected (${resp.status})`);
    const flow = body as ClaudeLoginFlow;
    if (remoteId && flow.state !== 'pending') await this.closeLoginForward(remoteId);
    return flow;
  }

  async cancelClaudeLogin(remoteId: string | null = null): Promise<void> {
    try {
      await authedFetch(`${await this.claudeAuthBase(remoteId)}/providers/claude/login`, { method: 'DELETE' });
    } finally {
      if (remoteId) await this.closeLoginForward(remoteId);
    }
  }

  async logoutClaude(remoteId: string | null = null): Promise<{ ok: boolean; output: string; status: ClaudeAuthStatus }> {
    const resp = await authedFetch(`${await this.claudeAuthBase(remoteId)}/providers/claude/logout`, { method: 'POST' });
    if (!resp.ok) throw new Error(`Sign-out failed (${resp.status})`);
    return resp.json();
  }

  private async closeLoginForward(remoteId: string): Promise<void> {
    const port = this.loginForwards.get(remoteId);
    if (port == null) return;
    this.loginForwards.delete(remoteId);
    await getNative()?.invoke('remote_forward_remove', { remoteId, localPort: port, remotePort: port }).catch(() => {});
  }

  /**
   * Plan usage for every signed-in provider. The bridge caches for a minute;
   * `refresh` bypasses that for the popover's manual refresh.
   */
  async getUsage(refresh = false): Promise<UsageSnapshot> {
    const resp = await authedFetch(`${this.serverUrl}/providers/usage${refresh ? '?refresh=1' : ''}`);
    if (!resp.ok) throw new Error(`Unable to load usage (${resp.status})`);
    return resp.json();
  }

  async updateSession(
    sessionId: string,
    updates: { permissionMode?: string; name?: string; status?: 'open' | 'archived'; disposable?: false },
  ): Promise<SessionInfo> {
    const base = await this.sessionBase(sessionId);
    const resp = await authedFetch(`${base}/sessions/${sessionId}`, {
      method: 'PATCH',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(updates),
    });
    if (!resp.ok) throw new Error(`Failed to update: ${resp.status}`);
    return resp.json();
  }

  /** Hide a session from the tab bar (status=archived). Doesn't stop the
   *  underlying provider — call stopSession separately if you also want to
   *  kill the Claude process. */
  archiveSession(sessionId: string) {
    return this.updateSession(sessionId, { status: 'archived' });
  }

  /** Turn a disposable into a regular session: it stops expiring and leaves
   *  the Disposables folder. */
  keepSession(sessionId: string) {
    return this.updateSession(sessionId, { disposable: false });
  }

  /** Archive before stopping so the stop broadcast cannot briefly resurface
   *  the session with its previous open status. */
  async archiveAndStopSession(sessionId: string): Promise<void> {
    try {
      await this.archiveSession(sessionId);
    } finally {
      await this.stopSession(sessionId);
    }
  }

  /** Bring an archived session back into the tab bar (status=open). Does
   *  NOT auto-resume the provider — that happens lazily when the user
   *  focuses the tab or sends a message. */
  unarchiveSession(sessionId: string) {
    return this.updateSession(sessionId, { status: 'open' });
  }

  /** In-place `/clear`: drops the chat history and resets the provider
   *  session id without renaming or replacing the session. Used for tabs
   *  that can't be archived (e.g. the Telegram bot's main-session), since
   *  external bridges hold a reference to the session id. The next user
   *  message starts a fresh Claude conversation. */
  async clearSessionMessages(sessionId: string): Promise<void> {
    const base = await this.sessionBase(sessionId);
    const resp = await authedFetch(`${base}/sessions/${sessionId}/clear`, {
      method: 'POST',
    });
    if (!resp.ok) throw new Error(`Failed to clear: ${resp.status}`);
  }

  /** Read the `hooks` block from Claude's settings.json — either the
   *  global one at ~/.claude/settings.json, or the project one at
   *  <cwd>/.claude/settings.json. Returns the on-disk path so the UI can
   *  surface it, and a boolean for whether the file exists yet. */
  async getClaudeHooks(scope: HookScope, cwd?: string): Promise<{ path: string; exists: boolean; hooks: ClaudeHooks }> {
    const qs = new URLSearchParams({ scope });
    if (cwd) qs.set('cwd', cwd);
    const resp = await authedFetch(`${this.serverUrl}/claude-hooks?${qs.toString()}`);
    if (!resp.ok) throw new Error(`Failed to read hooks: ${resp.status}`);
    return resp.json();
  }

  /** Write the `hooks` block back to Claude's settings.json. Preserves
   *  every other key in the file (mcpServers, permissions, model, etc.). */
  async setClaudeHooks(scope: HookScope, cwd: string | undefined, hooks: ClaudeHooks): Promise<{ path: string }> {
    const resp = await authedFetch(`${this.serverUrl}/claude-hooks`, {
      method: 'PUT',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ scope, cwd, hooks }),
    });
    if (!resp.ok) throw new Error(`Failed to write hooks: ${resp.status}`);
    return resp.json();
  }

  /** `remoteId` pins the host to browse (`null` = this machine); omit to
   *  follow the focused session. See `remoteUrl`. */
  async listDirs(prefix: string, remoteId?: string | null): Promise<string[]> {
    const resp = await authedFetch(await this.remoteUrl(`${this.serverUrl}/ls?prefix=${encodeURIComponent(prefix)}`, remoteId));
    if (!resp.ok) return [];
    return resp.json();
  }

  /** Home directory of the host `remoteId` names (`null`/omitted = this
   *  machine). Cached per host — the local home and each remote's differ. */
  async getUserHome(remoteId?: string | null): Promise<string> {
    const key = remoteId ?? '';
    const cached = this._userHomeCache.get(key);
    if (cached) return cached;
    const resp = await authedFetch(await this.remoteUrl(`${this.serverUrl}/user-home`, remoteId ?? null));
    if (!resp.ok) return '/';
    const data = await resp.json() as { home?: string };
    const home = data.home || '/';
    this._userHomeCache.set(key, home);
    return home;
  }
  private _userHomeCache = new Map<string, string>();

  async listFiles(dirPath: string): Promise<{ name: string; path: string; type: 'file' | 'dir' }[]> {
    const resp = await authedFetch(await this.remoteUrl(`${this.serverUrl}/files?path=${encodeURIComponent(dirPath)}`));
    if (!resp.ok) return [];
    return resp.json();
  }

  /** `remoteId` pins the bridge (null = local); omitted, it follows the focused session's host. */
  async readFile(path: string, remoteId?: string | null): Promise<{ path: string; content: string } | null> {
    const resp = await authedFetch(await this.remoteUrl(`${this.serverUrl}/file-content?path=${encodeURIComponent(path)}`, remoteId));
    if (!resp.ok) return null;
    return resp.json();
  }

  /** Page of chat history strictly older than `beforeSeq`, oldest-first.
   *  The store only keeps a window of each transcript; the "Show older"
   *  button pulls earlier slices from the server's JSONL-backed state. */
  async fetchOlderMessages(sessionId: string, beforeSeq: number, limit = 200): Promise<{ messages: ChatMessage[]; hasMore: boolean }> {
    const resp = await authedFetch(await this.remoteUrl(`${this.serverUrl}/sessions/${sessionId}/messages?before_seq=${beforeSeq}&limit=${limit}`));
    if (!resp.ok) throw new Error(`Failed to load older messages: ${resp.status}`);
    return resp.json();
  }

  /** Fetch a file's raw bytes (with auth) and return a `data:` URL suitable for
   *  an <img src>. Used by the image preview tab — an <img> can't carry the
   *  Authorization header itself, so we read the blob here and inline it. */
  async readFileDataUrl(path: string): Promise<string | null> {
    const resp = await authedFetch(await this.remoteUrl(`${this.serverUrl}/file-raw?path=${encodeURIComponent(path)}`));
    if (!resp.ok) return null;
    const blob = await resp.blob();
    return await new Promise<string | null>((resolve) => {
      const reader = new FileReader();
      reader.onloadend = () => resolve(typeof reader.result === 'string' ? reader.result : null);
      reader.onerror = () => resolve(null);
      reader.readAsDataURL(blob);
    });
  }

  async writeFile(path: string, content: string, remoteId?: string | null): Promise<boolean> {
    const resp = await authedFetch(await this.remoteUrl(`${this.serverUrl}/file-content`, remoteId), {
      method: 'PUT',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ path, content }),
    });
    return resp.ok;
  }

  /** Read a file's raw bytes for the file-explorer "Download" action. On a
   *  remote session `withActiveRemote` routes this through the SSH tunnel, so
   *  the bytes are read on the remote machine. Returns null on failure. */
  async readFileBytes(path: string): Promise<{ bytes: ArrayBuffer; mime: string } | null> {
    const resp = await authedFetch(await this.remoteUrl(`${this.serverUrl}/file-raw?path=${encodeURIComponent(path)}`));
    if (!resp.ok) return null;
    const mime = resp.headers.get('content-type') || 'application/octet-stream';
    return { bytes: await resp.arrayBuffer(), mime };
  }

  /** Write raw bytes to a file for the file-explorer "Upload" action. On a
   *  remote session this is proxied over the SSH tunnel, so the file lands on
   *  the remote filesystem. */
  async uploadFileBytes(path: string, bytes: ArrayBuffer | Uint8Array): Promise<boolean> {
    const resp = await authedFetch(await this.remoteUrl(`${this.serverUrl}/file-raw?path=${encodeURIComponent(path)}`), {
      method: 'PUT',
      headers: { 'content-type': 'application/octet-stream' },
      body: bytes as BodyInit,
    });
    return resp.ok;
  }

  /** Persist a large pasted snippet under ~/.codiby/<sessionId>/<uuid><.ext>.
   *  Returns the absolute path + generated filename, or null on failure. */
  async saveSnippet(sessionId: string, content: string, ext?: string): Promise<{ path: string; name: string; uuid: string } | null> {
    const resp = await authedFetch(await this.remoteUrl(`${this.serverUrl}/snippet`), {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ sessionId, content, ext }),
    });
    if (!resp.ok) return null;
    return resp.json();
  }

  async deletePath(path: string): Promise<{ ok: boolean; error?: string }> {
    const resp = await authedFetch(await this.remoteUrl(`${this.serverUrl}/file-content?path=${encodeURIComponent(path)}`), { method: 'DELETE' });
    if (resp.ok) return { ok: true };
    const data = await resp.json().catch(() => ({})) as { error?: string };
    return { ok: false, error: data.error || `HTTP ${resp.status}` };
  }

  async renamePath(from: string, to: string): Promise<{ ok: boolean; error?: string }> {
    const resp = await authedFetch(await this.remoteUrl(`${this.serverUrl}/file-rename`), {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ from, to }),
    });
    if (resp.ok) return { ok: true };
    const data = await resp.json().catch(() => ({})) as { error?: string };
    return { ok: false, error: data.error || `HTTP ${resp.status}` };
  }

  async createFile(path: string): Promise<{ ok: boolean; error?: string }> {
    const resp = await authedFetch(await this.remoteUrl(`${this.serverUrl}/file-new`), {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ path, kind: 'file' }),
    });
    if (resp.ok) return { ok: true };
    const data = await resp.json().catch(() => ({})) as { error?: string };
    return { ok: false, error: data.error || `HTTP ${resp.status}` };
  }

  /** `remoteId` pins the host the folder is created on (`null` = this machine);
   *  omit to follow the focused session. The New Session browser must pin, for
   *  the same reason `listDirs` does — see `remoteUrl`. */
  async createDir(path: string, remoteId?: string | null): Promise<{ ok: boolean; error?: string }> {
    const resp = await authedFetch(await this.remoteUrl(`${this.serverUrl}/file-new`, remoteId), {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ path, kind: 'dir' }),
    });
    if (resp.ok) return { ok: true };
    const data = await resp.json().catch(() => ({})) as { error?: string };
    return { ok: false, error: data.error || `HTTP ${resp.status}` };
  }

  async revealInFinder(path: string): Promise<{ ok: boolean; error?: string }> {
    const resp = await authedFetch(`${this.serverUrl}/file-reveal`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ path }),
    });
    if (resp.ok) return { ok: true };
    const data = await resp.json().catch(() => ({})) as { error?: string };
    return { ok: false, error: data.error || `HTTP ${resp.status}` };
  }

  async readFileOriginal(path: string, base?: string | null): Promise<string> {
    const baseParam = base ? `&base=${encodeURIComponent(base)}` : '';
    const resp = await authedFetch(await this.remoteUrl(`${this.serverUrl}/file-original?path=${encodeURIComponent(path)}${baseParam}`));
    if (!resp.ok) return '';
    const data = await resp.json();
    return data.content || '';
  }

  /** A bridge's identity and release. `appVersion` is missing on bridges that
   *  predate it. `null` = this machine's bridge. */
  async getHostInfo(remoteId: string | null): Promise<{
    hostId: string; name: string; appVersion?: string;
    /** The commit the bridge booted from; changes once a self-update restart lands. */
    commit?: string | null;
    canSelfUpdate?: boolean;
    selfUpdateBlocker?: string;
  } | null> {
    const resp = await authedFetch(await this.remoteUrl(`${this.serverUrl}/host`, remoteId));
    if (!resp.ok) return null;
    return resp.json();
  }

  /** Reinstall this app's bridge into a WSL distro (how a WSL remote updates). Runs on the local bridge. */
  async reinstallWslRemote(distro: string): Promise<{ ok: true } | { ok: false; error: string }> {
    const resp = await authedFetch(`${this.serverUrl}/remotes/wsl/install`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ distro }),
    });
    if (resp.ok) return { ok: true };
    const data = await resp.json().catch(() => ({}));
    return { ok: false, error: data?.error || `HTTP ${resp.status}` };
  }

  /** Fast-forward a remote bridge's checkout and restart it (drops its sessions). */
  async selfUpdate(remoteId: string): Promise<
    | { ok: true; restarting: boolean; commit: string; version: string; branch: string }
    | { ok: false; error: string }
  > {
    const resp = await authedFetch(await this.remoteUrl(`${this.serverUrl}/self-update`, remoteId), { method: 'POST' });
    return resp.json().catch(() => ({ ok: false as const, error: `HTTP ${resp.status}` }));
  }

  /** `remoteId` pins the host (`null` = this machine); omit to follow the
   *  focused session. See `remoteUrl`. */
  async getGitInfo(path: string, remoteId?: string | null): Promise<{
    is_git: boolean; branch?: string; top_level?: string;
    worktrees?: { path: string; branch: string }[];
    parent_branch?: string | null;
    package_manager?: string; has_env?: boolean;
  }> {
    const resp = await authedFetch(await this.remoteUrl(`${this.serverUrl}/git-info?path=${encodeURIComponent(path)}`, remoteId));
    if (!resp.ok) return { is_git: false };
    return resp.json();
  }

  // ── Inbox ────────────────────────────────────────────────────────────────
  private async json<T>(path: string, init?: RequestInit): Promise<T> {
    const resp = await authedFetch(`${this.serverUrl}${path}`, init);
    const data = await resp.json().catch(() => ({}));
    if (!resp.ok) throw new Error((data as { error?: string }).error || `${path}: ${resp.status}`);
    return data as T;
  }
  getInbox(): Promise<InboxItem[]> { return this.json('/inbox'); }
  inboxDone(id: string): Promise<unknown> { return this.json(`/inbox/${encodeURIComponent(id)}/done`, { method: 'POST' }); }
  inboxRead(id: string): Promise<unknown> { return this.json(`/inbox/${encodeURIComponent(id)}/read`, { method: 'POST' }); }
  linkInboxSession(id: string, sessionId: string): Promise<unknown> {
    return this.json(`/inbox/${encodeURIComponent(id)}/session`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ sessionId }) });
  }
  refreshInbox(): Promise<unknown> { return this.json('/inbox/refresh', { method: 'POST' }); }
  declineReview(itemId: string): Promise<unknown> { return this.json(`/inbox/${encodeURIComponent(itemId)}/decline-review`, { method: 'POST' }); }
  getSlack(): Promise<{ connections: Record<string, SlackStatus>; manifest: string }> { return this.json('/integrations/slack'); }
  connectSlack(id: string, appToken: string, userToken: string): Promise<SlackStatus> {
    return this.json(`/integrations/slack/${encodeURIComponent(id)}`, { method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ appToken, userToken }) });
  }
  disconnectSlack(id: string): Promise<unknown> { return this.json(`/integrations/slack/${encodeURIComponent(id)}`, { method: 'DELETE' }); }
  moveSlack(from: string, to: string): Promise<SlackStatus> {
    return this.json(`/integrations/slack/${encodeURIComponent(from)}/move`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ to }) });
  }
  slackThread(connectionId: string, channel: string, ts: string, threadTs: string | null, limit?: number): Promise<SlackThreadMessage[]> {
    const q = new URLSearchParams({ channel, ts, ...(threadTs ? { threadTs } : {}), ...(limit ? { limit: String(limit) } : {}) });
    return this.json(`/integrations/slack/${encodeURIComponent(connectionId)}/thread?${q}`);
  }
  slackReact(connectionId: string, channel: string, ts: string, name: string, remove: boolean): Promise<unknown> {
    return this.json(`/integrations/slack/${encodeURIComponent(connectionId)}/react`, {
      method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ channel, ts, name, remove }),
    });
  }
  slackOpenDm(connectionId: string, user: string): Promise<{ channel: string; name: string; avatar?: string }> {
    return this.json(`/integrations/slack/${encodeURIComponent(connectionId)}/dm`, {
      method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ user }),
    });
  }
  searchEmoji(q: string): Promise<EmojiMatch[]> { return this.json(`/integrations/slack-emoji?q=${encodeURIComponent(q)}`); }
  slackReply(connectionId: string, channel: string, threadTs: string | null, text: string, itemId?: string): Promise<unknown> {
    return this.json(`/integrations/slack/${encodeURIComponent(connectionId)}/reply`, {
      method: 'POST', headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ channel, threadTs, text, itemId }),
    });
  }

  /** Overview numbers for a set of (local) sessions over the last `days`.
   *  Null when the bridge predates the endpoint or the request fails. */
  async getOverview(sessionIds: string[], days: number): Promise<OverviewStats | null> {
    try {
      const resp = await authedFetch(`${this.serverUrl}/stats/overview`, {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ sessionIds, days }),
      });
      if (!resp.ok) return null;
      return await resp.json() as OverviewStats;
    } catch {
      return null;
    }
  }

  async getGitModified(root: string, base?: string | null): Promise<{ path: string; staged: boolean; untracked?: boolean; additions?: number; deletions?: number }[]> {
    const baseParam = base ? `&base=${encodeURIComponent(base)}` : '';
    const resp = await authedFetch(await this.remoteUrl(`${this.serverUrl}/git-modified?root=${encodeURIComponent(root)}${baseParam}`));
    if (!resp.ok) return [];
    return resp.json();
  }

  async gitStage(root: string, files: string[], unstage = false): Promise<boolean> {
    const resp = await authedFetch(await this.remoteUrl(`${this.serverUrl}/git-stage`), {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ root, files, unstage }),
    });
    return resp.ok;
  }

  /** Throw away the working-tree changes of `files`: tracked files go back to
   *  the index, untracked ones are deleted. Destructive — confirm first. */
  async gitDiscard(root: string, files: string[]): Promise<boolean> {
    const resp = await authedFetch(await this.remoteUrl(`${this.serverUrl}/git-discard`), {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ root, files }),
    });
    return resp.ok;
  }

  /** `remoteId` pins the host (`null` = this machine); omit to follow the
   *  focused session. See `remoteUrl`. */
  async listBranches(cwd: string, remoteId?: string | null): Promise<{ current: string; local: string[]; remote: string[] }> {
    const resp = await authedFetch(await this.remoteUrl(`${this.serverUrl}/git-branches?cwd=${encodeURIComponent(cwd)}`, remoteId));
    if (!resp.ok) return { current: '', local: [], remote: [] };
    return resp.json();
  }

  /** `remoteId` pins the host (`null` = this machine); omit to follow the
   *  focused session. See `remoteUrl`. */
  async checkoutBranch(cwd: string, branch: string, remoteId?: string | null, opts: {
    /** Clear the local changes that blocked a previous attempt first. */
    resolve?: { mode: 'stash' | 'commit'; message: string; includeUntracked?: boolean };
    /** Undo a `resolve: stash`: pop this stash sha after switching. */
    restoreStash?: string;
  } = {}): Promise<{
    ok: boolean;
    branch?: string;
    previous?: string;
    error?: string;
    warning?: string;
    stash?: { sha: string; message: string };
    /** Set when uncommitted changes blocked the switch. */
    dirty?: { current: string; files: { path: string; status: string; additions?: number; deletions?: number }[] };
    /** Set when the branch is already checked out in another worktree.
     *  The caller can switch its cwd to `path` instead of treating this
     *  as a failure. */
    alreadyInWorktree?: { path: string; branch: string };
  }> {
    const resp = await authedFetch(await this.remoteUrl(`${this.serverUrl}/git-checkout`, remoteId), {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ cwd, branch, ...opts }),
    });
    return resp.json();
  }

  async searchFiles(
    root: string,
    query: string,
    opts: { caseSensitive?: boolean; ignore?: string; signal?: AbortSignal } = {},
  ): Promise<{ file: string; line: number; text: string }[]> {
    const params = new URLSearchParams({ root, q: query });
    params.set('case', opts.caseSensitive ? 'sensitive' : 'insensitive');
    if (opts.ignore && opts.ignore.trim()) params.set('ignore', opts.ignore.trim());
    const resp = await authedFetch(await this.remoteUrl(`${this.serverUrl}/search?${params}`), { signal: opts.signal });
    if (!resp.ok) return [];
    const data = await resp.json();
    return data.results || [];
  }

  async listPullRequests(cwd: string, sessionName?: string): Promise<{ number: number; title: string; headRefName: string; state: string; url: string; isDraft: boolean }[]> {
    const params = new URLSearchParams({ cwd });
    if (sessionName) params.set('session', sessionName);
    const resp = await authedFetch(`${this.serverUrl}/gh-prs?${params}`);
    if (!resp.ok) return [];
    return resp.json();
  }

  // -------------------------------------------------------------------------
  // MCP server config (read/write of ~/.claude/settings.json + <cwd>/.mcp.json)
  // -------------------------------------------------------------------------

  /** Merged view of configured MCP servers (built-ins + user + project). */
  async listMcpServers(cwd?: string | null): Promise<McpServerView[]> {
    const params = new URLSearchParams();
    if (cwd) params.set('cwd', cwd);
    const qs = params.toString();
    const resp = await authedFetch(`${this.serverUrl}/mcp-servers${qs ? `?${qs}` : ''}`);
    if (!resp.ok) return [];
    return resp.json();
  }

  /** Add (or overwrite) a single MCP server entry in the chosen scope. */
  async addMcpServer(input: McpServerInput): Promise<{ ok: boolean; error?: string }> {
    const resp = await authedFetch(`${this.serverUrl}/mcp-servers`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(input),
    });
    return resp.json().catch(() => ({ ok: resp.ok }));
  }

  /** Remove a user/project MCP server by name. Built-ins are rejected. */
  async removeMcpServer(name: string, scope: 'user' | 'project', cwd?: string | null): Promise<{ ok: boolean; error?: string }> {
    const params = new URLSearchParams({ scope });
    if (cwd) params.set('cwd', cwd);
    const resp = await authedFetch(`${this.serverUrl}/mcp-servers/${encodeURIComponent(name)}?${params}`, { method: 'DELETE' });
    return resp.json().catch(() => ({ ok: resp.ok }));
  }

  // -------------------------------------------------------------------------
  // Skills
  // -------------------------------------------------------------------------

  /** List skills for a scope. `root` (the project cwd) is required for 'project'. */
  async listSkills(scope: SkillScope, root?: string | null): Promise<SkillSummary[]> {
    const params = new URLSearchParams({ scope });
    if (root) params.set('root', root);
    const resp = await authedFetch(`${this.serverUrl}/skills?${params}`);
    if (!resp.ok) return [];
    return resp.json();
  }

  /** Read one skill in full (includes raw markdown `content`). */
  async getSkill(id: string): Promise<SkillDetail | null> {
    const resp = await authedFetch(`${this.serverUrl}/skills/${encodeURIComponent(id)}`);
    if (!resp.ok) return null;
    return resp.json();
  }

  /** Create a skill in the given scope. `root` required for 'project'. */
  async createSkill(scope: SkillScope, root: string | null, input: SkillCreateInput): Promise<SkillDetail | { error: string }> {
    const params = new URLSearchParams({ scope });
    if (root) params.set('root', root);
    const resp = await authedFetch(`${this.serverUrl}/skills?${params}`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(input),
    });
    return resp.json().catch(() => ({ error: `HTTP ${resp.status}` }));
  }

  /** Patch a skill by its opaque id. */
  async updateSkill(id: string, patch: SkillUpdateInput): Promise<SkillDetail | { error: string }> {
    const resp = await authedFetch(`${this.serverUrl}/skills/${encodeURIComponent(id)}`, {
      method: 'PUT',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(patch),
    });
    return resp.json().catch(() => ({ error: `HTTP ${resp.status}` }));
  }

  /** Delete a skill by its opaque id. */
  async deleteSkill(id: string): Promise<{ ok: boolean; error?: string }> {
    const resp = await authedFetch(`${this.serverUrl}/skills/${encodeURIComponent(id)}`, { method: 'DELETE' });
    return resp.json().catch(() => ({ ok: resp.ok }));
  }

  // -------------------------------------------------------------------------
  // Agent memory
  //
  // Every host serves its own disk, so each call is pinned to a host: `null`
  // is the local bridge, an id goes through that remote's tunnel. Syncing is
  // a read on one host followed by a write on the other.
  // -------------------------------------------------------------------------

  private async memoryUrl(hostId: string | null, path: string, target?: MemoryTarget): Promise<string> {
    const params = new URLSearchParams();
    if (target) for (const [k, v] of Object.entries(target)) params.set(k, v);
    const qs = params.toString();
    return this.remoteUrl(`${this.serverUrl}${path}${qs ? `?${qs}` : ''}`, hostId);
  }

  private async memoryCall<T>(url: string, init?: RequestInit): Promise<T> {
    const resp = await authedFetch(url, init);
    const body = await resp.json().catch(() => null);
    // A 404 with no JSON means the host's bridge predates the memory API.
    if (!resp.ok) throw new Error(body?.error || (resp.status === 404 ? 'This host needs a newer Codiby Code to show memory' : `HTTP ${resp.status}`));
    return body as T;
  }

  async listMemory(hostId: string | null): Promise<HostMemory> {
    return this.memoryCall(await this.memoryUrl(hostId, '/memory'));
  }

  async readMemory(hostId: string | null, target: MemoryTarget): Promise<{ path: string; content: string; hash: string }> {
    return this.memoryCall(await this.memoryUrl(hostId, '/memory/file', target));
  }

  async writeMemory(hostId: string | null, target: MemoryTarget, content: string): Promise<{ path: string; hash: string }> {
    return this.memoryCall(await this.memoryUrl(hostId, '/memory/file', target), {
      method: 'PUT',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ content }),
    });
  }

  async deleteMemory(hostId: string | null, target: MemoryTarget): Promise<void> {
    await this.memoryCall(await this.memoryUrl(hostId, '/memory/file', target), { method: 'DELETE' });
  }

  async setMemorySharing(hostId: string | null, shareAcrossProviders: boolean): Promise<void> {
    await this.memoryCall(await this.memoryUrl(hostId, '/memory/settings'), {
      method: 'PUT',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ shareAcrossProviders }),
    });
  }

  // -------------------------------------------------------------------------
  // Automations
  //
  // Definitions live on the local bridge only — the scheduler that fires them
  // is a single process, so these always go to `serverUrl` and never to a
  // remote's tunnel.
  // -------------------------------------------------------------------------

  async listAutomations(): Promise<Automation[]> {
    const resp = await authedFetch(`${this.serverUrl}/automations`);
    if (!resp.ok) return [];
    const body = await resp.json().catch(() => null);
    return body?.automations ?? [];
  }

  async createAutomation(input: AutomationInput): Promise<Automation | { error: string }> {
    const resp = await authedFetch(`${this.serverUrl}/automations`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(input),
    });
    const body = await resp.json().catch(() => null);
    if (!resp.ok || !body?.automation) return { error: body?.error || `HTTP ${resp.status}` };
    return body.automation;
  }

  async updateAutomation(id: string, patch: Partial<AutomationInput>): Promise<Automation | { error: string }> {
    const resp = await authedFetch(`${this.serverUrl}/automations/${encodeURIComponent(id)}`, {
      method: 'PATCH',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(patch),
    });
    const body = await resp.json().catch(() => null);
    if (!resp.ok || !body?.automation) return { error: body?.error || `HTTP ${resp.status}` };
    return body.automation;
  }

  async deleteAutomation(id: string): Promise<{ ok: boolean; error?: string }> {
    const resp = await authedFetch(`${this.serverUrl}/automations/${encodeURIComponent(id)}`, { method: 'DELETE' });
    return resp.json().catch(() => ({ ok: resp.ok }));
  }

  /**
   * Fire an automation by hand. The server answers 409 with a `skipped` run
   * when one is already in flight — surfaced as `skipped: true` rather than an
   * error, since it is the concurrency policy working as configured.
   */
  async runAutomation(id: string): Promise<{ run?: AutomationRun; skipped?: boolean; error?: string }> {
    const resp = await authedFetch(`${this.serverUrl}/automations/${encodeURIComponent(id)}/run`, { method: 'POST' });
    const body = await resp.json().catch(() => null);
    if (resp.status === 409) return { skipped: true, run: body?.run, error: body?.error };
    if (!resp.ok) return { error: body?.error || `HTTP ${resp.status}` };
    return { run: body?.run };
  }

  /** Newest-first page of runs. `before` is the `createdAt` cursor from the previous page. */
  async listAutomationRuns(
    id: string,
    options: { limit?: number; before?: number; status?: AutomationRunStatus } = {},
  ): Promise<{ runs: AutomationRun[]; nextCursor: number | null }> {
    const params = new URLSearchParams();
    if (options.limit) params.set('limit', String(options.limit));
    if (options.before) params.set('before', String(options.before));
    if (options.status) params.set('status', options.status);
    const query = params.toString();
    const resp = await authedFetch(
      `${this.serverUrl}/automations/${encodeURIComponent(id)}/runs${query ? `?${query}` : ''}`,
    );
    if (!resp.ok) return { runs: [], nextCursor: null };
    const body = await resp.json().catch(() => null);
    return { runs: body?.runs ?? [], nextCursor: body?.nextCursor ?? null };
  }

  async cancelAutomationRun(automationId: string, runId: string): Promise<{ ok: boolean; error?: string }> {
    const resp = await authedFetch(
      `${this.serverUrl}/automations/${encodeURIComponent(automationId)}/runs/${encodeURIComponent(runId)}/cancel`,
      { method: 'POST' },
    );
    return resp.json().catch(() => ({ ok: resp.ok }));
  }

  /** Sessions on the local bridge an automation can run inside (open ones first). */
  async listAutomationTargets(): Promise<{ id: string; name: string; cwd: string; status: string }[]> {
    try {
      const resp = await authedFetch(`${this.serverUrl}/sessions`);
      if (!resp.ok) return [];
      const list = await resp.json() as { id: string; name: string; cwd: string; status?: string }[];
      return list
        .map(s => ({ id: s.id, name: s.name || s.id, cwd: s.cwd, status: s.status ?? 'open' }))
        .sort((a, b) => Number(a.status !== 'open') - Number(b.status !== 'open') || a.name.localeCompare(b.name));
    } catch {
      return [];
    }
  }

  // -------------------------------------------------------------------------
  // Session resources — pasted images, generated mockups, uploaded files.
  // -------------------------------------------------------------------------

  /** Upload a dropped file into the session's resources on whichever host owns
   *  the session. Resolves to the stored copy's absolute path, or null. */
  async uploadSessionFile(sessionId: string, file: File): Promise<{ path: string } | null> {
    let base: string;
    try { base = await this.sessionBase(sessionId); } catch { return null; }
    const form = new FormData();
    form.append('file', file);
    form.append('kind', 'file');
    const resp = await authedFetch(`${base}/sessions/${encodeURIComponent(sessionId)}/resources`, { method: 'POST', body: form });
    if (!resp.ok) return null;
    return resp.json().catch(() => null);
  }

  /** List a session's resources, newest first. Optionally filter by kind. */
  // ---------------------------------------------------------------------------
  // Requirements.
  //
  // Approving, waiving, deleting and resolving proposals exist ONLY here: the
  // agent's MCP tools are append-only by design, so every one of these calls is
  // a deliberate user action. Mutations return the fresh snapshot, and the
  // server also broadcasts `requirements` over the WS, so callers can rely on
  // either path.
  // ---------------------------------------------------------------------------

  async fetchRequirements(sessionId: string): Promise<RequirementsSnapshot | null> {
    let base: string;
    try { base = await this.sessionBase(sessionId); } catch { return null; }
    const resp = await authedFetch(`${base}/sessions/${encodeURIComponent(sessionId)}/requirements`);
    if (!resp.ok) return null;
    return resp.json().catch(() => null);
  }

  private async requirementsCall(
    sessionId: string,
    path: string,
    init?: RequestInit,
  ): Promise<RequirementsSnapshot | null> {
    let base: string;
    try { base = await this.sessionBase(sessionId); } catch { return null; }
    const resp = await authedFetch(`${base}/sessions/${encodeURIComponent(sessionId)}${path}`, init);
    if (!resp.ok) return null;
    return resp.json().catch(() => null);
  }

  private static jsonInit(method: string, body?: unknown): RequestInit {
    return {
      method,
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body ?? {}),
    };
  }

  setRequirementsTarget(sessionId: string, target: string) {
    return this.requirementsCall(sessionId, '/requirements/target', ClaudeClient.jsonInit('PUT', { target }));
  }

  /** Approve a draft so it becomes binding, or send a locked one back. */
  setRequirementState(
    sessionId: string,
    rid: string,
    action: 'lock' | 'unlock' | 'waive',
    reason?: string,
  ) {
    return this.requirementsCall(
      sessionId,
      `/requirements/${encodeURIComponent(rid)}`,
      ClaudeClient.jsonInit('PATCH', { action, reason }),
    );
  }

  editRequirement(sessionId: string, rid: string, patch: { title?: string; check?: unknown }) {
    return this.requirementsCall(
      sessionId,
      `/requirements/${encodeURIComponent(rid)}`,
      ClaudeClient.jsonInit('PATCH', patch),
    );
  }

  deleteRequirement(sessionId: string, rid: string) {
    return this.requirementsCall(sessionId, `/requirements/${encodeURIComponent(rid)}`, { method: 'DELETE' });
  }

  /** Run every check, or just `ids`. Resolves once the server is done. */
  runRequirements(sessionId: string, ids?: string[]) {
    return this.requirementsCall(sessionId, '/requirements/run', ClaudeClient.jsonInit('POST', ids ? { ids } : {}));
  }

  resolveRequirementProposal(sessionId: string, pid: string, decision: 'approve' | 'reject') {
    return this.requirementsCall(
      sessionId,
      `/proposals/${encodeURIComponent(pid)}/${decision}`,
      ClaudeClient.jsonInit('POST'),
    );
  }

  async fetchRequirementEvents(sessionId: string, limit = 200): Promise<RequirementEvent[]> {
    let base: string;
    try { base = await this.sessionBase(sessionId); } catch { return []; }
    const resp = await authedFetch(
      `${base}/sessions/${encodeURIComponent(sessionId)}/requirements/events?limit=${limit}`,
    );
    if (!resp.ok) return [];
    const data = await resp.json().catch(() => ({})) as { events?: RequirementEvent[] };
    return data.events || [];
  }

  async listResources(sessionId: string, kind?: string): Promise<SessionResource[]> {
    const qs = kind ? `?kind=${encodeURIComponent(kind)}` : '';
    // Resources live on the bridge that owns the session — route to the
    // remote's tunnel base, never the local bridge (which has none of them).
    let base: string;
    try { base = await this.sessionBase(sessionId); } catch { return []; }
    const resp = await authedFetch(`${base}/sessions/${encodeURIComponent(sessionId)}/resources${qs}`);
    if (!resp.ok) return [];
    return resp.json().catch(() => []);
  }

  /** Delete a single resource (blob + manifest entry). */
  async deleteResource(sessionId: string, rid: string): Promise<{ ok: boolean; error?: string }> {
    const base = await this.sessionBase(sessionId);
    const resp = await authedFetch(
      `${base}/sessions/${encodeURIComponent(sessionId)}/resources/${encodeURIComponent(rid)}`,
      { method: 'DELETE' },
    );
    return resp.json().catch(() => ({ ok: resp.ok }));
  }

  /** Token-authed URL for a resource's raw bytes — safe to use as `<img src>`.
   *  Sync, so it routes via the session's last-known tunnel base. */
  resourceRawUrl(sessionId: string, rid: string): string {
    const base = this.baseForSession(sessionId);
    return withToken(`${base}/sessions/${encodeURIComponent(sessionId)}/resources/${encodeURIComponent(rid)}/raw`);
  }

  // ---------------------------------------------------------------------------
  // Published ports — a bridge's local ports pushed out to a browser running
  // somewhere else. The opposite direction to the SSH forwards below.
  //
  // These route to the bridge that OWNS the session, not to this machine's.
  // A session on a remote host publishes on that host, and its
  // `published_ports` broadcast arrives here over the tunnel — so pointing the
  // writes at the local bridge listed ports it could not close, and the ✕
  // came back "This session is not publishing port N".
  // ---------------------------------------------------------------------------

  async listPublishedPorts(sessionId: string): Promise<PublishedPort[]> {
    const base = await this.sessionBase(sessionId);
    const resp = await authedFetch(`${base}/sessions/${encodeURIComponent(sessionId)}/published-ports`);
    if (!resp.ok) throw new Error(`Failed to load published ports (${resp.status})`);
    return resp.json();
  }

  async publishPort(
    sessionId: string,
    body: { port: number; publicPort?: number | null; host?: string; label?: string },
  ): Promise<PublishedPort> {
    const base = await this.sessionBase(sessionId);
    const resp = await authedFetch(`${base}/sessions/${encodeURIComponent(sessionId)}/published-ports`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    });
    if (!resp.ok) {
      // The server sends a readable reason for both 409 (port taken) and 400
      // (bad input); surfacing the status number instead would waste it.
      const detail = await resp.json().catch(() => null);
      throw new Error(detail?.error || `Failed to publish port (${resp.status})`);
    }
    return resp.json();
  }

  async unpublishPort(sessionId: string, publicPort: number): Promise<void> {
    const base = await this.sessionBase(sessionId);
    const resp = await authedFetch(
      `${base}/sessions/${encodeURIComponent(sessionId)}/published-ports/${publicPort}`,
      { method: 'DELETE' },
    );
    if (!resp.ok) {
      const detail = await resp.json().catch(() => null);
      throw new Error(detail?.error || `Failed to close port ${publicPort}`);
    }
  }

  // ---------------------------------------------------------------------------
  // Port forwards (remote sessions only). Electron main owns the SSH
  // ControlMaster now, so add/list/remove go through main IPC keyed by the
  // session's remoteId. No-op for local sessions.
  // ---------------------------------------------------------------------------

  async listPortForwards(sessionId: string): Promise<{ localPort: number; remotePort: number; label?: string }[]> {
    const remoteId = this.sessionRemote.get(sessionId);
    if (!remoteId) return [];
    return (await getNative()?.invoke<{ localPort: number; remotePort: number; label?: string }[]>('remote_forward_list', { remoteId })) ?? [];
  }

  async addPortForward(
    sessionId: string,
    body: { remotePort: number; localPort?: number | null; label?: string },
  ): Promise<{ localPort: number; remotePort: number; label?: string }> {
    const remoteId = this.sessionRemote.get(sessionId);
    if (!remoteId) throw new Error('Port forwards are only available for remote sessions');
    const native = getNative();
    if (!native) throw new Error('Port forwards require the desktop app');
    const { localPort } = await native.invoke<{ localPort: number }>('remote_forward_add', {
      remoteId, remotePort: body.remotePort, localPort: body.localPort ?? null, label: body.label,
    });
    return { localPort, remotePort: body.remotePort, label: body.label };
  }

  async removePortForward(sessionId: string, localPort: number, remotePort: number): Promise<void> {
    const remoteId = this.sessionRemote.get(sessionId);
    if (!remoteId) return;
    await getNative()?.invoke('remote_forward_remove', { remoteId, localPort, remotePort });
  }

  // ---------------------------------------------------------------------------
  // Preferences (tab groups, ordering, closed sessions) — shared with the
  // desktop UI so both views agree on which sessions are "open" and how they
  // are grouped.
  // ---------------------------------------------------------------------------

  async getPreferences(): Promise<Record<string, unknown>> {
    const resp = await authedFetch(`${this.serverUrl}/preferences`);
    if (!resp.ok) return {};
    return resp.json();
  }

  /** Host platform plus the Windows terminal shells it has installed. `shells`
   *  is empty off Windows, where terminals use `$SHELL`. */
  async getTerminalShells(): Promise<{ platform: string; shells: WindowsShellOption[] }> {
    const resp = await authedFetch(`${this.serverUrl}/terminal-shells`);
    if (!resp.ok) return { platform: '', shells: [] };
    return resp.json();
  }

  async updatePreferences(patch: Record<string, unknown>): Promise<boolean> {
    const resp = await authedFetch(`${this.serverUrl}/preferences`, {
      method: 'PUT',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(patch),
    });
    return resp.ok;
  }

  /** Write preferences on a *remote's* bridge, through its tunnel.
   *
   *  A remote's folders are its own file's to keep — `persistPrefs` strips them
   *  on the way out precisely so they never land in ours — which left the
   *  sidebar rendering folders that no menu could touch. Sending the write to
   *  the machine that owns them is the missing half: it persists there and
   *  comes back to every viewer through that bridge's `preferences` broadcast.
   *
   *  Throws when the tunnel can't be opened, like every other pinned call. */
  async updateRemotePreferences(remoteId: string, patch: Record<string, unknown>): Promise<boolean> {
    this.ensureRemoteConn(remoteId);
    const base = await this.ensureRemoteBaseUp(remoteId);
    if (!base) throw new Error(`Remote ${remoteId} is unreachable — its tunnel could not be opened`);
    const resp = await authedFetch(`${base}/preferences`, {
      method: 'PUT',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(patch),
    });
    return resp.ok;
  }

  /** Read the user's keyboard-shortcut overrides (command id → chord, or null
   *  to force-unbind). Defaults live in the frontend registry, not here. */
  async getKeybindings(): Promise<Record<string, string | null>> {
    const resp = await authedFetch(`${this.serverUrl}/keybindings`);
    if (!resp.ok) return {};
    return resp.json();
  }

  /** Replace the whole override map (not a merge — sending without a key
   *  deletes that override). The server persists and broadcasts the result. */
  async updateKeybindings(overrides: Record<string, string | null>): Promise<boolean> {
    const resp = await authedFetch(`${this.serverUrl}/keybindings`, {
      method: 'PUT',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify(overrides),
    });
    return resp.ok;
  }

  async saveCommands(sessionId: string, commands: string[]): Promise<void> {
    await authedFetch(`${this.serverUrl}/save-commands`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ sessionId, commands }),
    });
  }

  async getFileIndex(root: string): Promise<{ name: string; path: string; rel: string; type?: 'file' | 'dir' }[]> {
    const resp = await authedFetch(await this.remoteUrl(`${this.serverUrl}/file-index?root=${encodeURIComponent(root)}`));
    if (!resp.ok) return [];
    return resp.json();
  }

  createWorktree(
    repoPath: string,
    branch: string,
    opts: {
      /** When false, attach the existing `branch` into the worktree instead
       *  of creating a fresh one. Defaults to true (create new). */
      new_branch?: boolean;
      copy_env?: boolean;
      install_deps?: boolean;
      copy_node_modules?: boolean;
      link_node_modules?: boolean;
      package_manager?: string;
      /** Base the new branch on this existing branch instead of HEAD. Only
       *  used when `new_branch` is true. */
      source_branch?: string;
      /** When `source_branch` is set, fetch origin for it first and use
       *  `origin/<source_branch>` as the start-point. */
      pull_source?: boolean;
    },
    callbacks: {
      onLog: (line: string) => void;
      onDone: (result: { path: string; branch: string }) => void;
      onError: (err: string) => void;
    },
    /** Host that owns `repoPath` — `null` for this machine, a remote id for a
     *  remote. This POST used to go to the local bridge unconditionally, so
     *  creating a worktree for a remote repo asked the local git to operate on
     *  a path that doesn't exist here: HTTP 500. */
    remoteId?: string | null,
  ): { abort: () => void } {
    const ctrl = new AbortController();
    this.remoteUrl(`${this.serverUrl}/worktree`, remoteId).then((url) => authedFetch(url, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ repo_path: repoPath, branch, ...opts }),
      signal: ctrl.signal,
    })).then(async (resp) => {
      if (!resp.ok || !resp.body) {
        // Surface the server's message, not just the status — "HTTP 500" on its
        // own says nothing about which host refused or why.
        const detail = await resp.text().catch(() => '');
        callbacks.onError(`HTTP ${resp.status}${detail ? ` — ${detail.slice(0, 300)}` : ''}`);
        return;
      }
      const reader = resp.body.getReader();
      const decoder = new TextDecoder();
      let buf = '';
      // Dispatch by `event:` line. The server sends raw strings for log/error
      // and a JSON envelope for done — blindly JSON.parsing every data line
      // silently dropped errors like "Branch already exists" and left the
      // form spinning forever.
      let evt: string | null = null;
      while (true) {
        const { done, value } = await reader.read();
        if (done) break;
        buf += decoder.decode(value, { stream: true });
        const lines = buf.split('\n');
        buf = lines.pop() || '';
        for (const line of lines) {
          if (line.startsWith('event: ')) { evt = line.slice(7).trim(); continue; }
          if (!line.startsWith('data: ')) { if (line === '') evt = null; continue; }
          const raw = line.slice(6);
          if (evt === 'log') callbacks.onLog(raw);
          else if (evt === 'error') callbacks.onError(raw);
          else if (evt === 'done') {
            try {
              const data = JSON.parse(raw);
              if (data?.path) callbacks.onDone(data);
            } catch (e) { callbacks.onError(String(e)); }
          }
        }
      }
    }).catch((e) => { if (!ctrl.signal.aborted) callbacks.onError(e.message); });
    return { abort: () => ctrl.abort() };
  }

  /** Remove an existing git worktree by path. Rejects (with the server's
   *  message) when git refuses — e.g. trying to remove the main worktree.
   *  `remoteId` pins the host that owns the worktree (`null` = this machine). */
  async removeWorktree(repoPath: string, worktreePath: string, remoteId?: string | null): Promise<{ ok: boolean; removed?: boolean }> {
    const resp = await authedFetch(await this.remoteUrl(`${this.serverUrl}/worktree/remove`, remoteId), {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ repo_path: repoPath, worktree_path: worktreePath }),
    });
    if (!resp.ok) {
      let msg = `HTTP ${resp.status}`;
      try { const j = await resp.json(); if (j?.error) msg = j.error; } catch {}
      throw new Error(msg);
    }
    return resp.json();
  }

  /** Retroactive grouping of the sessions sitting loose in the sidebar.
   *
   *  `apply: false` (the default) plans without writing — that is what the
   *  confirmation dialog shows. `apply: true` performs it in one preferences
   *  write and returns the same summary. The plan is recomputed on apply, so
   *  the two can drift only by whatever changed in between.
   *
   *  Local-only: the rules need git to resolve each session's repo root, so
   *  this always talks to this machine's bridge. Sessions on a remote bridge
   *  are not part of the plan. */
  /** `remote`: remote sessions that are loose in the merged sidebar, to be
   *  filed into this machine's groups along with the local ones. */
  async autoGroupSessions(apply = false, remote: { id: string; cwd: string }[] = []): Promise<{
    groups: { name: string; groupId: string | null; exists: boolean; sessionIds: string[] }[];
    moved: number;
  }> {
    const resp = await authedFetch(`${this.serverUrl}/sessions/auto-group`, {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ dryRun: !apply, remote }),
    });
    if (!resp.ok) {
      let msg = `HTTP ${resp.status}`;
      try { const j = await resp.json(); if (j?.error) msg = j.error; } catch {}
      throw new Error(msg);
    }
    return resp.json();
  }

  destroy() {
    this.destroyed = true;
    this.tunnelStatusUnlisten?.();
    this.tunnelStatusUnlisten = null;
    if (this.bgCloseTimer) { clearTimeout(this.bgCloseTimer); this.bgCloseTimer = null; }
    if (typeof document !== 'undefined') {
      if (this.visibilityHandler) {
        document.removeEventListener('visibilitychange', this.visibilityHandler);
        this.visibilityHandler = null;
      }
      if (this.pageHideHandler) {
        window.removeEventListener('pagehide', this.pageHideHandler);
        this.pageHideHandler = null;
      }
      if (this.pageShowHandler) {
        window.removeEventListener('pageshow', this.pageShowHandler);
        this.pageShowHandler = null;
      }
    }
    this.localConn.destroy();
    for (const [rid, c] of this.remoteConns) { c.destroy(); this.releaseRemote(rid); }
    this.remoteConns.clear();
  }
}
