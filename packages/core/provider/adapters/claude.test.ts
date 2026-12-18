import { describe, expect, test } from 'bun:test';

import { ClaudeSession, turnCompleteFromResult } from './claude';
import { AsyncQueue } from '../async-queue';
import type { ProviderEvents, SpawnOptions } from '../types';
import { providerFailure } from '../../agent/dispatch';

describe('turnCompleteFromResult', () => {
  test('a successful result is not an error', () => {
    const info = turnCompleteFromResult({
      type: 'result',
      subtype: 'success',
      is_error: false,
      result: 'Done.',
      stop_reason: 'end_turn',
      total_cost_usd: 0.01,
      duration_ms: 1200,
      usage: { input_tokens: 10, output_tokens: 5 },
    });
    expect(info.isError).toBe(false);
    expect(info.errors).toBeUndefined();
    expect(info.resultText).toBe('Done.');
    expect(info.stopReason).toBe('end_turn');
    expect(info.costUsd).toBe(0.01);
    expect(info.durationMs).toBe(1200);
    expect(providerFailure(info, [])).toBeNull();
  });

  test('is_error marks the turn failed and the dispatch relays the result text', () => {
    const info = turnCompleteFromResult({
      type: 'result',
      subtype: 'success',
      is_error: true,
      result: 'Not logged in · Please run /login',
    });
    expect(info.isError).toBe(true);
    expect(providerFailure(info, [])).toBe('Not logged in · Please run /login');
  });

  test('an error_* subtype marks the turn failed and carries its errors', () => {
    const info = turnCompleteFromResult({
      type: 'result',
      subtype: 'error_during_execution',
      is_error: false,
      errors: ['Upstream overloaded', 42, null],
      stop_reason: null,
    });
    expect(info.isError).toBe(true);
    // Non-string entries are dropped so the dispatch can trim each one.
    expect(info.errors).toEqual(['Upstream overloaded']);
    expect(info.resultText).toBeUndefined();
    expect(providerFailure(info, [])).toBe('Upstream overloaded');
  });

  test('error_max_turns without details still reads as a failure', () => {
    const info = turnCompleteFromResult({ type: 'result', subtype: 'error_max_turns' });
    expect(info.isError).toBe(true);
    expect(info.errors).toBeUndefined();
    expect(providerFailure(info, [])).toBe('The agent\'s turn failed with a provider error.');
  });

  test('a result with no subtype and no flag is not an error', () => {
    const info = turnCompleteFromResult({ type: 'result', result: 'ok' });
    expect(info.isError).toBe(false);
    expect(info.stopReason).toBeNull();
  });

  test('non-array errors are ignored', () => {
    const info = turnCompleteFromResult({ type: 'result', subtype: 'error_during_execution', errors: 'boom' });
    expect(info.errors).toBeUndefined();
  });
});

function claudeHarness(interruptDrainMs = 20) {
  const sdkOut = new AsyncQueue<any>();
  const promptsReceived: { text: string; priority?: string }[] = [];
  let interruptCalls = 0;
  let onInterrupt: (() => void) | null = null;
  const texts: string[] = [];
  const completions: any[] = [];
  const started: string[] = [];

  const fakeQuery = (({ prompt }: { prompt: AsyncIterable<any> }) => {
    // Consume the prompt AsyncQueue just like the Claude Agent SDK does.
    void (async () => {
      for await (const msg of prompt) {
        promptsReceived.push({
          text: typeof msg.message.content === 'string' ? msg.message.content : '[blocks]',
          priority: msg.priority,
        });
      }
    })();
    return {
      [Symbol.asyncIterator]: () => sdkOut[Symbol.asyncIterator](),
      supportedModels: async () => [],
      supportedCommands: async () => [],
      interrupt: async () => { interruptCalls += 1; onInterrupt?.(); },
      setModel: async () => {},
      setPermissionMode: async () => {},
      applyFlagSettings: async () => {},
      stopTask: async () => {},
      backgroundTasks: async () => false,
      close: () => { sdkOut.close(); },
    };
  }) as any;

  const events: ProviderEvents = {
    onInit() {},
    onAssistantDelta() {},
    onAssistantText(t) { texts.push(t); },
    onThinkingDelta() {},
    onThinking() {},
    onToolUse() {},
    onToolResult() {},
    onTodosUpdate() {},
    onModelsAvailable() {},
    async onPermissionRequest() { return { allow: true }; },
    onMessageStart(m) { started.push(m.id); },
    onTurnComplete(info) { completions.push(info); },
    onError() {},
    onExit() {},
  };

  const session = new ClaudeSession('s1', events, fakeQuery, interruptDrainMs);
  const opts: SpawnOptions = { sessionId: 's1', cwd: '/tmp', model: null, permissionMode: 'default' };
  session.start(opts);
  return {
    session,
    sdkOut,
    promptsReceived,
    texts,
    completions,
    started,
    get interruptCalls() { return interruptCalls; },
    setOnInterrupt(fn: () => void) { onInterrupt = fn; },
  };
}

describe('ClaudeSession turn & queue integration', () => {
  test('emits onTurnComplete once per turn (on result, not assistant end_turn) and drains queued messages FIFO', async () => {
    const h = claudeHarness();

    await h.session.sendUserMessage({ id: 'c1', text: 'first' });
    await h.session.sendUserMessage({ id: 'c2', text: 'second' });
    await h.session.sendUserMessage({ id: 'c3', text: 'third' });
    await h.session.sendUserMessage({ id: 'c4', text: 'fourth' });
    await Bun.sleep(10);

    // Only the first prompt has been pushed to Claude's AsyncQueue!
    expect(h.promptsReceived.map(p => p.text)).toEqual(['first']);
    expect(h.session.getQueuedMessages().map(m => m.id)).toEqual(['c2', 'c3', 'c4']);
    expect(h.session.cancelQueuedMessage('c2')).toBe(true);

    // Assistant message with end_turn commits text, does NOT complete the turn yet.
    h.sdkOut.push({
      type: 'assistant',
      message: { stop_reason: 'end_turn', content: [{ type: 'text', text: 'Reply 1' }] },
    });
    await Bun.sleep(10);
    expect(h.texts).toEqual(['Reply 1']);
    expect(h.completions).toHaveLength(0);
    expect(h.promptsReceived.map(p => p.text)).toEqual(['first']);

    // SDK result completes turn 1 once and drains c3 + c4 together in one prompt.
    h.sdkOut.push({ type: 'result', subtype: 'success', is_error: false, result: 'Reply 1', stop_reason: 'end_turn' });
    await Bun.sleep(10);
    expect(h.completions).toHaveLength(1);
    expect(h.completions[0]?.hasQueuedNext).toBe(true);
    expect(h.promptsReceived.map(p => p.text)).toEqual(['first', 'third\n\nfourth']);
    expect(h.started).toEqual(['c1', 'c3', 'c4']);

    // Turn 2 finishes.
    h.sdkOut.push({ type: 'result', subtype: 'success', is_error: false, result: 'Reply 3', stop_reason: 'end_turn' });
    await Bun.sleep(10);
    expect(h.completions).toHaveLength(2);
    expect(h.completions[1]?.hasQueuedNext).toBeUndefined();
    await h.session.close();
  });

  test('steers queued messages into Claude with priority "next" right after a tool batch finishes', async () => {
    const h = claudeHarness();
    await h.session.sendUserMessage({ id: 'c1', text: 'inspect repo' });
    await Bun.sleep(10);

    // Claude starts a Bash tool call; user queues two follow-ups while it runs.
    h.sdkOut.push({
      type: 'assistant',
      message: { stop_reason: 'tool_use', content: [{ type: 'tool_use', id: 'tu-1', name: 'Bash', input: { command: 'ls' } }] },
    });
    await Bun.sleep(10);
    await h.session.sendUserMessage({ id: 'c2', text: 'check mobile too' });
    await h.session.sendUserMessage({ id: 'c3', text: 'skip css' });
    expect(h.promptsReceived).toEqual([{ text: 'inspect repo', priority: undefined }]);

    // Tool completes -> ProviderSessionBase injects both queued messages with priority: 'next'.
    h.sdkOut.push({
      type: 'user',
      message: { role: 'user', content: [{ type: 'tool_result', tool_use_id: 'tu-1', content: 'files' }] },
    });
    await Bun.sleep(10);
    expect(h.interruptCalls).toBe(0);
    expect(h.session.getQueuedMessages()).toEqual([]);
    expect(h.promptsReceived).toEqual([
      { text: 'inspect repo', priority: undefined },
      { text: 'check mobile too\n\nskip css', priority: 'next' },
    ]);
    expect(h.started).toEqual(['c1', 'c2', 'c3']);
    await h.session.close();
  });

  test('interrupt with queued messages stops the active turn and continues with the queued batch', async () => {
    const h = claudeHarness();
    h.setOnInterrupt(() => {
      queueMicrotask(() => {
        h.sdkOut.push({ type: 'result', subtype: 'error_during_execution', is_error: true, errors: ['aborted'] });
      });
    });

    await h.session.sendUserMessage({ id: 'c1', text: 'first' });
    await h.session.sendUserMessage({ id: 'c2', text: 'queued-1' });
    await h.session.sendUserMessage({ id: 'c3', text: 'queued-2' });
    await Bun.sleep(10);

    await h.session.interrupt();
    await Bun.sleep(10);
    expect(h.interruptCalls).toBe(1);
    expect(h.session.getQueuedMessages()).toEqual([]);
    expect(h.promptsReceived.map(p => p.text)).toEqual(['first', 'queued-1\n\nqueued-2']);
    expect(h.completions[0]).toMatchObject({ stopReason: 'interrupted', hasQueuedNext: true });

    h.sdkOut.push({ type: 'result', subtype: 'success', is_error: false, result: 'Done', stop_reason: 'end_turn' });
    await Bun.sleep(10);
    expect(h.completions).toHaveLength(2);
    expect(h.completions[1]?.resultText).toBe('Done');
    await h.session.close();
  });

  test('interrupt({ clearQueue: true }) drops queued messages and absorbs the aborted result before barge-in', async () => {
    const h = claudeHarness();
    h.setOnInterrupt(() => {
      // Simulate Claude SDK emitting the aborted result right after interrupt().
      queueMicrotask(() => {
        h.sdkOut.push({ type: 'result', subtype: 'error_during_execution', is_error: true, errors: ['aborted'] });
      });
    });

    await h.session.sendUserMessage({ id: 'c1', text: 'first' });
    await h.session.sendUserMessage({ id: 'c2', text: 'queued-should-drop' });
    await Bun.sleep(10);

    await h.session.interrupt({ clearQueue: true });
    expect(h.interruptCalls).toBe(1);
    expect(h.session.getQueuedMessages()).toEqual([]);
    expect(h.promptsReceived.map(p => p.text)).toEqual(['first']);
    expect(h.completions.map(c => c.stopReason)).toEqual(['interrupted']);

    // Barge-in starts cleanly as turn 2.
    await h.session.sendUserMessage({ id: 'c3', text: 'barge-in' });
    await Bun.sleep(10);
    expect(h.promptsReceived.map(p => p.text)).toEqual(['first', 'barge-in']);

    h.sdkOut.push({ type: 'result', subtype: 'success', is_error: false, result: 'Done', stop_reason: 'end_turn' });
    await Bun.sleep(10);
    expect(h.completions).toHaveLength(2);
    expect(h.completions[1]?.resultText).toBe('Done');
    await h.session.close();
  });
});

describe('ClaudeSession on the hub agent', () => {
  test('replaces the preset with its own prompt and loads nothing from disk', () => {
    const previous = process.env.CODIBY_HUB_AGENT;
    process.env.CODIBY_HUB_AGENT = '1';
    let options: any = null;
    const capture = (({ options: o }: { options: any }) => {
      options = o;
      return {
        [Symbol.asyncIterator]: () => ({ next: () => new Promise(() => {}) }),
        supportedModels: async () => [],
        supportedCommands: async () => [],
        close() {},
      };
    }) as any;
    const noop = () => {};
    const events = new Proxy({}, { get: (_, key) => (key === 'onPermissionRequest' ? async () => ({ allow: true }) : noop) }) as ProviderEvents;
    try {
      new ClaudeSession('hub-1', events, capture).start({ sessionId: 'hub-1', cwd: '/tmp', model: null, permissionMode: 'default' });
      expect(typeof options.systemPrompt).toBe('string');
      expect(options.systemPrompt).toContain('Codiby hub agent');
      expect(options.settingSources).toEqual([]);
      expect(options.skills).toEqual([]);
      expect(options.strictMcpConfig).toBe(true);
      expect(options.tools).toEqual(['WebSearch', 'WebFetch', 'TodoWrite']);
      expect(options.effort).toBe('low');
    } finally {
      if (previous === undefined) delete process.env.CODIBY_HUB_AGENT;
      else process.env.CODIBY_HUB_AGENT = previous;
    }
  });
});
