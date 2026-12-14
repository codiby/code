import { describe, expect, test } from 'bun:test';
import { AntigravitySession, acpMcpServers, agyEffort, agyMode, claudeMcpName, codibyTool, splitAgyModel, NOT_SIGNED_IN } from './antigravity';
import { parseAgyModels } from '../antigravity-runtime';
import { authorizeUrlOf, normalizeLoginCode } from '../../handlers/antigravity-auth';
import { AcpError, ACP_AUTH_REQUIRED, type AcpConnection, type AcpHandlers } from '../acp';
import type { ProviderEvents, SpawnOptions } from '../types';

describe('parseAgyModels', () => {
  test('folds thinking levels into one model and keeps single-level ids whole', () => {
    const models = parseAgyModels([
      'Fetching available models...',
      'gemini-4-neon-high\tGemini 4 Neon (High)',
      'gemini-4-neon-low\tGemini 4 Neon (Low)',
      'gemini-4-neon-xhigh\tGemini 4 Neon (XHigh)',
      'gemini-pro-orchestrator\tOrchestrator (Carbon)',
      'gpt-oss-120b-medium\tGPT-OSS 120B (Medium)',
    ].join('\n'));
    expect(models).toEqual([
      { id: 'gemini-4-neon', label: 'Gemini 4 Neon', efforts: ['low', 'high', 'xhigh'] },
      { id: 'gemini-pro-orchestrator', label: 'Orchestrator (Carbon)', efforts: [] },
      // Label ends in "(Medium)", so it reads as leveled — the base keeps a sensible name.
      { id: 'gpt-oss-120b', label: 'GPT-OSS 120B', efforts: ['medium'] },
    ]);
  });
});

describe('mappings', () => {
  test('modes, efforts and stored model ids', () => {
    expect(agyMode('acceptEdits')).toBe('accept-edits');
    expect(agyMode('bypassPermissions')).toBe('auto');
    expect(agyMode('default')).toBe('default');
    expect(agyEffort('max')).toBe('xhigh');
    expect(agyEffort(null)).toBeNull();
    expect(splitAgyModel('gemini-4-neon-high')).toEqual({ model: 'gemini-4-neon', effort: 'high' });
    expect(splitAgyModel('gemini-4-neon')).toEqual({ model: 'gemini-4-neon', effort: null });
  });

  test('MCP servers in ACP shape; in-process servers dropped', () => {
    expect(acpMcpServers({
      web: { type: 'http', url: 'http://x/mcp', headers: { 'x-session-id': 's' } },
      local: { type: 'stdio', command: 'node', args: ['a.js'], env: { A: '1' } },
      sdk: { type: 'sdk', server: {} },
    })).toEqual([
      { type: 'http', name: 'web', url: 'http://x/mcp', headers: [{ name: 'x-session-id', value: 's' }] },
      { name: 'local', command: 'node', args: ['a.js'], env: [{ name: 'A', value: '1' }] },
    ]);
  });

  test('tool calls use Claude tool names', () => {
    const base = { name: '', title: '', rawInput: {}, content: [], locations: [] };
    expect(codibyTool({ ...base, kind: 'execute', rawInput: { CommandLine: 'ls -la', Cwd: '/r' } })).toEqual({ name: 'Bash', input: { command: 'ls -la', cwd: '/r' } });
    expect(codibyTool({ ...base, kind: 'read', locations: [{ path: '/r/a.ts' }] })).toEqual({ name: 'Read', input: { file_path: '/r/a.ts' } });
    expect(codibyTool({ ...base, kind: 'edit', content: [{ type: 'diff', path: '/r/n.md', newText: 'hi' }] })).toEqual({ name: 'Write', input: { file_path: '/r/n.md', content: 'hi' } });
    expect(codibyTool({ ...base, kind: 'edit', content: [{ type: 'diff', path: '/r/a.ts', oldText: 'a', newText: 'b' }] })).toEqual({ name: 'Edit', input: { file_path: '/r/a.ts', old_string: 'a', new_string: 'b' } });
    expect(codibyTool({ ...base, kind: 'other', name: 'browser_open', rawInput: { url: 'u' } })).toEqual({ name: 'browser_open', input: { url: 'u' } });
  });

  test('MCP tool names follow Claude so pre-approvals match', () => {
    const servers = ['codiby-code', 'codiby-code-sdk', 'my_server'];
    expect(claudeMcpName('mcp_codiby-code_ui_rename_session', servers)).toBe('mcp__codiby-code__ui_rename_session');
    expect(claudeMcpName('mcp_my_server_do_thing', servers)).toBe('mcp__my_server__do_thing');
    expect(claudeMcpName('write_file', servers)).toBe('write_file');
    expect(codibyTool({ name: 'mcp_codiby-code_ui_list_hosts', kind: 'other', title: '', rawInput: { toolSummary: 'List hosts', limit: 2 }, content: [], locations: [] }, servers))
      .toEqual({ name: 'mcp__codiby-code__ui_list_hosts', input: { limit: 2 } });
  });

  test('login helpers', () => {
    expect(authorizeUrlOf('Open this link:\n\n  https://accounts.google.com/o/oauth2/auth?a=1&b=2\n\nThen paste')).toBe('https://accounts.google.com/o/oauth2/auth?a=1&b=2');
    expect(authorizeUrlOf('nothing here')).toBeNull();
    expect(normalizeLoginCode('  4/0Abc  ')).toBe('4/0Abc');
    expect(normalizeLoginCode('   ')).toBeNull();
  });
});

// ---------------------------------------------------------------------------
// Session over a scripted connection

type Script = (method: string, params: any, h: AcpHandlers) => Promise<any>;

function fakeConnect(script: Script) {
  const sent: { method: string; params: any }[] = [];
  let handlers!: AcpHandlers;
  const connect = (h: AcpHandlers): AcpConnection => {
    handlers = h;
    return {
      request: (method, params) => { sent.push({ method, params }); return script(method, params, h); },
      notify: (method, params) => { sent.push({ method, params }); void script(method, params, h); },
      close: async () => {},
    };
  };
  return { connect, sent, handlers: () => handlers };
}

function recorder() {
  const log: string[] = [];
  const turn = Promise.withResolvers<void>();
  const events: ProviderEvents = {
    onInit: i => log.push(`init ${i.providerSessionId}`),
    onSlashCommands: c => log.push(`slash ${c.join(',')}`),
    onAssistantDelta: () => {},
    onAssistantText: t => log.push(`text ${t}`),
    onThinkingDelta: () => {},
    onThinking: b => log.push(`think ${b.text}`),
    onToolUse: t => log.push(`tool ${t.name} ${JSON.stringify(t.input)}`),
    onToolResult: r => log.push(`result ${r.isError ? 'err' : 'ok'} ${r.content}`),
    onTodosUpdate: t => log.push(`todos ${t.length}`),
    onModelsAvailable: m => log.push(`models ${m.map(x => x.id).join(',')}`),
    onPermissionRequest: async r => { log.push(`perm ${r.toolName}`); return { allow: true }; },
    onTurnComplete: i => { log.push(`turn ${i.stopReason}`); turn.resolve(); },
    onError: e => { log.push(`error ${e.message}`); turn.resolve(); },
    onExit: c => log.push(`exit ${c}`),
  };
  return { log, events, turn };
}

const opts: SpawnOptions = { sessionId: 's', cwd: '/r', model: 'gemini-4-neon', effort: 'max', permissionMode: 'acceptEdits', mcpServers: {} };
const newSession = { sessionId: 'acp-1', configOptions: [{ id: 'model', currentValue: 'gemini-4-neon', options: [{ value: 'gemini-4-neon', name: 'Gemini 4 Neon' }] }] };

describe('AntigravitySession', () => {
  test('streams a turn: text, tool with permission, result, usage', async () => {
    const rec = recorder();
    const fake = fakeConnect(async (method, _params, h) => {
      if (method === 'initialize') return {};
      if (method === 'session/new') return newSession;
      if (method === 'session/prompt') {
        const up = (update: any) => h.notification('session/update', { sessionId: 'acp-1', update });
        up({ sessionUpdate: 'agent_thought_chunk', content: { type: 'text', text: 'thinking' } });
        up({ sessionUpdate: 'agent_message_chunk', content: { type: 'text', text: 'Let me ' } });
        up({ sessionUpdate: 'agent_message_chunk', content: { type: 'text', text: 'write it.' } });
        up({ sessionUpdate: 'tool_call', toolCallId: 't1', kind: 'edit', status: 'in_progress', rawInput: { Path: '/r/a.md' } });
        const answer: any = await h.request('session/request_permission', {
          sessionId: 'acp-1',
          toolCall: { toolCallId: 't1', kind: 'edit', content: [{ type: 'diff', path: '/r/a.md', newText: 'hi' }] },
          options: [{ optionId: 'allow', kind: 'allow_once' }, { optionId: 'deny', kind: 'reject_once' }],
        });
        expect(answer).toEqual({ outcome: { outcome: 'selected', optionId: 'allow' } });
        up({ sessionUpdate: 'tool_call_update', toolCallId: 't1', status: 'completed', content: [{ type: 'diff', path: '/r/a.md', newText: 'hi' }] });
        up({ sessionUpdate: 'agent_message_chunk', content: { type: 'text', text: 'Done.' } });
        return { stopReason: 'end_turn', usage: { inputTokens: 10, outputTokens: 2, cachedReadTokens: 4, cachedWriteTokens: 0 } };
      }
      return {};
    });
    const session = new AntigravitySession(opts, rec.events, fake.connect);
    await session.sendUserMessage({ text: 'go' });
    await rec.turn.promise;
    expect(rec.log).toEqual([
      'models gemini-4-neon',
      'init acp-1',
      'think thinking',
      'text Let me write it.',
      'tool Write {"file_path":"/r/a.md","content":"hi"}',
      'perm Write',
      'result ok wrote /r/a.md',
      'text Done.',
      'turn end_turn',
    ]);
    const calls = fake.sent.map(s => `${s.method}${s.params.configId ? `:${s.params.configId}=${s.params.value}` : ''}${s.params.modeId ? `:${s.params.modeId}` : ''}`);
    expect(calls).toEqual(['initialize', 'session/new', 'session/set_config_option:model=gemini-4-neon', 'session/set_config_option:thought_level=xhigh', 'session/set_mode:accept-edits', 'session/prompt']);
    expect(fake.sent.find(s => s.method === 'session/new')!.params._meta.antigravity.systemPrompt.append).toContain('Codiby');
  });

  test('a signed-out CLI surfaces a sign-in message', async () => {
    const rec = recorder();
    const fake = fakeConnect(async method => {
      if (method === 'session/new') throw new AcpError('Authentication required', ACP_AUTH_REQUIRED);
      return {};
    });
    new AntigravitySession(opts, rec.events, fake.connect);
    await rec.turn.promise;
    expect(rec.log).toEqual([`error ${NOT_SIGNED_IN}`, 'exit 1']);
  });

  test('interrupt cancels the turn and reports it interrupted', async () => {
    const rec = recorder();
    const prompt = Promise.withResolvers<any>();
    const fake = fakeConnect(async method => {
      if (method === 'session/new') return newSession;
      if (method === 'session/prompt') return prompt.promise;
      if (method === 'session/cancel') prompt.resolve({ stopReason: 'cancelled' });
      return {};
    });
    const session = new AntigravitySession({ ...opts, model: null, effort: null }, rec.events, fake.connect);
    await session.sendUserMessage({ text: 'long' });
    await Bun.sleep(10);
    await session.interrupt();
    await rec.turn.promise;
    expect(rec.log.at(-1)).toBe('turn interrupted');
    expect(fake.sent.some(s => s.method === 'session/cancel' && s.params.sessionId === 'acp-1')).toBe(true);
  });

  test('resume reattaches to the stored conversation, and falls back to a new one', async () => {
    const rec = recorder();
    const fake = fakeConnect(async method => {
      if (method === 'session/resume') throw new AcpError('Session not found', -32002);
      if (method === 'session/new') return newSession;
      return {};
    });
    new AntigravitySession({ ...opts, resumeSessionId: 'gone' }, rec.events, fake.connect);
    await Bun.sleep(10);
    expect(fake.sent.map(s => s.method).slice(0, 3)).toEqual(['initialize', 'session/resume', 'session/new']);
    expect(rec.log).toContain('init acp-1');
  });

  test('queues mid-turn messages FIFO without cancelling the running turn', async () => {
    const prompts: ReturnType<typeof Promise.withResolvers<any>>[] = [];
    const promptTexts: string[] = [];
    const completions: any[] = [];
    const rec = recorder();
    rec.events.onTurnComplete = (info) => { completions.push(info); rec.log.push(`turn ${info.stopReason}`); };

    const fake = fakeConnect(async (method, params) => {
      if (method === 'session/new') return newSession;
      if (method === 'session/prompt') {
        promptTexts.push(params.prompt[0].text);
        const p = Promise.withResolvers<any>();
        prompts.push(p);
        return p.promise;
      }
      return {};
    });

    const session = new AntigravitySession({ ...opts, model: null, effort: null }, rec.events, fake.connect);
    await session.sendUserMessage({ id: 'a1', text: 'first' });
    await Bun.sleep(10);
    await session.sendUserMessage({ id: 'a2', text: 'second' });
    await session.sendUserMessage({ id: 'a3', text: 'third' });
    await session.sendUserMessage({ id: 'a4', text: 'fourth' });
    await Bun.sleep(10);

    // Never cancelled turn 1; a2/a3/a4 stay queued.
    expect(fake.sent.some(s => s.method === 'session/cancel')).toBe(false);
    expect(promptTexts).toEqual(['first']);
    expect(session.getQueuedMessages().map(m => m.id)).toEqual(['a2', 'a3', 'a4']);

    // Cancel a2 before turn 1 ends.
    expect(session.cancelQueuedMessage('a2')).toBe(true);

    // Finish turn 1 → a3 + a4 dispatch together in one prompt.
    prompts[0]!.resolve({ stopReason: 'end_turn' });
    await Bun.sleep(10);
    expect(promptTexts).toEqual(['first', 'third\n\nfourth']);
    expect(completions[0]?.hasQueuedNext).toBe(true);

    // Finish turn 2 → idle.
    prompts[1]!.resolve({ stopReason: 'end_turn' });
    await Bun.sleep(10);
    expect(completions).toHaveLength(2);
    expect(completions[1]?.hasQueuedNext).toBeUndefined();
    await session.close();
  });

  test('interrupt with queued messages stops the active turn and continues with the queued batch', async () => {
    const prompts: ReturnType<typeof Promise.withResolvers<any>>[] = [];
    const promptTexts: string[] = [];
    const completions: any[] = [];
    const rec = recorder();
    rec.events.onTurnComplete = (info) => { completions.push(info); };

    const fake = fakeConnect(async (method, params) => {
      if (method === 'session/new') return newSession;
      if (method === 'session/prompt') {
        promptTexts.push(params.prompt[0].text);
        const p = Promise.withResolvers<any>();
        prompts.push(p);
        return p.promise;
      }
      if (method === 'session/cancel') prompts[0]?.resolve({ stopReason: 'cancelled' });
      return {};
    });

    const session = new AntigravitySession({ ...opts, model: null, effort: null }, rec.events, fake.connect, 10);
    await session.sendUserMessage({ id: 'a1', text: 'old' });
    await Bun.sleep(10);
    await session.sendUserMessage({ id: 'a2', text: 'q1' });
    await session.sendUserMessage({ id: 'a3', text: 'q2' });

    await session.interrupt();
    await Bun.sleep(10);
    expect(session.getQueuedMessages()).toEqual([]);
    expect(promptTexts).toEqual(['old', 'q1\n\nq2']);
    expect(completions[0]).toEqual({ stopReason: 'interrupted', hasQueuedNext: true });

    prompts[1]!.resolve({ stopReason: 'end_turn' });
    await Bun.sleep(10);
    expect(completions).toHaveLength(2);
    expect(completions[1]).toEqual({ stopReason: 'end_turn', usage: undefined, model: undefined });
    await session.close();
  });

  test('interrupt({ clearQueue: true }) drops queued messages and barge-in serializes the next prompt cleanly', async () => {
    const prompts: ReturnType<typeof Promise.withResolvers<any>>[] = [];
    const promptTexts: string[] = [];
    const completions: any[] = [];
    const rec = recorder();
    rec.events.onTurnComplete = (info) => { completions.push(info); };

    const fake = fakeConnect(async (method, params) => {
      if (method === 'session/new') return newSession;
      if (method === 'session/prompt') {
        promptTexts.push(params.prompt[0].text);
        const p = Promise.withResolvers<any>();
        prompts.push(p);
        return p.promise;
      }
      return {};
    });

    const session = new AntigravitySession({ ...opts, model: null, effort: null }, rec.events, fake.connect, 10);
    await session.sendUserMessage({ id: 'a1', text: 'old' });
    await Bun.sleep(10);
    await session.sendUserMessage({ id: 'a2', text: 'queued-dropped' });

    // Interrupt with clearQueue while session/prompt is still hanging on old turn.
    await session.interrupt({ clearQueue: true });
    expect(session.getQueuedMessages()).toEqual([]);

    // The agent never answered the cancel: the old turn was given up on, so
    // the barge-in goes out at once on a fresh process resuming the same
    // conversation, instead of waiting behind a prompt that may never end.
    expect(completions).toEqual([{ stopReason: 'interrupted' }]);
    await session.sendUserMessage({ id: 'a3', text: 'barge-in' });
    await Bun.sleep(10);
    expect(promptTexts).toEqual(['old', 'barge-in']);
    expect(fake.sent.filter(m => m.method === 'session/resume').map(m => m.params.sessionId)).toEqual(['acp-1']);

    // A late answer to the abandoned prompt changes nothing.
    prompts[0]!.resolve({ stopReason: 'cancelled' });
    await Bun.sleep(10);
    expect(completions).toHaveLength(1);

    prompts[1]!.resolve({ stopReason: 'end_turn' });
    await Bun.sleep(10);
    expect(completions.at(-1)).toEqual({ stopReason: 'end_turn', usage: undefined, model: undefined });
    await session.close();
  });

  test('a wedged agent that ignores Stop does not swallow the messages sent after it', async () => {
    // Seen live: a tool hung (disk full), Stop got no answer from agy, and
    // "?", "continua", "." sat behind the dead prompt with Working… forever.
    const promptTexts: string[] = [];
    const completions: any[] = [];
    let connections = 0;
    const rec = recorder();
    rec.events.onTurnComplete = (info) => { completions.push(info); };
    const fake = fakeConnect(async (method, params) => {
      if (method === 'initialize') { connections++; return {}; }
      if (method === 'session/new') return newSession;
      if (method === 'session/resume') return {};
      if (method === 'session/prompt') {
        promptTexts.push(params.prompt[0].text);
        // The first process never answers; the fresh one does.
        return connections === 1 ? new Promise(() => {}) : { stopReason: 'end_turn' };
      }
      return {};
    });

    const session = new AntigravitySession({ ...opts, model: null, effort: null }, rec.events, fake.connect, 10);
    await session.sendUserMessage({ id: 'a1', text: 'crear un tripoai' });
    await Bun.sleep(10);
    await session.sendUserMessage({ id: 'a2', text: '?' });
    await session.sendUserMessage({ id: 'a3', text: 'continua' });

    await session.interrupt();
    await Bun.sleep(20);

    expect(connections).toBe(2);
    expect(promptTexts).toEqual(['crear un tripoai', '?\n\ncontinua']);
    expect(completions).toEqual([
      { stopReason: 'interrupted', hasQueuedNext: true },
      { stopReason: 'end_turn', usage: undefined, model: undefined },
    ]);
    expect(session.getQueuedMessages()).toEqual([]);

    // And the session keeps working afterwards.
    await session.sendUserMessage({ id: 'a4', text: '.' });
    await Bun.sleep(10);
    expect(promptTexts.at(-1)).toBe('.');
    expect(completions).toHaveLength(3);
    await session.close();
  });

  test('delivers queued messages at a clean tool-call boundary via ProviderSessionBase', async () => {
    const prompts: ReturnType<typeof Promise.withResolvers<any>>[] = [];
    const promptTexts: string[] = [];
    const rec = recorder();
    rec.events.onTurnComplete = (info) => { rec.log.push(`turn ${info.stopReason}${info.hasQueuedNext ? ':queued' : ''}`); };

    const fake = fakeConnect(async (method, params) => {
      if (method === 'session/new') return newSession;
      if (method === 'session/prompt') {
        promptTexts.push(params.prompt[0].text);
        const p = Promise.withResolvers<any>();
        prompts.push(p);
        return p.promise;
      }
      if (method === 'session/cancel') prompts[0]?.resolve({ stopReason: 'cancelled' });
      return {};
    });

    const session = new AntigravitySession({ ...opts, model: null, effort: null }, rec.events, fake.connect, 10);
    await session.sendUserMessage({ id: 'a1', text: 'run tests' });
    await Bun.sleep(10);

    const up = (update: any) => fake.handlers().notification('session/update', { sessionId: 'acp-1', update });
    up({ sessionUpdate: 'tool_call', toolCallId: 't1', kind: 'execute', status: 'in_progress', rawInput: { CommandLine: 'bun test' } });
    await session.sendUserMessage({ id: 'a2', text: 'focus on auth' });
    await session.sendUserMessage({ id: 'a3', text: 'skip e2e' });
    expect(promptTexts).toEqual(['run tests']);

    // Tool finishes -> ProviderSessionBase interrupts at the clean boundary and dispatches a2 + a3 together.
    up({ sessionUpdate: 'tool_call_update', toolCallId: 't1', status: 'completed', rawOutput: 'done' });
    await Bun.sleep(15);
    expect(session.getQueuedMessages()).toEqual([]);
    expect(promptTexts).toEqual(['run tests', 'focus on auth\n\nskip e2e']);

    prompts[1]!.resolve({ stopReason: 'end_turn' });
    await Bun.sleep(10);
    expect(rec.log.at(-1)).toBe('turn end_turn');
    await session.close();
  });
});
