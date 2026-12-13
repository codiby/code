/**
 * Base class every concrete provider session extends.
 *
 * A `ProviderSession` is the per-session runtime an adapter's `spawn()`
 * returns. Across providers the transport differs wildly (Claude's continuous
 * `query()`, Codex's app-server turns, Antigravity's ACP `session/prompt`,
 * OpenCode's SSE loop), so this base class acts as the single turn & queue
 * administrator between the provider adapter and the bridge/UI:
 *
 *   Provider Adapter <-> ProviderSessionBase (turn/queue handler) <-> Bridge/UI
 *
 * Concrete subclasses only execute ONE turn at a time via
 * `dispatchUserMessage()` and cancel it via `interruptTurn()`, emitting their
 * normal events to `this.events`. `ProviderSessionBase` intercepts
 * `onTurnComplete`, `onError`, and `onExit` to:
 *  - Queue any `sendUserMessage()` calls that arrive while a turn is active,
 *    never cancelling or overlapping the running turn.
 *  - Coalesce all queued messages into a single next turn when the active turn
 *    completes (persisting each user message individually via `onMessageStart`,
 *    then delivering their combined text/images in one `dispatchUserMessage`
 *    call so the model reads every follow-up together and replies once).
 *  - Suppress stray/duplicate `onTurnComplete` events when no turn is active.
 *  - Support cancelling individual queued messages (`cancelQueuedMessage`) and
 *    clearing the queue on `interrupt()`, turn-ending errors, or `close()`.
 */
import { randomUUID } from 'node:crypto';
import type {
  ImageInput,
  PermissionMode,
  ProviderEvents,
  ProviderSession,
  QueuedMessage,
  TurnCompleteInfo,
  UserMessageInput,
} from './types';

type QueuedEntry = {
  id: string;
  text: string;
  displayText: string;
  images?: ImageInput[];
  meta?: UserMessageInput['meta'];
  timestamp: number;
};

export abstract class ProviderSessionBase implements ProviderSession {
  readonly sessionId: string;
  readonly provider: string;
  /** Downstream sink owned by the bridge (or test harness). */
  private readonly downstream: ProviderEvents;
  /** Intercepted event sink used by concrete provider subclasses. */
  protected readonly events: ProviderEvents;
  protected closed = false;

  private turnActive = false;
  private interrupting = false;
  private interruptInFlight: Promise<void> | null = null;
  private steerInFlight: Promise<void> | null = null;
  /** Main-thread tool calls currently executing; steering triggers when a batch completes. */
  private readonly inFlightTools = new Set<string>();
  private readonly messageQueue: QueuedEntry[] = [];

  constructor(provider: string, sessionId: string, events: ProviderEvents) {
    this.provider = provider;
    this.sessionId = sessionId;
    this.downstream = events;
    this.events = this.wrapEvents(events);
  }

  private wrapEvents(downstream: ProviderEvents): ProviderEvents {
    return {
      onCompaction: downstream.onCompaction
        ? (active) => { if (!this.closed) downstream.onCompaction?.(active); }
        : undefined,
      onInit: (info) => { if (!this.closed) downstream.onInit(info); },
      onSlashCommands: downstream.onSlashCommands
        ? (commands) => { if (!this.closed) downstream.onSlashCommands?.(commands); }
        : undefined,
      onAssistantDelta: (text) => {
        if (this.closed) return;
        if (!this.turnActive && !this.interrupting) this.turnActive = true;
        downstream.onAssistantDelta(text);
      },
      onAssistantText: (text, meta) => { if (!this.closed) downstream.onAssistantText(text, meta); },
      onThinkingDelta: (text) => {
        if (this.closed) return;
        if (!this.turnActive && !this.interrupting) this.turnActive = true;
        downstream.onThinkingDelta(text);
      },
      onThinking: (block) => { if (!this.closed) downstream.onThinking(block); },
      onToolUse: (tool) => {
        if (this.closed) return;
        if (!tool.parentToolUseId && !tool.agentId) {
          if (!this.turnActive && !this.interrupting) this.turnActive = true;
          if (tool.id) this.inFlightTools.add(tool.id);
        }
        downstream.onToolUse(tool);
      },
      onToolResult: (result) => {
        if (this.closed) return;
        downstream.onToolResult(result);
        if (!result.parentToolUseId && !result.agentId && result.toolUseId) {
          const removed = this.inFlightTools.delete(result.toolUseId);
          // Native steering injects into the running turn without stopping
          // anything, so any finished tool is a boundary. Waiting for the
          // whole batch let one backgrounded command (Codex keeps long ones
          // running) hold the user's message until the turn ended.
          if (removed && (this.steerTurn || this.inFlightTools.size === 0)) {
            this.maybeSteerAfterTool();
          }
        }
      },
      onTodosUpdate: (todos) => { if (!this.closed) downstream.onTodosUpdate(todos); },
      onTaskEvent: downstream.onTaskEvent
        ? (event) => { if (!this.closed) downstream.onTaskEvent?.(event); }
        : undefined,
      onModelsAvailable: (models) => { if (!this.closed) downstream.onModelsAvailable(models); },
      onPermissionRequest: (req) => downstream.onPermissionRequest(req),
      onTurnComplete: (info) => this.handleAdapterTurnComplete(info),
      onError: (err) => this.handleAdapterError(err),
      onExit: (code) => this.handleAdapterExit(code),
    };
  }

  private toView(entry: QueuedEntry): QueuedMessage {
    return {
      id: entry.id,
      content: entry.displayText,
      images: entry.images,
      timestamp: entry.timestamp,
      ...(entry.meta?.source ? { source: entry.meta.source } : {}),
      ...(entry.meta?.origin !== undefined ? { origin: entry.meta.origin } : {}),
    };
  }

  private emitQueue(): void {
    this.downstream.onQueueChange?.(this.getQueuedMessages());
  }

  private clearQueueInternal(): void {
    if (this.messageQueue.length === 0) return;
    this.messageQueue.length = 0;
    this.emitQueue();
  }

  private drainQueue(): QueuedEntry[] {
    if (this.messageQueue.length === 0) return [];
    return this.messageQueue.splice(0, this.messageQueue.length);
  }

  /**
   * When a main-thread tool batch finishes and messages are waiting in the
   * queue, deliver them at this clean tool boundary:
   *  - Adapters with native mid-turn steering (`steerTurn`: Claude
   *    `priority: 'next'`, Codex `turn/steer`) inject the queued batch straight
   *    into the running turn without cancelling it.
   *  - Adapters without native steering (Antigravity, OpenCode) perform a clean
   *    boundary interrupt via `this.interrupt()` (after `tool_result` has
   *    already committed) and immediately continue with the queued batch as the
   *    next turn.
   *
   * `ProviderSessionBase` remains the sole owner of the queue in every case.
   */
  private maybeSteerAfterTool(): void {
    if (
      this.closed ||
      !this.turnActive ||
      this.interrupting ||
      this.steerInFlight ||
      this.messageQueue.length === 0
    ) {
      return;
    }
    if (!this.steerTurn) {
      void this.interrupt();
      return;
    }
    const snapshot = [...this.messageQueue];
    const snapshotIds = new Set(snapshot.map((e) => e.id));
    const text = snapshot.map((e) => e.text).filter(Boolean).join('\n\n');
    const images = snapshot.flatMap((e) => e.images ?? []);
    let run!: Promise<void>;
    run = (async () => {
      let accepted = false;
      try {
        accepted = await this.steerTurn!({
          text,
          images: images.length > 0 ? images : undefined,
        });
      } catch {
        accepted = false;
      } finally {
        if (this.steerInFlight === run) this.steerInFlight = null;
      }
      if (!accepted || this.closed) return;
      // Remove only the steered entries still present in the queue (preserving
      // any newer messages enqueued while `steerTurn` was awaiting).
      const consumed: QueuedEntry[] = [];
      for (let i = 0; i < this.messageQueue.length; ) {
        const entry = this.messageQueue[i]!;
        if (snapshotIds.has(entry.id)) {
          consumed.push(entry);
          this.messageQueue.splice(i, 1);
        } else {
          i += 1;
        }
      }
      if (consumed.length === 0) return;
      this.emitQueue();
      for (const entry of consumed) {
        this.downstream.onMessageStart?.(this.toView(entry));
      }
    })();
    this.steerInFlight = run;
  }

  private handleAdapterTurnComplete(info: TurnCompleteInfo): void {
    if (this.closed) return;
    // If a mid-turn `steerTurn` RPC is still settling, wait for its accept/
    // reject outcome before deciding whether `messageQueue` needs draining.
    if (this.steerInFlight) {
      const pending = this.steerInFlight;
      void pending.finally(() => this.handleAdapterTurnComplete(info));
      return;
    }
    if (!this.turnActive) return;
    this.inFlightTools.clear();

    // While `interrupt()` is tearing down the active turn, forward the
    // completion without draining here (`interrupt()` itself drains right
    // after `interruptTurn()` settles). Flag `hasQueuedNext` when queued
    // messages are about to run so the bridge doesn't flash idle.
    if (this.interrupting) {
      this.turnActive = false;
      const hasQueuedNext = this.messageQueue.length > 0;
      this.downstream.onTurnComplete(hasQueuedNext ? { ...info, hasQueuedNext: true } : info);
      return;
    }

    // Drain every queued message together into one next turn so the provider
    // reads all accumulated follow-ups at once instead of replying one by one.
    const batch = this.drainQueue();
    if (batch.length > 0) {
      this.downstream.onTurnComplete({ ...info, hasQueuedNext: true });
      if (this.closed) return;
      this.emitQueue();
      void this.startEntries(batch);
      return;
    }

    this.turnActive = false;
    this.downstream.onTurnComplete(info);
  }

  private handleAdapterError(err: Error): void {
    if (this.closed) return;
    // A provider error during an active turn ends that turn without
    // onTurnComplete in several adapters (Codex, Antigravity, process exit).
    // Clear turnActive so future messages never wedge. Messages the user
    // queued are theirs, not the failed turn's: they start the next turn
    // instead of vanishing (startEntries reports and clears them if the
    // provider can't take them either).
    let batch: QueuedEntry[] = [];
    if (this.turnActive) {
      this.turnActive = false;
      this.inFlightTools.clear();
      batch = this.drainQueue();
      if (batch.length > 0) this.emitQueue();
    }
    this.downstream.onError(err);
    if (batch.length > 0 && !this.closed) void this.startEntries(batch);
  }

  private handleAdapterExit(code: number | null): void {
    this.turnActive = false;
    this.interrupting = false;
    this.inFlightTools.clear();
    this.clearQueueInternal();
    this.downstream.onExit(code);
  }

  private async startEntries(entries: QueuedEntry[]): Promise<void> {
    if (this.closed || entries.length === 0) return;
    this.turnActive = true;
    this.inFlightTools.clear();
    for (const entry of entries) {
      this.downstream.onMessageStart?.(this.toView(entry));
    }
    const text = entries.map((e) => e.text).filter(Boolean).join('\n\n');
    const images = entries.flatMap((e) => e.images ?? []);
    try {
      await this.dispatchUserMessage({
        text,
        images: images.length > 0 ? images : undefined,
      });
    } catch (err) {
      if (!this.closed) {
        this.turnActive = false;
        this.clearQueueInternal();
        this.downstream.onError(err instanceof Error ? err : new Error(String(err)));
      }
    }
  }

  /**
   * Flip the `closed` guard exactly once. Returns `true` the first time (the
   * caller should run its teardown) and `false` on every later call (already
   * closed — the caller should early-return).
   */
  protected beginClose(): boolean {
    if (this.closed) return false;
    this.clearQueueInternal();
    this.inFlightTools.clear();
    this.turnActive = false;
    this.interrupting = false;
    this.closed = true;
    return true;
  }

  /** Send a user message: runs immediately when idle, or queues FIFO while a turn is active. */
  async sendUserMessage(input: UserMessageInput): Promise<void> {
    if (this.closed) return;
    const entry: QueuedEntry = {
      id: input.id || randomUUID(),
      text: input.text,
      displayText: input.displayText ?? input.text,
      images: input.images,
      meta: input.meta,
      timestamp: Date.now(),
    };
    if (this.turnActive || this.interrupting) {
      this.messageQueue.push(entry);
      this.emitQueue();
      return;
    }
    await this.startEntries([entry]);
  }

  /**
   * Cancel the active turn (if any).
   * - Default (`clearQueue: false`): if queued messages are waiting, stop the
   *   active turn and immediately drain the whole queued batch as the next
   *   turn so the agent reads them right away and continues. If the queue is
   *   empty, stop and stay idle.
   * - `clearQueue: true` (e.g. barge-in with a new message): drop all queued
   *   messages before cancelling the active turn.
   */
  async interrupt(opts?: { clearQueue?: boolean; beforeDrain?: () => void }): Promise<void> {
    if (this.closed) return;
    if (opts?.clearQueue) this.clearQueueInternal();
    if (this.interruptInFlight) return this.interruptInFlight;
    if (!this.turnActive) {
      const batch = this.drainQueue();
      if (batch.length > 0) {
        opts?.beforeDrain?.();
        this.emitQueue();
        await this.startEntries(batch);
      }
      return;
    }
    this.interrupting = true;
    let run!: Promise<void>;
    run = (async () => {
      try {
        await this.interruptTurn();
      } finally {
        this.interrupting = false;
        this.turnActive = false;
        this.inFlightTools.clear();
        if (this.interruptInFlight === run) this.interruptInFlight = null;
      }
      // If queued messages are waiting (queued before Stop or arrived during
      // interruptTurn), drain them together now so the agent reads them and
      // continues without waiting for another user action.
      const batch = this.drainQueue();
      if (!this.closed && batch.length > 0) {
        opts?.beforeDrain?.();
        this.emitQueue();
        await this.startEntries(batch);
      }
    })();
    this.interruptInFlight = run;
    return run;
  }

  getQueuedMessages(): QueuedMessage[] {
    return this.messageQueue.map((entry) => this.toView(entry));
  }

  cancelQueuedMessage(id: string): boolean {
    const idx = this.messageQueue.findIndex((entry) => entry.id === id);
    if (idx === -1) return false;
    this.messageQueue.splice(idx, 1);
    this.emitQueue();
    return true;
  }

  clearQueue(): void {
    this.clearQueueInternal();
  }

  /** Dispatch a single user turn to the concrete provider (guaranteed non-overlapping). */
  protected abstract dispatchUserMessage(input: { text: string; images?: ImageInput[] }): Promise<void>;
  /**
   * Optional mid-turn steering hook called by `ProviderSessionBase` right after
   * a main-thread tool batch finishes when queued messages are waiting. Return
   * `true` if the provider accepted the input into the running turn, or `false`
   * to leave the messages queued until `onTurnComplete`.
   */
  protected steerTurn?(input: { text: string; images?: ImageInput[] }): Promise<boolean>;
  /** Interrupt the currently active turn on the concrete provider. */
  protected abstract interruptTurn(): Promise<void>;
  abstract setModel(model: string | null): Promise<void>;
  abstract setPermissionMode(mode: PermissionMode): Promise<void>;
  abstract close(): Promise<void>;
}
