import { describe, expect, test } from 'bun:test';
import { ProviderSessionBase } from './session';
import type { ImageInput, PermissionMode, ProviderEvents, QueuedMessage, TurnCompleteInfo } from './types';

class FakeProviderSession extends ProviderSessionBase {
  readonly dispatched: { text: string; images?: ImageInput[] }[] = [];
  readonly steered: { text: string; images?: ImageInput[] }[] = [];
  interruptCalls = 0;
  interruptGate: ReturnType<typeof Promise.withResolvers<void>> | null = null;
  steerResult: boolean | (() => Promise<boolean>) = true;

  constructor(events: ProviderEvents, enableSteer = false) {
    super('fake', 'session-1', events);
    if (!enableSteer) this.steerTurn = undefined;
  }

  protected async dispatchUserMessage(input: { text: string; images?: ImageInput[] }): Promise<void> {
    this.dispatched.push(input);
  }

  protected steerTurn?: (input: { text: string; images?: ImageInput[] }) => Promise<boolean> = async (input) => {
    this.steered.push(input);
    return typeof this.steerResult === 'function' ? this.steerResult() : this.steerResult;
  };

  protected async interruptTurn(): Promise<void> {
    this.interruptCalls += 1;
    if (this.interruptGate) await this.interruptGate.promise;
    this.events.onTurnComplete({ stopReason: 'interrupted' });
  }

  async setModel(_model: string | null): Promise<void> {}
  async setPermissionMode(_mode: PermissionMode): Promise<void> {}
  async close(): Promise<void> {
    if (!this.beginClose()) return;
    this.events.onExit(0);
  }

  // Helpers for tests to simulate provider output
  startTool(id: string, parentToolUseId: string | null = null) {
    this.events.onToolUse({ type: 'tool_use', id, name: 'Bash', input: {}, parentToolUseId });
  }
  finishTool(toolUseId: string, parentToolUseId: string | null = null) {
    this.events.onToolResult({ toolUseId, content: 'ok', parentToolUseId });
  }
  finishTurn(info: TurnCompleteInfo = { stopReason: 'end_turn' }) {
    this.events.onTurnComplete(info);
  }
  emitError(message: string) {
    this.events.onError(new Error(message));
  }
  emitExit(code: number | null) {
    this.events.onExit(code);
  }
}

function harness(enableSteer = false) {
  const started: QueuedMessage[] = [];
  const queues: QueuedMessage[][] = [];
  const completions: TurnCompleteInfo[] = [];
  const errors: string[] = [];
  const exits: (number | null)[] = [];

  const events: ProviderEvents = {
    onInit() {},
    onAssistantDelta() {},
    onAssistantText() {},
    onThinkingDelta() {},
    onThinking() {},
    onToolUse() {},
    onToolResult() {},
    onTodosUpdate() {},
    onModelsAvailable() {},
    async onPermissionRequest() { return { allow: true }; },
    onMessageStart(msg) { started.push(msg); },
    onQueueChange(queue) { queues.push(queue); },
    onTurnComplete(info) { completions.push(info); },
    onError(err) { errors.push(err.message); },
    onExit(code) { exits.push(code); },
  };

  const session = new FakeProviderSession(events, enableSteer);
  return { session, started, queues, completions, errors, exits };
}

describe('ProviderSessionBase turn & queue handler', () => {
  test('queues messages while a turn is active and drains them all together in the next turn', async () => {
    const h = harness();

    await h.session.sendUserMessage({ id: 'm1', text: 'first', displayText: 'First' });
    await h.session.sendUserMessage({ id: 'm2', text: 'second', displayText: 'Second', images: [{ media_type: 'image/png', data: 'a' }] });
    await h.session.sendUserMessage({ id: 'm3', text: 'third', displayText: 'Third', images: [{ media_type: 'image/jpeg', data: 'b' }] });

    // Only the first message was dispatched; 2 and 3 sit in the queue.
    expect(h.session.dispatched.map(d => d.text)).toEqual(['first']);
    expect(h.started.map(m => m.id)).toEqual(['m1']);
    expect(h.session.getQueuedMessages().map(m => m.id)).toEqual(['m2', 'm3']);
    expect(h.queues.map(q => q.map(m => m.id))).toEqual([['m2'], ['m2', 'm3']]);

    // Turn 1 finishes → m2 and m3 drain TOGETHER as one provider turn,
    // while each user message is individually announced via onMessageStart.
    h.session.finishTurn({ stopReason: 'end_turn', resultText: 'r1' });
    expect(h.completions).toEqual([{ stopReason: 'end_turn', resultText: 'r1', hasQueuedNext: true }]);
    expect(h.session.dispatched).toEqual([
      { text: 'first', images: undefined },
      { text: 'second\n\nthird', images: [{ media_type: 'image/png', data: 'a' }, { media_type: 'image/jpeg', data: 'b' }] },
    ]);
    expect(h.started.map(m => m.id)).toEqual(['m1', 'm2', 'm3']);
    expect(h.session.getQueuedMessages()).toEqual([]);

    // Turn 2 finishes → queue empty, session goes idle (no hasQueuedNext).
    h.session.finishTurn({ stopReason: 'end_turn', resultText: 'r2' });
    expect(h.completions).toHaveLength(2);
    expect(h.completions.at(-1)).toEqual({ stopReason: 'end_turn', resultText: 'r2' });
  });

  test('cancelQueuedMessage removes an item before the batch drains', async () => {
    const h = harness();
    await h.session.sendUserMessage({ id: 'm1', text: 'one' });
    await h.session.sendUserMessage({ id: 'm2', text: 'two' });
    await h.session.sendUserMessage({ id: 'm3', text: 'three' });
    await h.session.sendUserMessage({ id: 'm4', text: 'four' });

    expect(h.session.cancelQueuedMessage('m2')).toBe(true);
    expect(h.session.cancelQueuedMessage('missing')).toBe(false);
    expect(h.session.getQueuedMessages().map(m => m.id)).toEqual(['m3', 'm4']);

    h.session.finishTurn();
    expect(h.session.dispatched.map(d => d.text)).toEqual(['one', 'three\n\nfour']);
    h.session.finishTurn();
    expect(h.completions).toHaveLength(2);
  });

  test('interrupt with queued messages stops the active turn and immediately drains the queued batch', async () => {
    const h = harness();
    const order: string[] = [];
    await h.session.sendUserMessage({ id: 'm1', text: 'one' });
    await h.session.sendUserMessage({ id: 'm2', text: 'two' });
    await h.session.sendUserMessage({ id: 'm3', text: 'three' });

    await h.session.interrupt({ beforeDrain: () => order.push('beforeDrain') });

    expect(h.session.interruptCalls).toBe(1);
    expect(order).toEqual(['beforeDrain']);
    expect(h.session.getQueuedMessages()).toEqual([]);
    // Active turn was interrupted with hasQueuedNext: true, and m2+m3 drained together.
    expect(h.completions).toEqual([{ stopReason: 'interrupted', hasQueuedNext: true }]);
    expect(h.session.dispatched.map(d => d.text)).toEqual(['one', 'two\n\nthree']);
    expect(h.started.map(m => m.id)).toEqual(['m1', 'm2', 'm3']);

    // Finishing the drained turn goes idle.
    h.session.finishTurn({ stopReason: 'end_turn' });
    expect(h.completions).toHaveLength(2);
    expect(h.completions.at(-1)).toEqual({ stopReason: 'end_turn' });
  });

  test('interrupt with clearQueue drops queued messages and stays idle', async () => {
    const h = harness();
    await h.session.sendUserMessage({ id: 'm1', text: 'one' });
    await h.session.sendUserMessage({ id: 'm2', text: 'two' });

    await h.session.interrupt({ clearQueue: true });

    expect(h.session.interruptCalls).toBe(1);
    expect(h.session.getQueuedMessages()).toEqual([]);
    expect(h.session.dispatched.map(d => d.text)).toEqual(['one']);
    expect(h.completions).toEqual([{ stopReason: 'interrupted' }]);

    // After interrupt, a fresh message runs immediately.
    await h.session.sendUserMessage({ id: 'm3', text: 'fresh' });
    expect(h.session.dispatched.map(d => d.text)).toEqual(['one', 'fresh']);
    h.session.finishTurn();
    expect(h.completions).toHaveLength(2);
  });

  test('ignores duplicate or stray onTurnComplete when no turn is active', async () => {
    const h = harness();
    h.session.finishTurn();
    expect(h.completions).toHaveLength(0);

    await h.session.sendUserMessage({ id: 'm1', text: 'one' });
    h.session.finishTurn();
    h.session.finishTurn();
    expect(h.completions).toHaveLength(1);
  });

  test('turn-ending error clears active state and runs the queued messages as the next turn', async () => {
    const h = harness();
    await h.session.sendUserMessage({ id: 'm1', text: 'one' });
    await h.session.sendUserMessage({ id: 'm2', text: 'two' });

    h.session.emitError('Provider crashed');
    await Bun.sleep(5);
    expect(h.errors).toEqual(['Provider crashed']);
    // The user's queued message is not dropped with the failed turn.
    expect(h.session.getQueuedMessages()).toEqual([]);
    expect(h.session.dispatched.map(d => d.text)).toEqual(['one', 'two']);
  });

  test('steers queued batch right after a main-thread tool batch completes (adapters with steerTurn)', async () => {
    const h = harness(true);
    await h.session.sendUserMessage({ id: 'm1', text: 'start' });
    h.session.startTool('t1');
    h.session.startTool('t2');
    // Sub-agent tool must not trigger steering.
    h.session.startTool('sub-1', 't1');
    await h.session.sendUserMessage({ id: 'm2', text: 'steer a' });
    await h.session.sendUserMessage({ id: 'm3', text: 'steer b' });

    h.session.finishTool('sub-1', 't1');
    await Promise.resolve();
    // A sub-agent tool is not a boundary.
    expect(h.session.steered).toEqual([]);

    // t1 finishes while t2 (say, a backgrounded command) keeps running: native
    // steering does not wait for it, and nothing is interrupted.
    h.session.finishTool('t1');
    await Promise.resolve();
    await Promise.resolve();
    expect(h.session.interruptCalls).toBe(0);
    expect(h.session.steered.map(s => s.text)).toEqual(['steer a\n\nsteer b']);
    expect(h.session.getQueuedMessages()).toEqual([]);
    expect(h.started.map(m => m.id)).toEqual(['m1', 'm2', 'm3']);

    // t2 finishing later has nothing left to steer.
    h.session.finishTool('t2');
    await Promise.resolve();
    expect(h.session.steered.length).toBe(1);
  });

  test('falls back to onTurnComplete drain if steerTurn rejects (e.g. turn ended concurrently)', async () => {
    const h = harness(true);
    const steerGate = Promise.withResolvers<boolean>();
    h.session.steerResult = () => steerGate.promise;

    await h.session.sendUserMessage({ id: 'm1', text: 'start' });
    h.session.startTool('t1');
    await h.session.sendUserMessage({ id: 'm2', text: 'follow-up' });

    h.session.finishTool('t1');
    // Turn completes while steerTurn is still in flight.
    h.session.finishTurn({ stopReason: 'end_turn' });
    // Now steerTurn rejects (turn already ended) -> deferred onTurnComplete drains m2 once.
    steerGate.resolve(false);
    await Bun.sleep(10);
    expect(h.session.dispatched.map(d => d.text)).toEqual(['start', 'follow-up']);
    expect(h.session.getQueuedMessages()).toEqual([]);
  });

  test('interrupts cleanly at tool boundary and drains queued batch for adapters without steerTurn', async () => {
    const h = harness(false);
    await h.session.sendUserMessage({ id: 'm1', text: 'start' });
    h.session.startTool('t1');
    await h.session.sendUserMessage({ id: 'm2', text: 'pivot 1' });
    await h.session.sendUserMessage({ id: 'm3', text: 'pivot 2' });

    // Tool finishes -> boundary interrupt fires and drains m2 + m3 together.
    h.session.finishTool('t1');
    await Bun.sleep(10);
    expect(h.session.interruptCalls).toBe(1);
    expect(h.session.getQueuedMessages()).toEqual([]);
    expect(h.session.dispatched.map(d => d.text)).toEqual(['start', 'pivot 1\n\npivot 2']);
    expect(h.completions).toEqual([{ stopReason: 'interrupted', hasQueuedNext: true }]);
  });
});
