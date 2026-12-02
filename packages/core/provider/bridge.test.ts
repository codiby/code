import { describe, expect, test } from 'bun:test';
import { findPendingDecision, requestPermissionDecision, resolvePermissionDecision } from './bridge';
import type { BridgeDeps } from './bridge';
import type { Session } from '../types';

const deps: BridgeDeps = {
  broadcastToSession: () => {},
  sendBrowserRequest: () => {},
  broadcastSessionList: () => {},
};

function session(id: string): Session {
  return { id, name: id, cwd: '/tmp', provider: 'claude' } as Session;
}

describe('findPendingDecision', () => {
  test('hands a retry the decision the user is already looking at', async () => {
    const s = session('plan-retry');
    const first = requestPermissionDecision(s, deps, {
      requestId: 'req-1',
      toolName: 'ExitPlanMode',
      input: { plan: '# Plan' },
    });

    // The provider's MCP call timed out and the agent called ExitPlanMode
    // again — it must attach to `req-1`, not raise a second prompt.
    const retry = findPendingDecision(s.id, 'ExitPlanMode');
    expect(retry).not.toBeNull();

    resolvePermissionDecision('req-1', { allow: true });
    expect((await first).allow).toBe(true);
    expect((await retry!).allow).toBe(true);
  });

  test('is scoped to one session and one tool', () => {
    const s = session('scoping');
    requestPermissionDecision(s, deps, {
      requestId: 'req-2',
      toolName: 'ExitPlanMode',
      input: { plan: '# Plan' },
    });

    expect(findPendingDecision('other-session', 'ExitPlanMode')).toBeNull();
    expect(findPendingDecision(s.id, 'AskUserQuestion')).toBeNull();

    resolvePermissionDecision('req-2', { allow: false });
  });

  test('goes quiet once the pending decision is resolved', async () => {
    const s = session('resolved');
    const pending = requestPermissionDecision(s, deps, {
      requestId: 'req-3',
      toolName: 'ExitPlanMode',
      input: { plan: '# Plan' },
    });

    resolvePermissionDecision('req-3', { allow: false, message: 'nope' });
    await pending;

    expect(findPendingDecision(s.id, 'ExitPlanMode')).toBeNull();
  });
});

import { createBridgeEvents } from './bridge';
import { getSessionState, getStateForClient, updateSessionState } from '../session/state';

test('provider failures reach the transcript and clear the busy indicator', () => {
  const s = { ...session('codex-error'), provider: 'codex', providerSessionGen: 1 };
  const broadcasts: any[] = [];
  updateSessionState(s.id, state => ({ ...state, isStreaming: true }));
  createBridgeEvents(s, { ...deps, broadcastToSession: (_, msg) => broadcasts.push(msg) }).onError(new Error('Login required'));
  expect(getSessionState(s.id).isStreaming).toBe(false);
  expect(broadcasts.some(msg => msg.type === 'message' && msg.message.content.includes('Login required'))).toBe(true);
});

test('compaction is included in reconnect snapshots and cleared after failure', () => {
  const s = { ...session('compaction-state'), provider: 'codex', providerSessionGen: 1 };
  const broadcasts: any[] = [];
  const events = createBridgeEvents(s, { ...deps, broadcastToSession: (_id, msg) => broadcasts.push(msg) });
  events.onCompaction!(true);
  expect(getSessionState(s.id).isCompacting).toBe(true);
  expect(getSessionState(s.id).isStreaming).toBe(true);
  expect(getStateForClient(s.id).isCompacting).toBe(true);
  expect(broadcasts.at(-1)).toMatchObject({ type: 'compaction', active: true });
  events.onCompaction!(false);
  expect(getSessionState(s.id).isStreaming).toBe(true);
  events.onCompaction!(true);
  events.onError(new Error('Runtime failed'));
  expect(getSessionState(s.id).isCompacting).toBe(false);
  expect(getSessionState(s.id).isStreaming).toBe(false);
  expect(getStateForClient(s.id).isCompacting).toBe(false);
  events.onCompaction!(true);
  expect(getSessionState(s.id).isCompacting).toBe(false);
  updateSessionState(s.id, state => ({ ...state, wasInterrupted: false }));
  s.providerSessionGen++;
  events.onCompaction!(true);
  expect(getSessionState(s.id).isCompacting).toBe(false);
});

import { ProviderSessionBase } from './session';
import type { ImageInput, PermissionMode, ProviderEvents } from './types';

class BridgeQueueSession extends ProviderSessionBase {
  dispatched: string[] = [];
  constructor(sessionId: string, events: ProviderEvents) { super('test', sessionId, events); }
  protected async dispatchUserMessage(input: { text: string; images?: ImageInput[] }) { this.dispatched.push(input.text); }
  protected async interruptTurn() { this.events.onTurnComplete({ stopReason: 'interrupted' }); }
  async setModel() {}
  async setPermissionMode(_mode: PermissionMode) {}
  async close() { if (!this.beginClose()) return; this.events.onExit(0); }
  finish(text?: string) {
    if (text) this.events.onAssistantText(text);
    this.events.onTurnComplete({ stopReason: 'end_turn' });
  }
}

test('ProviderSessionBase + bridge broadcasts queue_updated, keeps streaming between queued turns, and persists each message on start', async () => {
  const s = { ...session('bridge-queue-test'), provider: 'codex', providerSessionGen: 1, replayDone: true };
  const broadcasts: any[] = [];
  const events = createBridgeEvents(s, { ...deps, broadcastToSession: (_id, msg) => broadcasts.push(msg) });
  const ps = new BridgeQueueSession(s.id, events);

  await ps.sendUserMessage({ id: 'u1', text: 'first' });
  await ps.sendUserMessage({ id: 'u2', text: 'second' });
  await ps.sendUserMessage({ id: 'u3', text: 'third' });
  await ps.sendUserMessage({ id: 'u4', text: 'fourth' });

  // Only u1 is persisted to transcript; u2/u3/u4 sit in queuedMessages.
  expect(getSessionState(s.id).messages.map(m => m.id)).toEqual(['u1']);
  expect(getStateForClient(s.id).queuedMessages.map(q => q.id)).toEqual(['u2', 'u3', 'u4']);
  expect(broadcasts.filter(b => b.type === 'queue_updated').at(-1)?.queue.map((q: any) => q.id)).toEqual(['u2', 'u3', 'u4']);

  // Cancel u2 before turn 1 completes.
  expect(ps.cancelQueuedMessage('u2')).toBe(true);
  expect(getStateForClient(s.id).queuedMessages.map(q => q.id)).toEqual(['u3', 'u4']);

  // Turn 1 finishes → turn_complete carries hasQueued: true, u3 + u4 start together in one turn.
  ps.finish('reply-1');
  expect(broadcasts).toContainEqual({ type: 'status', sessionId: s.id, status: 'turn_complete', hasQueued: true });
  expect(getSessionState(s.id).isStreaming).toBe(true);
  expect(getStateForClient(s.id).queuedMessages).toEqual([]);
  expect(getSessionState(s.id).messages.filter(m => m.role === 'user').map(m => m.id)).toEqual(['u1', 'u3', 'u4']);
  expect(ps.dispatched).toEqual(['first', 'third\n\nfourth']);

  // Turn 2 finishes → session finally goes idle without hasQueued.
  ps.finish('reply-3');
  expect(broadcasts.at(-1)).toEqual({ type: 'status', sessionId: s.id, status: 'turn_complete' });
  expect(getSessionState(s.id).isStreaming).toBe(false);
  await ps.close();
});

test('a turn result repeating the reply a background agent flushed is not stored twice', () => {
  const s = { ...session('dup-turn-result'), providerSessionGen: 1, replayDone: true };
  const broadcasts: any[] = [];
  const events = createBridgeEvents(s, { ...deps, broadcastToSession: (_id, msg) => broadcasts.push(msg) });
  const reply = 'Fixed: the palette is now only as tall as its contents.';
  events.onMessageStart({ id: 'u-dup', content: 'fix it', timestamp: Date.now() } as any);
  events.onAssistantDelta(reply);
  // A background agent's tool call commits the main preview early…
  events.onToolUse({ type: 'tool_use', id: 'bg-tool', name: 'Bash', input: {}, agentId: 'agent-1' } as any);
  events.onToolResult({ toolUseId: 'bg-tool', content: 'ok', agentId: 'agent-1' });
  // …and the turn's result carries the same text.
  events.onTurnComplete({ stopReason: 'end_turn', resultText: reply, costUsd: 0.01, durationMs: 900 });
  const texts = getSessionState(s.id).messages.filter(m => m.role === 'assistant' && !m.toolName && !m.isToolResult && m.content === reply);
  expect(texts.length).toBe(1);
});

test('a turn result is still stored when the main thread moved on after the committed text', () => {
  const s = { ...session('dup-turn-result-2'), providerSessionGen: 1, replayDone: true };
  const events = createBridgeEvents(s, deps);
  events.onMessageStart({ id: 'u-dup-2', content: 'go', timestamp: Date.now() } as any);
  events.onAssistantText('Checking.');
  events.onToolUse({ type: 'tool_use', id: 'main-tool', name: 'Read', input: {} } as any);
  events.onToolResult({ toolUseId: 'main-tool', content: 'file' });
  events.onTurnComplete({ stopReason: 'end_turn', resultText: 'Checking.' });
  const texts = getSessionState(s.id).messages.filter(m => m.role === 'assistant' && m.content === 'Checking.');
  expect(texts.length).toBe(2);
});

test('a turn result with new text is stored as before', () => {
  const s = { ...session('dup-turn-result-3'), providerSessionGen: 1, replayDone: true };
  const events = createBridgeEvents(s, deps);
  events.onMessageStart({ id: 'u-dup-3', content: 'go', timestamp: Date.now() } as any);
  events.onAssistantDelta('Final answer');
  events.onTurnComplete({ stopReason: 'end_turn', resultText: 'Final answer', costUsd: 0.02 });
  const last = getSessionState(s.id).messages.at(-1)!;
  expect(last.content).toBe('Final answer');
  expect(last.costUsd).toBe(0.02);
});
