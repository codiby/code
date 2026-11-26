import { expect, test } from 'bun:test';
import { CodexAdapter, buildCodexConfig, codexPermissions } from './codex';
import { listCodexModels, type CodexHandlers } from '../codex-app-server';
import type { ProviderEvents, SpawnOptions } from '../types';
const opts: SpawnOptions = { sessionId: 'test', cwd: '/tmp', model: null, permissionMode: 'default', effort: 'high' };
const settle = async () => { for (let i = 0; i < 60; i++) await Promise.resolve(); };
function harness(options = opts, startup = Promise.resolve(), hangInterrupt = false, interruptWaitMs?: number) {
  const calls: any[] = [], output: any[] = [];
  let handlers!: CodexHandlers;
  let turn = 0;
  const approval = Promise.withResolvers<any>();
  const connection = {
    ready: startup,
    async request(method: string, params: any): Promise<any> {
      calls.push({ method, params });
      if (method === 'thread/start' || method === 'thread/resume') return { thread: { id: 'thread' }, model: 'model-default' };
      if (method === 'model/list') return { data: [{ id: 'model-default', model: 'model-default', displayName: 'Default model', isDefault: true }], nextCursor: null };
      if (method === 'turn/start') return { turn: { id: String(++turn) } };
      if (method === 'turn/interrupt' && hangInterrupt) return new Promise(() => {});
      return {};
    },
    async close() {},
  };
  const events = new Proxy({}, { get: (_, key) => (...args: any[]) => {
    output.push({ event: key, args });
    if (key === 'onPermissionRequest') return approval.promise;
  } }) as ProviderEvents;
  const session = new CodexAdapter(h => { handlers = h; return connection; }, interruptWaitMs).spawn(options, events);
  const notify = (method: string, params: any) => handlers.notification(method, { threadId: 'thread', turnId: String(turn), ...params });
  const complete = (status = 'completed') => notify('turn/completed', { turn: { id: String(turn), status } });
  return { session, calls, output, notify, complete, approval, get handlers() { return handlers; } };
}
test('carries Codiby UI steering on thread/start, alongside per-session extras', async () => {
  const h = harness({ ...opts, extraSystemPrompt: 'Remote viewer briefing.' });
  await settle();
  const start = h.calls.find(x => x.method === 'thread/start');
  const instructions = start.params.developerInstructions as string;
  // Codex never sees the in-process SDK server, so the shared prompt has to
  // point it at the HTTP rename tool and the PR-link tools it does have.
  expect(instructions).toContain('ui_rename_session');
  expect(instructions).toContain('ui_link_pr');
  expect(instructions).toContain('Remote viewer briefing.');
  await h.session.close();
});

test('normal mode supports interactive approvals and bypass remains explicit', () => {
  expect(codexPermissions('default', '/tmp').approvalPolicy).toBe('on-request');
  expect(codexPermissions('plan', '/tmp').sandboxPolicy.type).toBe('readOnly');
  expect(codexPermissions('bypassPermissions', '/tmp').approvalPolicy).toBe('never');
});
test('streams and finishes once; applies model and permissions on the same thread', async () => {
  const h = harness();
  await h.session.sendUserMessage({ text: 'first' }); await settle();
  h.notify('item/agentMessage/delta', { itemId: 'a', delta: 'Hello' });
  h.notify('item/completed', { item: { id: 'a', type: 'agentMessage', text: 'Hello' } });
  h.complete(); await settle();
  expect(h.output.filter(x => x.event === 'onAssistantText')[0].args[0]).toBe('Hello');
  expect(h.output.filter(x => x.event === 'onTurnComplete')).toHaveLength(1);
  await h.session.setModel('chosen'); await h.session.setPermissionMode('plan');
  await h.session.sendUserMessage({ text: 'second' }); await settle();
  const turns = h.calls.filter(x => x.method === 'turn/start');
  expect(turns[0].params.effort).toBe('high');
  expect(turns[1].params).toMatchObject({ threadId: 'thread', model: 'chosen', approvalPolicy: 'on-request', sandboxPolicy: { type: 'readOnly' } });
  h.complete(); await settle(); await h.session.close();
});
test('MCP approval waits for the user and supports acceptance and denial', async () => {
  for (const allow of [true, false]) {
    const h = harness(); await h.session.sendUserMessage({ text: 'ping' }); await settle();
    let resolved = false;
    const answer = h.handlers.request('mcpServer/elicitation/request', { threadId: 'thread', turnId: '1', mode: 'form', message: 'Allow ping?', requestedSchema: { type: 'object', properties: {} } }).then(value => { resolved = true; return value; });
    await settle(); expect(resolved).toBe(false);
    expect(h.output.find(x => x.event === 'onPermissionRequest').args[0].description).toBe('Allow ping?');
    h.approval.resolve({ allow });
    expect(await answer).toEqual({ action: allow ? 'accept' : 'decline', content: null, _meta: null });
    h.complete(); await settle(); await h.session.close();
  }
});
test('command approvals return a one-time decision; stale approvals are denied', async () => {
  const h = harness(); await h.session.sendUserMessage({ text: 'command' }); await settle();
  const answer = h.handlers.request('item/commandExecution/requestApproval', { threadId: 'thread', turnId: '1', command: 'pwd' });
  await settle(); await h.session.interrupt(); h.approval.resolve({ allow: true });
  expect(await answer).toEqual({ decision: 'decline' });
  h.complete('interrupted'); await settle(); await h.session.close();
});
test('queues mid-turn messages via ProviderSessionBase and drains them together into one turn', async () => {
  const h = harness();
  await h.session.sendUserMessage({ id: 'q1', text: 'first' }); await settle();
  await h.session.sendUserMessage({ id: 'q2', text: 'second' }); await settle();
  await h.session.sendUserMessage({ id: 'q3', text: 'third' }); await settle();
  await h.session.sendUserMessage({ id: 'q4', text: 'fourth' }); await settle();
  expect(h.calls.filter(x => x.method === 'turn/interrupt')).toHaveLength(0);
  expect(h.calls.filter(x => x.method === 'turn/start')).toHaveLength(1);
  expect(h.session.getQueuedMessages?.().map(m => m.id)).toEqual(['q2', 'q3', 'q4']);
  expect(h.session.cancelQueuedMessage?.('q2')).toBe(true);
  h.notify('item/completed', { item: { id: 'a1', type: 'agentMessage', text: 'ans1' } });
  h.complete(); await settle();
  expect(h.calls.filter(x => x.method === 'turn/start')).toHaveLength(2);
  expect(h.calls.filter(x => x.method === 'turn/start')[1].params.input[0].text).toBe('third\n\nfourth');
  h.notify('item/completed', { item: { id: 'a3', type: 'agentMessage', text: 'ans34' } });
  h.complete(); await settle();
  expect(h.output.filter(x => x.event === 'onAssistantText').map(x => x.args[0])).toEqual(['ans1', 'ans34']);
  expect(h.output.filter(x => x.event === 'onTurnComplete')).toHaveLength(2);
  await h.session.close();
});
test('interrupt with queued messages stops the active Codex turn and continues with the queued batch', async () => {
  const h = harness(opts, Promise.resolve(), false, 10);
  await h.session.sendUserMessage({ id: 'q1', text: 'first' }); await settle();
  await h.session.sendUserMessage({ id: 'q2', text: 'steer-1' }); await settle();
  await h.session.sendUserMessage({ id: 'q3', text: 'steer-2' }); await settle();
  await h.session.interrupt();
  expect(h.session.getQueuedMessages?.()).toEqual([]);
  h.complete('interrupted'); await settle();
  const starts = h.calls.filter(x => x.method === 'turn/start');
  expect(starts).toHaveLength(2);
  expect(starts[1].params.input[0].text).toBe('steer-1\n\nsteer-2');
  h.notify('item/completed', { item: { id: 'a2', type: 'agentMessage', text: 'steered' } });
  h.complete(); await settle();
  expect(h.output.filter(x => x.event === 'onAssistantText').map(x => x.args[0])).toEqual(['steered']);
  await h.session.close();
});
test('steers queued messages into the active Codex turn via turn/steer right after a tool finishes', async () => {
  const h = harness();
  await h.session.sendUserMessage({ id: 'q1', text: 'run check' }); await settle();
  h.notify('item/started', { item: { id: 'cmd-1', type: 'commandExecution', command: 'ls', cwd: '/tmp' } });
  await h.session.sendUserMessage({ id: 'q2', text: 'also check tests' });
  await h.session.sendUserMessage({ id: 'q3', text: 'skip lint' });
  expect(h.calls.filter(x => x.method === 'turn/steer')).toHaveLength(0);
  h.notify('item/completed', { item: { id: 'cmd-1', type: 'commandExecution', command: 'ls', cwd: '/tmp', aggregatedOutput: 'ok', exitCode: 0 } });
  await settle();
  const steers = h.calls.filter(x => x.method === 'turn/steer');
  expect(steers).toHaveLength(1);
  expect(steers[0].params).toMatchObject({
    threadId: 'thread',
    expectedTurnId: '1',
    input: [{ type: 'text', text: 'also check tests\n\nskip lint', text_elements: [] }],
  });
  expect(h.calls.filter(x => x.method === 'turn/interrupt')).toHaveLength(0);
  expect(h.session.getQueuedMessages?.()).toEqual([]);
  h.complete(); await settle();
  expect(h.output.filter(x => x.event === 'onTurnComplete')).toHaveLength(1);
  await h.session.close();
});
test('serializes interrupted turns (barge-in) and ignores their late text', async () => {
  const h = harness(opts, Promise.resolve(), false, 10);
  await h.session.sendUserMessage({ text: 'old' }); await settle();
  await h.session.interrupt();
  await h.session.sendUserMessage({ text: 'new' }); await settle();
  expect(h.calls.filter(x => x.method === 'turn/start')).toHaveLength(1);
  h.notify('item/completed', { item: { id: 'old', type: 'agentMessage', text: 'stale' } });
  h.complete('interrupted'); await settle();
  expect(h.calls.filter(x => x.method === 'turn/start')).toHaveLength(2);
  h.notify('item/completed', { item: { id: 'new', type: 'agentMessage', text: 'fresh' } }); h.complete(); await settle();
  expect(h.output.filter(x => x.event === 'onAssistantText').map(x => x.args[0])).toEqual(['fresh']);
  expect(h.output.filter(x => x.event === 'onTurnComplete')).toHaveLength(1);
  await h.session.close();
});
test('startup failure is reported once and does not leave a waiting turn', async () => {
  const startup = Promise.withResolvers<void>(); const h = harness(opts, startup.promise);
  await h.session.sendUserMessage({ text: 'hello' }); startup.reject(new Error('Cannot initialize')); await settle();
  expect(h.output.filter(x => x.event === 'onError')).toHaveLength(1);
  expect(h.output.filter(x => x.event === 'onExit')).toHaveLength(1);
  await h.session.close();
});
test('connection death reports a visible error and releases the turn', async () => {
  const h = harness(); await h.session.sendUserMessage({ text: 'hello' }); await settle();
  h.handlers.exit(new Error('Runtime exited')); await settle();
  expect(h.output.filter(x => x.event === 'onError')).toHaveLength(1);
  expect(h.output.filter(x => x.event === 'onTurnComplete')).toHaveLength(0);
  await h.session.close();
});
test('resume uses saved thread and model/list handles pagination and hidden models', async () => {
  const h = harness({ ...opts, resumeSessionId: 'saved' }); await settle();
  expect(h.calls[0]).toMatchObject({ method: 'thread/resume', params: { threadId: 'saved', excludeTurns: true } });
  await h.session.close();
  const cursors: any[] = [];
  const models = await listCodexModels({ ready: Promise.resolve(), async close() {}, async request(_method: string, params: any): Promise<any> {
    cursors.push(params.cursor);
    return params.cursor ? { data: [{ model: 'second' }], nextCursor: null } : { data: [{ model: 'first' }, { model: 'hidden', hidden: true }], nextCursor: 'page2' };
  } });
  expect(cursors).toEqual([null, 'page2']); expect(models.map(m => m.model)).toEqual(['first', 'second']);
});
test('MCP configuration preserves session headers, timeouts, and stdio servers', () => {
  expect(buildCodexConfig({
    codiby: { type: 'http', url: 'http://localhost/mcp', headers: { 'x-session-id': 'test' }, timeoutMs: 86400000 },
    local: { type: 'stdio', command: 'test-mcp', args: ['--flag'], env: { KEY: 'value' } },
    internal: { type: 'sdk', server: {} },
  })).toEqual({ mcp_servers: {
    codiby: { url: 'http://localhost/mcp', http_headers: { 'x-session-id': 'test' }, tool_timeout_sec: 86400 },
    local: { command: 'test-mcp', args: ['--flag'], env: { KEY: 'value' } },
  } });
});


test('questions return answers keyed by protocol id and MCP forms preserve field types', async () => {
  for (const form of [false, true]) {
    const h = harness(); await h.session.sendUserMessage({ text: 'ask' }); await settle();
    const answer = h.handlers.request(form ? 'mcpServer/elicitation/request' : 'item/tool/requestUserInput', {
      threadId: 'thread', turnId: '1',
      ...(form ? { requestedSchema: { properties: { count: { type: 'integer', description: 'How many?' } } } } : { questions: [{ id: 'count-id', header: 'Count', question: 'How many?', options: [] }] }),
    });
    await settle(); h.approval.resolve({ allow: true, updatedInput: { answers: { 'How many?': '3' } } });
    expect(await answer).toEqual(form ? { action: 'accept', content: { count: 3 }, _meta: null } : { answers: { 'count-id': { answers: ['3'] } } });
    h.complete(); await settle(); await h.session.close();
  }
});
test('stop during initialization completes without starting a turn and permits retry', async () => {
  const ready = Promise.withResolvers<void>(), h = harness(opts, ready.promise);
  await h.session.sendUserMessage({ text: 'cancel' });
  const stopped = h.session.interrupt(); ready.resolve(); await stopped; await settle();
  expect(h.calls.filter(x => x.method === 'turn/start')).toHaveLength(0);
  expect(h.output.find(x => x.event === 'onTurnComplete').args[0].stopReason).toBe('interrupted');
  await h.session.sendUserMessage({ text: 'retry' }); await settle(); h.complete(); await settle();
  expect(h.output.filter(x => x.event === 'onTurnComplete')).toHaveLength(2);
  await h.session.close();
});

test('compaction has explicit start/end events and ignores other or cancelled turns', async () => {
  const h = harness();
  await h.session.sendUserMessage({ text: 'Continue' }); await settle();
  const states = () => h.output.filter(x => x.event === 'onCompaction').map(x => x.args[0]);
  h.notify('item/started', { item: { id: 'compact', type: 'contextCompaction' }, threadId: 'other' });
  expect(states()).toEqual([false]);
  h.notify('item/started', { item: { id: 'compact', type: 'contextCompaction' } });
  expect(states().at(-1)).toBe(true);
  h.notify('item/completed', { item: { id: 'compact', type: 'contextCompaction' } });
  expect(states().at(-1)).toBe(false);
  h.notify('item/started', { item: { id: 'compact-2', type: 'contextCompaction' } });
  await h.session.interrupt();
  expect(states().at(-1)).toBe(false);
  h.notify('item/started', { item: { id: 'late', type: 'contextCompaction' } });
  expect(states().at(-1)).toBe(false);
  h.complete('interrupted'); await settle(); await h.session.close();
});

test('turn completion clears compaction even when its item-completed event is absent', async () => {
  const h = harness(); await h.session.sendUserMessage({ text: 'Continue' }); await settle();
  h.notify('item/started', { item: { id: 'compact', type: 'contextCompaction' } });
  h.complete(); await settle();
  expect(h.output.filter(x => x.event === 'onCompaction').at(-1)?.args[0]).toBe(false);
  await h.session.close();
});

test('a slow turn/interrupt keeps the runtime alive; the next turn waits for turn/completed', async () => {
  const h = harness(opts, Promise.resolve(), true, 10);
  await h.session.sendUserMessage({ text: 'long command' }); await settle();
  await h.session.interrupt();
  await h.session.sendUserMessage({ text: 'barge-in' }); await settle();
  // Codex has not acknowledged the interrupt yet: no second turn, no failure.
  expect(h.calls.filter(x => x.method === 'turn/interrupt')).toHaveLength(1);
  expect(h.calls.filter(x => x.method === 'turn/start')).toHaveLength(1);
  h.complete('interrupted'); await settle();
  expect(h.calls.filter(x => x.method === 'turn/start')).toHaveLength(2);
  h.notify('item/completed', { item: { id: 'b', type: 'agentMessage', text: 'read it' } }); h.complete(); await settle();
  expect(h.output.filter(x => x.event === 'onError')).toHaveLength(0);
  expect(h.output.filter(x => x.event === 'onExit')).toHaveLength(0);
  expect(h.output.filter(x => x.event === 'onAssistantText').map(x => x.args[0])).toEqual(['read it']);
  await h.session.close();
});
