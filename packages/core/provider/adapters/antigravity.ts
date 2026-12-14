/**
 * Google Antigravity adapter. Antigravity ships no TypeScript SDK (its SDK is
 * Python-only), but its CLI is an ACP server: `agy acp` speaks JSON-RPC over
 * stdio, streams `session/update` notifications, and asks for tool approval
 * with `session/request_permission`. One `agy acp` process per Codiby session.
 *
 * Credentials belong to the CLI (OS keychain), so a signed-out CLI fails
 * `session/new` with ACP's -32000. Sign-in is driven separately by
 * handlers/antigravity-auth.ts.
 *
 * Tool calls are renamed to Claude's vocabulary (`Bash`, `Read`, `Edit`,
 * `Write`, `Grep`) so the bridge's mode-based auto-approval and the UI's tool
 * steps treat them like any other provider's.
 */
import { randomUUID } from 'node:crypto';
import type { EffortLevel, ImageInput, McpServerSpec, PermissionMode, ProviderEvents, ProviderSession, SpawnOptions, TokenUsage } from '../types';
import { Adapter } from '../adapter';
import { ProviderSessionBase } from '../session';
import { ACP_AUTH_REQUIRED, AcpError, AcpProcess, type AcpConnect, type AcpConnection } from '../acp';
import { codibySystemPrompt } from '../system-prompt';
import { requireAgy } from '../antigravity-runtime';

const CLIENT_INFO = { name: 'codiby_code', title: 'Codiby Code', version: '1' };
/** How long `interrupt()` blocks the caller before the cancel finishes in the background. */
const INTERRUPT_WAIT_MS = 5_000;

export const NOT_SIGNED_IN = 'Antigravity is not signed in on this computer. Sign in to Antigravity and restart the session.';

type AcpMcpServer =
  | { type: 'http' | 'sse'; name: string; url: string; headers: { name: string; value: string }[] }
  | { name: string; command: string; args: string[]; env: { name: string; value: string }[] };

/** ACP's MCP list. In-process SDK servers cannot cross the process boundary. Exported for tests. */
export function acpMcpServers(specs?: Record<string, McpServerSpec>): AcpMcpServer[] {
  const pairs = (record?: Record<string, string>) => Object.entries(record || {}).map(([name, value]) => ({ name, value }));
  const servers: AcpMcpServer[] = [];
  for (const [name, spec] of Object.entries(specs || {})) {
    if (spec.type === 'http' || spec.type === 'sse') servers.push({ type: spec.type, name, url: spec.url, headers: pairs(spec.headers) });
    else if (spec.type === 'stdio') servers.push({ name, command: spec.command, args: spec.args || [], env: pairs(spec.env) });
  }
  return servers;
}

/** Codiby permission mode → `agy` agent mode. Bypass runs in `auto`; the bridge approves whatever it still asks. */
export function agyMode(mode: PermissionMode): string {
  return mode === 'acceptEdits' ? 'accept-edits' : mode === 'plan' ? 'plan' : mode === 'bypassPermissions' ? 'auto' : 'default';
}

/** `agy`'s top thinking level is `xhigh`. */
export function agyEffort(effort?: EffortLevel | null): string | null {
  if (!effort) return null;
  return effort === 'max' ? 'xhigh' : effort;
}

/** Splits a stored `gemini-4-neon-high` into the base model and its level. */
export function splitAgyModel(model: string): { model: string; effort: string | null } {
  const m = model.match(/^(.*)-(low|medium|high|xhigh)$/);
  return m ? { model: m[1]!, effort: m[2]! } : { model, effort: null };
}

type ToolRecord = {
  id: string;
  name: string;
  kind: string;
  title: string;
  rawInput: Record<string, any>;
  content: any[];
  locations: { path: string }[];
  emitted: boolean;
  finished: boolean;
};

const pick = (input: Record<string, any>, ...keys: string[]) => {
  for (const key of keys) if (typeof input[key] === 'string' && input[key]) return input[key] as string;
  return undefined;
};

/**
 * `agy` names MCP tools `mcp_<server>_<tool>`; Claude's `mcp__<server>__<tool>`
 * is what the bridge's pre-approvals (e.g. `ui_rename_session`) match on.
 * Server names may contain `_`, so they are matched against the known list.
 * Exported for tests.
 */
export function claudeMcpName(name: string, servers: string[]): string {
  for (const server of [...servers].sort((a, b) => b.length - a.length)) {
    const prefix = `mcp_${server}_`;
    if (name.startsWith(prefix) && name.length > prefix.length) return `mcp__${server}__${name.slice(prefix.length)}`;
  }
  return name;
}

/** `agy` adds a `toolSummary` argument of its own to every MCP call. */
function withoutAgyArgs(input: Record<string, any>): Record<string, any> {
  const { toolSummary: _summary, ...rest } = input;
  return rest;
}

/** Maps an ACP tool call to the name and input shape the bridge and UI know. Exported for tests. */
export function codibyTool(rec: Pick<ToolRecord, 'name' | 'kind' | 'title' | 'rawInput' | 'content' | 'locations'>, mcpServers: string[] = []): { name: string; input: Record<string, unknown> } {
  const raw = rec.rawInput || {};
  const mcpName = rec.name ? claudeMcpName(rec.name, mcpServers) : '';
  if (mcpName.startsWith('mcp__')) return { name: mcpName, input: withoutAgyArgs(raw) };
  const path = rec.locations?.[0]?.path || pick(raw, 'AbsolutePath', 'Path', 'TargetFile', 'FilePath', 'path', 'file_path');
  switch (rec.kind) {
    case 'execute':
      return { name: 'Bash', input: { command: pick(raw, 'CommandLine', 'Command', 'command') || rec.title, ...(pick(raw, 'Cwd', 'cwd') ? { cwd: pick(raw, 'Cwd', 'cwd') } : {}) } };
    case 'read':
      return path ? { name: 'Read', input: { file_path: path } } : { name: rec.name || 'Read', input: raw };
    case 'search':
      return { name: 'Grep', input: { pattern: pick(raw, 'Query', 'Pattern', 'SearchPattern', 'query', 'pattern') || rec.title, ...(path ? { path } : {}) } };
    case 'fetch':
      return { name: 'WebFetch', input: { url: pick(raw, 'Url', 'URL', 'url') || rec.title } };
    case 'edit':
    case 'delete': {
      const diffs = (rec.content || []).filter(c => c?.type === 'diff');
      const first = diffs[0];
      if (first && (first.oldText == null || first.oldText === '')) {
        return { name: 'Write', input: { file_path: first.path, content: first.newText ?? '' } };
      }
      if (first && diffs.length > 1 && diffs.every(d => d.path === first.path)) {
        return { name: 'MultiEdit', input: { file_path: first.path, edits: diffs.map(d => ({ old_string: d.oldText ?? '', new_string: d.newText ?? '' })) } };
      }
      if (first) return { name: 'Edit', input: { file_path: first.path, old_string: first.oldText ?? '', new_string: first.newText ?? '' } };
      if (path && typeof raw.Content === 'string') return { name: 'Write', input: { file_path: path, content: raw.Content } };
      return { name: 'Edit', input: { ...(path ? { file_path: path } : {}), ...raw } };
    }
    default:
      return { name: rec.name || rec.title || 'Tool', input: raw };
  }
}

/** Text a finished tool call returned. */
function toolOutput(update: any): string {
  const parts: string[] = [];
  for (const item of update.content || []) {
    if (item?.type === 'content' && item.content?.type === 'text') parts.push(item.content.text);
    else if (item?.type === 'diff') parts.push(`${item.oldText ? 'edited' : 'wrote'} ${item.path}`);
  }
  if (parts.length) return parts.join('\n');
  const raw = update.rawOutput;
  if (typeof raw === 'string') return raw;
  if (raw && typeof raw === 'object' && Object.keys(raw).length) return JSON.stringify(raw, null, 2);
  return '';
}

type Turn = {
  cancelled: boolean;
  text: string;
  thought: string;
  tools: Map<string, ToolRecord>;
  done: ReturnType<typeof Promise.withResolvers<void>>;
};

export class AntigravitySession extends ProviderSessionBase {
  private connection!: AcpConnection;
  private ready!: Promise<void>;
  private acpSessionId = '';
  private active: Turn | null = null;
  private running: Turn | null = null;
  private pendingRun: Promise<void> = Promise.resolve();
  private failed = false;
  /** Base model ids the session offers (`configOptions.model`). */
  private models: string[] = [];
  /** Bumped per `agy acp` process; events from an older one are ignored. */
  private connGen = 0;
  /**
   * The last cancel went unanswered: `agy` is wedged (seen when the disk
   * filled up mid-tool). The next turn starts a fresh process that resumes
   * the conversation instead of queueing behind a prompt that never ends.
   */
  private wedged = false;

  constructor(
    private opts: SpawnOptions,
    events: ProviderEvents,
    private connect: AcpConnect,
    private interruptWaitMs = INTERRUPT_WAIT_MS,
  ) {
    super('antigravity', opts.sessionId, events);
    this.opts = { ...opts };
    this.open();
  }

  /** Starts an `agy acp` process and initializes (or resumes) the session on it. */
  private open() {
    const gen = ++this.connGen;
    const live = () => gen === this.connGen;
    let spawnError: unknown = null;
    try {
      this.connection = this.connect({
        notification: (method, params) => { if (live() && method === 'session/update') this.update(params); },
        request: (method, params) => live() ? this.agentRequest(method, params) : Promise.resolve({ outcome: { outcome: 'cancelled' } }),
        exit: error => {
          if (!live() || this.closed || this.failed) return;
          this.failed = true;
          this.running?.done.resolve();
          this.events.onError(error);
          this.events.onExit(1);
        },
      });
    } catch (error) {
      // `agy` not installed: report it through the session instead of throwing out of spawn().
      spawnError = error;
      this.connection = { request: () => Promise.reject(error), notify() {}, close: async () => {} };
    }
    this.ready = spawnError ? Promise.reject(spawnError) : this.initialize();
    void this.ready.catch(error => {
      if (!live() || this.closed || this.failed) return;
      this.failed = true;
      this.events.onError(this.explain(error));
      this.events.onExit(1);
      void this.connection.close();
    });
  }

  /** Replaces a wedged `agy` process with a fresh one on the same conversation. */
  private reopen() {
    this.wedged = false;
    const old = this.connection;
    if (this.acpSessionId) {
      this.opts.resumeSessionId = this.acpSessionId;
      this.opts.forkSession = false;
    }
    this.acpSessionId = '';
    this.open();
    void old.close().catch(() => {});
  }

  private explain(error: unknown): Error {
    if (error instanceof AcpError && error.code === ACP_AUTH_REQUIRED) return new Error(NOT_SIGNED_IN);
    return error instanceof Error ? error : new Error(String(error));
  }

  private async initialize() {
    await this.connection.request('initialize', {
      protocolVersion: 1,
      // Files and shells stay with the agent, which runs on this machine anyway.
      clientCapabilities: { fs: { readTextFile: false, writeTextFile: false }, terminal: false },
      clientInfo: CLIENT_INFO,
    });
    const sessionParams = {
      cwd: this.opts.cwd,
      mcpServers: acpMcpServers(this.opts.mcpServers),
      additionalDirectories: this.opts.additionalDirectories || [],
      // Antigravity extension: appended to its own system prompt, so the
      // agent follows Codiby's UI rules like a Claude or Codex session.
      _meta: { antigravity: { systemPrompt: { append: codibySystemPrompt(this.opts.extraSystemPrompt) } } },
    };
    let result: any = null;
    if (this.opts.resumeSessionId && !this.opts.forkSession) {
      try {
        // `resume` reattaches without replaying history; Codiby keeps its own transcript.
        result = await this.connection.request('session/resume', { sessionId: this.opts.resumeSessionId, ...sessionParams }, { timeoutMs: 60_000 });
        this.acpSessionId = this.opts.resumeSessionId;
      } catch (error) {
        if (error instanceof AcpError && error.code === ACP_AUTH_REQUIRED) throw error;
        // Conversation gone from agy's store: start over rather than fail the tab.
        result = null;
      }
    }
    if (!this.acpSessionId) {
      result = await this.connection.request('session/new', sessionParams, { timeoutMs: 60_000 });
      this.acpSessionId = result.sessionId;
    }
    if (this.closed) return;

    const modelOption = (result?.configOptions || []).find((o: any) => o.id === 'model');
    this.models = (modelOption?.options || []).map((o: any) => o.value);
    if (modelOption) this.events.onModelsAvailable(modelOption.options.map((o: any) => ({ id: o.value, label: o.name, description: o.description })));

    if (this.opts.model) await this.applyModel(this.opts.model).catch(() => {});
    const effort = agyEffort(this.opts.effort);
    if (effort) await this.setConfig('thought_level', effort).catch(() => {});
    await this.connection.request('session/set_mode', { sessionId: this.acpSessionId, modeId: agyMode(this.opts.permissionMode) }).catch(() => {});

    this.events.onInit({
      providerSessionId: this.acpSessionId,
      cwd: this.opts.cwd,
      version: '',
      model: this.opts.model || modelOption?.currentValue || '',
      tools: [],
      slashCommands: [],
      permissionMode: this.opts.permissionMode,
    });
  }

  private setConfig(configId: string, value: string) {
    return this.connection.request('session/set_config_option', { sessionId: this.acpSessionId, configId, value });
  }

  private async applyModel(model: string) {
    // A default saved from `agy models` carries the level in the id.
    const split = this.models.includes(model) ? { model, effort: null } : splitAgyModel(model);
    await this.setConfig('model', split.model);
    if (split.effort && !this.opts.effort) await this.setConfig('thought_level', split.effort).catch(() => {});
  }

  protected async dispatchUserMessage(input: { text: string; images?: ImageInput[] }) {
    if (this.closed) return;
    // ProviderSessionBase handles queueing and only calls dispatchUserMessage
    // when idle (or after interruptTurn() on barge-in). Chaining on
    // `pendingRun` still ensures a slow cancel finishes before `session/prompt`.
    const previous = this.pendingRun;
    const turn: Turn = { cancelled: false, text: '', thought: '', tools: new Map(), done: Promise.withResolvers() };
    this.active = turn;
    this.pendingRun = this.run(input, turn, previous);
  }

  private async run(input: { text: string; images?: ImageInput[] }, turn: Turn, previous: Promise<void>) {
    const current = () => !this.closed && !this.failed && this.active === turn;
    try {
      await previous;
      if (this.wedged && !turn.cancelled) this.reopen();
      try { await this.ready; } catch { return; }
      if (!current()) return;
      if (turn.cancelled) {
        this.active = null;
        this.events.onTurnComplete({ stopReason: 'interrupted' });
        return;
      }
      this.running = turn;
      const result: any = await Promise.race([
        this.connection.request('session/prompt', {
          sessionId: this.acpSessionId,
          prompt: [
            ...(input.text ? [{ type: 'text', text: input.text }] : []),
            ...(input.images || []).map(image => ({ type: 'image', mimeType: image.media_type, data: image.data })),
          ],
        }, { timeoutMs: 0 }),
        turn.done.promise.then(() => ({ stopReason: 'cancelled' })),
      ]);
      if (!current()) return;
      this.flush(turn);
      if (turn.cancelled || result?.stopReason === 'cancelled') {
        this.active = null;
        this.events.onTurnComplete({ stopReason: 'interrupted' });
        return;
      }
      const u = result?.usage;
      const usage: TokenUsage | undefined = u ? { input_tokens: u.inputTokens, output_tokens: u.outputTokens, cache_read_input_tokens: u.cachedReadTokens, cache_creation_input_tokens: u.cachedWriteTokens } : undefined;
      this.active = null;
      this.events.onTurnComplete({ stopReason: result?.stopReason || 'end_turn', usage, model: this.opts.model || undefined });
    } catch (error) {
      if (!current()) return;
      this.flush(turn);
      this.active = null;
      if (turn.cancelled) this.events.onTurnComplete({ stopReason: 'interrupted' });
      else this.events.onError(this.explain(error));
    } finally {
      if (this.running === turn) this.running = null;
      if (this.active === turn) this.active = null;
      turn.done.resolve();
    }
  }

  /** Commits streamed thought and text as permanent messages. */
  private flush(turn: Turn) {
    if (turn.thought.trim()) this.events.onThinking({ type: 'thinking', text: turn.thought });
    turn.thought = '';
    if (turn.text.trim()) this.events.onAssistantText(turn.text, { model: this.opts.model || undefined });
    turn.text = '';
  }

  private update(params: any) {
    const turn = this.running;
    if (this.closed || params.sessionId !== this.acpSessionId) return;
    const u = params.update || {};
    switch (u.sessionUpdate) {
      case 'available_commands_update':
        this.events.onSlashCommands?.((u.availableCommands || []).map((c: any) => c.name));
        return;
      case 'config_option_update': {
        const modelOption = (u.configOptions || []).find((o: any) => o.id === 'model');
        if (modelOption) this.models = modelOption.options.map((o: any) => o.value);
        return;
      }
    }
    if (!turn || turn.cancelled || this.active !== turn) return;
    switch (u.sessionUpdate) {
      case 'agent_thought_chunk':
        if (u.content?.type === 'text') { turn.thought += u.content.text; this.events.onThinkingDelta(turn.thought); }
        return;
      case 'agent_message_chunk':
        if (u.content?.type !== 'text') return;
        if (turn.thought.trim()) { this.events.onThinking({ type: 'thinking', text: turn.thought }); turn.thought = ''; }
        turn.text += u.content.text;
        this.events.onAssistantDelta(turn.text);
        return;
      case 'plan':
        this.events.onTodosUpdate((u.entries || []).map((e: any) => ({ content: e.content, activeForm: e.content, status: e.status })));
        return;
      case 'tool_call':
      case 'tool_call_update':
        this.toolUpdate(turn, u);
        return;
    }
  }

  private record(turn: Turn, u: any): ToolRecord {
    let rec = turn.tools.get(u.toolCallId);
    if (!rec) {
      rec = { id: u.toolCallId, name: '', kind: 'other', title: '', rawInput: {}, content: [], locations: [], emitted: false, finished: false };
      turn.tools.set(u.toolCallId, rec);
    }
    if (u.name) rec.name = u.name;
    if (u.kind) rec.kind = u.kind;
    if (u.title) rec.title = u.title;
    if (u.rawInput && typeof u.rawInput === 'object') rec.rawInput = u.rawInput;
    if (Array.isArray(u.content) && u.content.length) rec.content = u.content;
    if (Array.isArray(u.locations) && u.locations.length) rec.locations = u.locations;
    return rec;
  }

  private emitTool(turn: Turn, rec: ToolRecord) {
    if (rec.emitted) return;
    rec.emitted = true;
    this.flush(turn);
    const tool = codibyTool(rec, Object.keys(this.opts.mcpServers || {}));
    this.events.onToolUse({ type: 'tool_use', id: rec.id, name: tool.name, input: tool.input, parentToolUseId: null });
  }

  private toolUpdate(turn: Turn, u: any) {
    const rec = this.record(turn, u);
    const finished = u.status === 'completed' || u.status === 'failed';
    // An edit's diff arrives after the call starts; wait for it so the card shows the change.
    const hasDiff = rec.content.some(c => c?.type === 'diff');
    if (finished || rec.kind !== 'edit' || hasDiff) this.emitTool(turn, rec);
    if (finished && !rec.finished) {
      rec.finished = true;
      this.events.onToolResult({ toolUseId: rec.id, content: toolOutput(u), isError: u.status === 'failed', parentToolUseId: null });
    }
  }

  private async agentRequest(method: string, params: any): Promise<unknown> {
    if (method !== 'session/request_permission') throw new Error(`Unsupported request: ${method}`);
    const turn = this.running;
    const options: { optionId: string; kind: string }[] = params.options || [];
    const cancelled = { outcome: { outcome: 'cancelled' } };
    if (this.closed || !turn || turn.cancelled || this.active !== turn) return cancelled;
    const rec = this.record(turn, params.toolCall || {});
    this.emitTool(turn, rec);
    const tool = codibyTool(rec, Object.keys(this.opts.mcpServers || {}));
    const decision = await this.events.onPermissionRequest({ requestId: randomUUID(), toolName: tool.name, input: tool.input, title: rec.title || undefined });
    if (this.closed || this.running !== turn || this.active !== turn || turn.cancelled) return cancelled;
    const option = decision.allow
      ? options.find(o => o.kind === 'allow_once') || options.find(o => o.kind?.startsWith('allow'))
      : options.find(o => o.kind === 'reject_once') || options.find(o => o.kind?.startsWith('reject'));
    if (!option) return cancelled;
    if (!decision.allow && decision.interrupt) void this.cancelTurn(turn);
    return { outcome: { outcome: 'selected', optionId: option.optionId } };
  }

  private async cancelTurn(turn: Turn) {
    if (turn.cancelled) return turn.done.promise;
    turn.cancelled = true;
    if (this.running === turn && this.acpSessionId) {
      this.connection.notify('session/cancel', { sessionId: this.acpSessionId });
    }
    return turn.done.promise;
  }

  protected async interruptTurn() {
    const turn = this.active;
    if (!turn) return;
    const settled = await Promise.race([
      Promise.all([this.cancelTurn(turn), this.pendingRun]).then(() => true),
      Bun.sleep(this.interruptWaitMs).then(() => false),
    ]);
    if (settled || this.closed) return;
    // `agy` never answered the cancel. End the turn here (its `run` resolves
    // as interrupted and frees `pendingRun`), and let the next turn start on
    // a new process: chaining behind this one would hang every later message.
    this.wedged = true;
    turn.done.resolve();
    await this.pendingRun;
  }

  async setModel(model: string | null) {
    this.opts.model = model;
    if (!model) return;
    try { await this.ready; } catch { return; }
    await this.applyModel(model).catch(error => this.events.onError(this.explain(error)));
  }

  async setPermissionMode(mode: PermissionMode) {
    this.opts.permissionMode = mode;
    try { await this.ready; } catch { return; }
    await this.connection.request('session/set_mode', { sessionId: this.acpSessionId, modeId: agyMode(mode) }).catch(() => {});
  }

  async setWorkspace(workspace: { cwd: string; additionalDirectories: string[] }) {
    // ACP fixes the cwd at session/new; the next spawn picks the new one up.
    this.opts.cwd = workspace.cwd;
    this.opts.additionalDirectories = workspace.additionalDirectories.filter(d => d !== workspace.cwd);
  }

  async close() {
    if (!this.beginClose()) return;
    if (this.active) { this.active.cancelled = true; this.active.done.resolve(); }
    if (this.running) { this.running.cancelled = true; this.running.done.resolve(); }
    await this.connection.close();
    await this.pendingRun;
    this.events.onExit(0);
  }
}

export class AntigravityAdapter extends Adapter {
  readonly name = 'antigravity';
  constructor(private connect: (opts: SpawnOptions) => AcpConnect = opts => handlers => new AcpProcess(requireAgy(), ['acp'], handlers, { cwd: opts.cwd, label: 'Antigravity (agy acp)' })) { super(); }
  spawn(opts: SpawnOptions, events: ProviderEvents): ProviderSession {
    return new AntigravitySession(opts, events, this.connect(opts));
  }
}
