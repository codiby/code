/**
 * Server-side session state management.
 * Each session has its own state, persisted to disk.
 * The server is the single source of truth.
 */

import { randomUUID } from 'crypto';
import { loadMessages, loadTasks, loadUIState, saveTasks, saveUIState, appendMessage } from './storage';
import { markUserMessage, touchSession, unarchiveSession } from './sessions';
import { trackTurnState } from './interrupted';
import { pruneTasks, restoreStoredTasks } from './tasks';
import type { ProviderModelInfo, QueuedMessage, SubagentTask } from '../provider/types';

export interface ChatMessage {
  id: string;
  role: 'user' | 'assistant' | 'system';
  content: string;
  timestamp: number;
  seq?: number;
  images?: { media_type: string; data: string }[];
  toolName?: string;
  toolInput?: unknown;
  isToolResult?: boolean;
  toolUseId?: string;
  /**
   * When this message was produced by a sub-agent (spawned via the Agent
   * tool), this is the `tool_use` id of the parent Agent invocation. The
   * frontend groups every message sharing this id under the Agent card.
   */
  parentToolUseId?: string | null;
  /** SDK agent id of the sub-agent that produced this message (= its task id). */
  agentId?: string | null;
  autoApproved?: boolean;
  isError?: boolean;
  /**
   * Set on assistant messages whose `content` is the model's reasoning summary
   * (Anthropic `thinking` / `redacted_thinking` block). Rendered as a separate
   * collapsible bubble in the chat — distinct from regular assistant text.
   */
  isThinking?: boolean;
  /** True when the underlying block was `redacted_thinking` (content is a
   *  placeholder; the real reasoning is encrypted). */
  thinkingRedacted?: boolean;
  isTerminal?: boolean;
  terminalCommand?: string;
  /** Display name shown as the chat launch chip's title and as the
   *  terminals panel tab label, so the chat shows "api" instead of the
   *  cwd or full command. */
  terminalName?: string;
  exitCode?: number;
  /** Set on `isTerminal` messages produced by the `spawn_terminal` SDK tool —
   *  i.e. background processes the model started for the user (dev servers,
   *  watchers, log tails). The chat stream renders these inline; legacy
   *  `isTerminal` reattach messages without this flag stay hidden until the
   *  user opens them from the Processes panel. */
  isManagedTerminal?: boolean;
  // Interactive PTY terminal (spawned via the `/terminal` slash command on
  // the FE, or the `spawn_terminal` SDK tool on the bridge). Renders as an
  // xterm bubble in the sticky bottom shell panel.
  isInteractiveTerminal?: boolean;
  procId?: string;
  terminalExited?: boolean;
  terminalExitCode?: number;
  terminalCwd?: string;
  costUsd?: number;
  durationMs?: number;
  usage?: { input_tokens?: number; output_tokens?: number };
  model?: string;
  /** User messages: the client, device, network and route they came from. */
  origin?: import('../network/message-origin').MessageOrigin;
  /** Agent session only: the channel a user message arrived from (badge in the UI). */
  source?: {
    channelType: string;
    channelId: string;
    peerName?: string;
    trusted: boolean;
  };
}

export interface PermissionRequest {
  requestId: string;
  toolName: string;
  displayName?: string;
  description?: string;
  input: Record<string, unknown>;
  title?: string;
}

export interface SessionUIState {
  input: string;
  inputHistory: string[];
  openFile: { path: string; content: string } | null;
  openTerminalId: string | null;
  diffView: { path: string; original: string; modified: string } | null;
  editorFullWidth: boolean;
  reviewMode: boolean;
  reviewComments: Record<string, unknown[]>;
  reviewFiles: string[];
  reviewIndex: number;
  todos: { content: string; status: string; activeForm?: string }[];
}

export interface SessionState {
  messages: ChatMessage[];
  partialText: string;
  /**
   * Live-streaming thinking text — appended to as `thinking_delta` events
   * arrive over the SDK's partial-message channel. Replaced (not appended)
   * by each broadcast: each `partial_thinking` payload carries the full
   * accumulated text. Cleared when the matching permanent `isThinking`
   * ChatMessage is committed, on turn complete, or on session error/exit.
   */
  partialThinking: string;
  isStreaming: boolean;
  isCompacting?: boolean;
  /**
   * The previous turn ended without an `onTurnComplete` — usually a provider
   * crash, hard exit, or socket teardown mid-tool. Set in the bridge when the
   * runtime dies while `isStreaming` was true; cleared the next time the
   * session sees activity (new prompt, new assistant event). Drives a red
   * indicator in the UI so the user knows the last turn died.
   */
  wasInterrupted: boolean;
  permRequest: PermissionRequest | null;
  initInfo: {
    tools: string[];
    cwd: string;
    version: string;
    slashCommands: string[];
    model: string;
    permissionMode: string;
  } | null;
  /**
   * Models the provider exposes for the model picker. Populated by the
   * adapter once the live session is responsive (e.g. Claude Agent SDK's
   * `runtime.supportedModels()`). Empty until the probe lands; the frontend
   * falls back to its built-in list while it's still empty.
   */
  supportedModels: ProviderModelInfo[];
  /** User messages currently waiting in `ProviderSessionBase`'s turn queue. */
  queuedMessages: QueuedMessage[];
  /**
   * Sub-agent / workflow tasks by task id (see session/tasks.ts). Replace the
   * map, never mutate it: a new map is what schedules its tasks.json write.
   */
  tasks?: Record<string, SubagentTask>;
  ui: SessionUIState;
}

const sessionStates = new Map<string, SessionState>();
const messageIdSets = new Map<string, Set<string>>();
const sessionSeqCounters = new Map<string, number>();

// Debounce timers for saving UI state
const saveTimers = new Map<string, ReturnType<typeof setTimeout>>();

export function emptyUIState(): SessionUIState {
  return {
    input: '',
    inputHistory: [],
    openFile: null,
    openTerminalId: null,
    diffView: null,
    editorFullWidth: false,
    reviewMode: false,
    reviewComments: {},
    reviewFiles: [],
    reviewIndex: 0,
    todos: [],
  };
}

export function emptyState(): SessionState {
  return {
    messages: [],
    partialText: '',
    partialThinking: '',
    isStreaming: false,
    isCompacting: false,
    wasInterrupted: false,
    permRequest: null,
    initInfo: null,
    supportedModels: [],
    queuedMessages: [],
    ui: emptyUIState(),
  };
}

export function getSessionState(sessionId: string): SessionState {
  let state = sessionStates.get(sessionId);
  if (!state) {
    state = emptyState();
    // Load persisted data
    const msgs = loadMessages(sessionId) as ChatMessage[];
    if (msgs.length > 0) {
      state.messages = msgs;
      const idSet = new Set<string>();
      let maxSeq = 0;
      for (const m of msgs) {
        if (m.id) idSet.add(m.id);
        if (typeof m.seq === 'number' && m.seq > maxSeq) maxSeq = m.seq;
      }
      messageIdSets.set(sessionId, idSet);
      sessionSeqCounters.set(sessionId, maxSeq);
    }
    const uiData = loadUIState(sessionId) as Partial<SessionUIState>;
    state.ui = { ...emptyUIState(), ...uiData };
    // The Agents panel's records from the previous run. Whatever was still
    // running died with that run's provider: it comes back stopped, and the
    // settled copy is written back so its end time stays put.
    const stored = loadTasks(sessionId);
    const { tasks, settled } = restoreStoredTasks(stored.tasks, stored.savedAt);
    if (Object.keys(tasks).length) state.tasks = tasks;
    sessionStates.set(sessionId, state);
    if (settled) scheduleTaskSave(sessionId);
    // The bridge dying mid-tool leaves a tool_use on disk with no matching
    // tool_result — the UI keys "still running" off that pairing, so the
    // amber dot would stick forever after a restart. Synthesize an error
    // result for each orphan now so the chat reflects reality.
    healOrphanedToolUses(sessionId, 'No result: the bridge restarted before this tool finished.');
  }
  return state;
}

/**
 * Tools that drive the dedicated todo panel rather than the chat transcript.
 * The legacy snapshot tool (`TodoWrite`) and the Claude Code preset's
 * incremental Task tools all surface as todo state, never as paired
 * tool_use/tool_result chat messages.
 */
const TODO_PANEL_TOOLS = new Set(['TodoWrite', 'TaskCreate', 'TaskUpdate', 'TaskGet', 'TaskList']);

/**
 * Append a synthetic error tool_result for every tool_use in this session
 * that doesn't already have a matching tool_result. Safe to call repeatedly:
 * once a tool_use is paired, it's skipped on subsequent calls.
 *
 * Used in two places:
 *  - On cold session load (bridge restart healed in `getSessionState`).
 *  - On user interrupt, when in-flight tools won't ever produce a real
 *    result.
 */
export function healOrphanedToolUses(sessionId: string, reason: string): ChatMessage[] {
  const state = sessionStates.get(sessionId);
  if (!state) return [];
  const resultIds = new Set<string>();
  for (const m of state.messages) {
    if (m.isToolResult && m.toolUseId) resultIds.add(m.toolUseId);
  }
  const orphans: ChatMessage[] = [];
  for (const m of state.messages) {
    // Skip the todo-panel tools — they're tracked via the todos UI state, not
    // chat tool_results, so they never have a paired result by design.
    if (!m.toolName || m.isToolResult) continue;
    if (TODO_PANEL_TOOLS.has(m.toolName)) continue;
    if (!m.id) continue;
    if (resultIds.has(m.id)) continue;
    orphans.push(m);
  }
  const added: ChatMessage[] = [];
  for (const orphan of orphans) {
    const synthetic: ChatMessage = {
      id: randomUUID(),
      role: 'assistant',
      content: reason,
      timestamp: Date.now(),
      isToolResult: true,
      toolUseId: orphan.id,
      parentToolUseId: orphan.parentToolUseId ?? null,
      isError: true,
    };
    if (addMessage(sessionId, synthetic)) added.push(synthetic);
  }
  return added;
}

export function updateSessionState(sessionId: string, fn: (state: SessionState) => SessionState): SessionState {
  const current = getSessionState(sessionId);
  const next = fn(current);
  sessionStates.set(sessionId, next);
  // Mirror "mid-turn" to disk so a turn cut off by the bridge dying can be offered for resume.
  if (current.isStreaming !== next.isStreaming) trackTurnState(sessionId, next.isStreaming);
  if (current.tasks !== next.tasks) scheduleTaskSave(sessionId);
  return next;
}

// ---------------------------------------------------------------------------
// tasks.json — the task map, mirrored to disk
// ---------------------------------------------------------------------------

/**
 * At most one write per session per this long. A running workflow reports
 * progress every second or so: a debounce that restarts on each event would
 * never fire while it runs, so the first change arms the write and the ones
 * after it ride along.
 */
const TASK_SAVE_MS = 1_000;
const taskSaveTimers = new Map<string, ReturnType<typeof setTimeout>>();
let exitFlushArmed = false;

function writeTasks(sessionId: string): void {
  const state = sessionStates.get(sessionId);
  if (!state) return;
  try {
    saveTasks(sessionId, pruneTasks(state.tasks ?? {}));
  } catch {
    // Best effort: the in-memory map stays authoritative for this run.
  }
}

function scheduleTaskSave(sessionId: string): void {
  if (taskSaveTimers.has(sessionId)) return;
  if (!exitFlushArmed) {
    exitFlushArmed = true;
    // A clean shutdown (SIGTERM → process.exit) writes what is still pending.
    process.once('exit', flushTaskSaves);
  }
  const timer = setTimeout(() => {
    taskSaveTimers.delete(sessionId);
    writeTasks(sessionId);
  }, TASK_SAVE_MS);
  timer.unref?.();
  taskSaveTimers.set(sessionId, timer);
}

/** Write every pending task map now (shutdown, tests). */
export function flushTaskSaves(): void {
  for (const [sessionId, timer] of [...taskSaveTimers]) {
    clearTimeout(timer);
    taskSaveTimers.delete(sessionId);
    writeTasks(sessionId);
  }
}

/** Last message or tool call per session, for the idle shutdown in
 *  session/idle-shutdown.ts. In-memory only: after a restart every session
 *  starts stopped, and starting one marks it. */
const lastActivityAt = new Map<string, number>();

export function markSessionActivity(sessionId: string) {
  lastActivityAt.set(sessionId, Date.now());
}

export function getLastActivityAt(sessionId: string): number | undefined {
  return lastActivityAt.get(sessionId);
}

/** Returns true if message was added, false if duplicate */
export function addMessage(sessionId: string, msg: ChatMessage): boolean {
  const state = getSessionState(sessionId);
  // Deduplicate by ID only. A prior content+role scan (inherited from the
  // pre-SDK CLI-pipe design) was dropping legitimate repeats — e.g.
  // identical short assistant texts or tool-results with matching stdout,
  // which happens constantly in bypassPermissions mode.
  let idSet = messageIdSets.get(sessionId);
  if (!idSet) { idSet = new Set(); messageIdSets.set(sessionId, idSet); }
  if (idSet.has(msg.id)) return false;
  idSet.add(msg.id);
  const nextSeq = (sessionSeqCounters.get(sessionId) ?? 0) + 1;
  sessionSeqCounters.set(sessionId, nextSeq);
  msg.seq = nextSeq;
  state.messages.push(msg);
  appendMessage(sessionId, msg);
  markSessionActivity(sessionId);
  // Bump the session's last-activity timestamp so the archive dropdown
  // shows recently active conversations first. Skip pure tool bookkeeping
  // (tool_use notifications + tool_results) — those spam Date.now() on
  // every Read/Bash/Edit and would otherwise drown out real exchanges.
  if (!msg.toolName && !msg.isToolResult) {
    // The session list sorts by what the user sent last. The message's own
    // timestamp, not now: imported/replayed history keeps its real time.
    if (msg.role === 'user') markUserMessage(sessionId, msg.timestamp || Date.now(), msg.content);
    // A new incoming user message should pull an archived session back into
    // the list. unarchiveSession already bumps updatedAt + persists when it
    // flips the status, so only fall back to a plain touch otherwise.
    if (!(msg.role === 'user' && unarchiveSession(sessionId))) {
      touchSession(sessionId);
    }
  }
  return true;
}

export function updateUIState(sessionId: string, partial: Partial<SessionUIState>) {
  const state = getSessionState(sessionId);
  Object.assign(state.ui, partial);
  // Debounced persist
  clearTimeout(saveTimers.get(sessionId));
  saveTimers.set(sessionId, setTimeout(() => {
    saveUIState(sessionId, state.ui as unknown as Record<string, unknown>);
  }, 500));
}

export function clearSessionState(sessionId: string) {
  sessionStates.delete(sessionId);
  messageIdSets.delete(sessionId);
  sessionSeqCounters.delete(sessionId);
  clearTimeout(saveTimers.get(sessionId));
  clearTimeout(taskSaveTimers.get(sessionId));
  taskSaveTimers.delete(sessionId);
}

const MAX_CLIENT_MESSAGES = 200;

/**
 * A sub-agent's own text and thinking (forwarded with `forwardSubagentText`).
 * Kept in the transcript for the Agents window, but out of the chat's
 * history window: one workflow agent writes hundreds of these and would push
 * the actual conversation out of the last-200 slice. Its tool calls still
 * count, as they always did — the Agent card nests them.
 */
export function isSubagentChatter(m: ChatMessage): boolean {
  return !!(m.agentId || m.parentToolUseId) && !m.toolName && !m.isToolResult;
}

/** Everything one sub-agent produced, oldest first — for the Agents window. */
export function getTaskMessages(sessionId: string, taskId: string, toolUseId?: string | null): ChatMessage[] {
  return getSessionState(sessionId).messages.filter(m =>
    m.agentId === taskId || (!m.agentId && !!toolUseId && m.parentToolUseId === toolUseId),
  );
}

/** Page of history strictly older than `beforeSeq`, oldest-first. Backs the
 *  frontend's "Show older" paging: the client only holds a window of the
 *  transcript and pulls earlier slices from here on demand. */
export function getOlderMessages(sessionId: string, beforeSeq: number, limit: number) {
  const older = getSessionState(sessionId).messages.filter(
    m => typeof m.seq === 'number' && m.seq < beforeSeq && !isSubagentChatter(m),
  );
  const messages = older.slice(-limit);
  return { messages, hasMore: older.length > messages.length };
}

/**
 * Messages after `afterSeq` (and before `beforeSeq`), for a client that already
 * holds everything up to `afterSeq` and only needs to catch up. If more than
 * `limit` arrived, only the newest `limit` come back with `gap: true`: the
 * client can't stitch that onto what it has and must replace it instead.
 */
export function getNewerMessages(sessionId: string, afterSeq: number, beforeSeq: number, limit: number) {
  const msgs = getSessionState(sessionId).messages;
  const newer = msgs.filter(
    m => typeof m.seq === 'number' && m.seq > afterSeq && m.seq < beforeSeq && !isSubagentChatter(m),
  );
  const gap = newer.length > limit;
  const messages = gap ? newer.slice(-limit) : newer;
  const firstSeq = messages[0]?.seq ?? beforeSeq;
  const hasMore = msgs.some(m => typeof m.seq === 'number' && m.seq < firstSeq);
  return { messages, hasMore, gap, afterSeq };
}

export function getStateForClient(sessionId: string) {
  const state = getSessionState(sessionId);
  const msgs = state.messages.some(isSubagentChatter) ? state.messages.filter(m => !isSubagentChatter(m)) : state.messages;
  return {
    messages: msgs.length > MAX_CLIENT_MESSAGES ? msgs.slice(-MAX_CLIENT_MESSAGES) : msgs,
    totalMessages: msgs.length,
    tasks: state.tasks ?? {},
    partialText: state.partialText,
    partialThinking: state.partialThinking,
    isStreaming: state.isStreaming,
    isCompacting: !!state.isCompacting && state.isStreaming && !state.wasInterrupted,
    wasInterrupted: state.wasInterrupted,
    permRequest: state.permRequest,
    initInfo: state.initInfo,
    supportedModels: state.supportedModels,
    queuedMessages: state.queuedMessages,
    ...state.ui,
  };
}
