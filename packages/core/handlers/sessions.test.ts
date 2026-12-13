import { expect, test } from 'bun:test';
import { handleCreateSession, handleRestartSession, handleSwitchProvider } from './sessions';
import { setBridgeDeps, startProviderSession } from '../provider/lifecycle';
import { sessions } from '../session/sessions';
import { registerProvider } from '../provider/registry';
import { appendMessages } from '../session/storage';

test('failed provider creation returns its cause and leaves no ghost session', async () => {
  setBridgeDeps({ broadcastToSession() {}, broadcastSessionList() {}, sendBrowserRequest() {} });
  registerProvider({ name: 'broken-test', spawn() { throw new Error('CLI missing'); } });
  const before = [...sessions.keys()];
  for (let i = 0; i < 2; i++) {
    const response = await handleCreateSession(new Request('http://localhost/sessions', { method: 'POST', body: JSON.stringify({ provider: 'broken-test', cwd: '/tmp' }) }), 3111);
    expect(response.status).toBe(503);
    expect((await response.json() as any).error).toContain('CLI missing');
    expect([...sessions.keys()]).toEqual(before);
  }
});

const prompts: (string | null)[] = [];

function fakeProvider(name: string, spawned: string[], closed: string[]) {
  return {
    name,
    spawn(opts: any) {
      spawned.push(`${name}:${opts.resumeSessionId ?? 'fresh'}`);
      prompts.push(opts.extraSystemPrompt ?? null);
      return {
        sessionId: 'x', provider: name,
        async sendUserMessage() {}, async interrupt() {}, async setModel() {}, async setPermissionMode() {},
        async close() { closed.push(name); },
      };
    },
  } as any;
}

test('switching provider moves the session in place and starts the new runtime fresh', async () => {
  setBridgeDeps({ broadcastToSession() {}, broadcastSessionList() {}, sendBrowserRequest() {} });
  const spawned: string[] = [];
  const closed: string[] = [];
  registerProvider(fakeProvider('fake-a', spawned, closed));
  registerProvider(fakeProvider('fake-b', spawned, closed));
  const created = await handleCreateSession(new Request('http://localhost/sessions', { method: 'POST', body: JSON.stringify({ provider: 'fake-a', cwd: '/tmp' }) }), 3111);
  expect(created.status).toBe(200);
  const id = (await created.json() as any).id as string;
  const s = sessions.get(id)!;
  s.claudeSessionId = 'resume-token-of-a';
  s.model = 'a-model';
  s.effort = 'high';
  appendMessages(id, [{ role: 'user', content: 'revisa el handle 0x70000' }, { role: 'assistant', content: 'Es la etiqueta del pool.' }]);

  const res = await handleSwitchProvider(id, 'fake-b', 3111);
  expect(res.status).toBe(200);
  expect((await res.json() as any).provider).toBe('fake-b');
  expect(closed).toEqual(['fake-a']);
  expect(spawned.at(-1)).toBe('fake-b:fresh');
  expect(s.provider).toBe('fake-b');
  expect(s.claudeSessionId).toBeNull();
  expect(s.model).toBeNull();
  expect(s.effort).toBeNull();
  expect(s.handoffFrom).toBe('fake-a');
  expect(prompts.at(-1)).toContain('revisa el handle 0x70000');
  expect(prompts.at(-1)).toContain('Es la etiqueta del pool.');

  // Same provider again: nothing restarts.
  const again = await handleSwitchProvider(id, 'fake-b', 3111);
  expect(again.status).toBe(200);
  expect(closed).toEqual(['fake-a']);

  expect((await handleSwitchProvider(id, 'nope', 3111)).status).toBe(400);
  expect((await handleSwitchProvider('missing', 'fake-a', 3111)).status).toBe(404);
  sessions.delete(id);
});

test('a restart hands the messages queued on the old runtime to the new one', async () => {
  setBridgeDeps({ broadcastToSession() {}, broadcastSessionList() {}, sendBrowserRequest() {} });
  const sent: string[] = [];
  let spawns = 0;
  registerProvider({
    name: 'fake-queue',
    spawn() {
      spawns += 1;
      const first = spawns === 1;
      return {
        sessionId: 'x', provider: 'fake-queue',
        async sendUserMessage(input: any) { sent.push(`${first ? 'old' : 'new'}:${input.id}:${input.text}`); },
        getQueuedMessages: () => (first ? [{ id: 'q1', content: 'en que quedo?', timestamp: 1 }] : []),
        async interrupt() {}, async setModel() {}, async setPermissionMode() {}, async close() {},
      };
    },
  } as any);
  const created = await handleCreateSession(new Request('http://localhost/sessions', { method: 'POST', body: JSON.stringify({ provider: 'fake-queue', cwd: '/tmp' }) }), 3111);
  const id = (await created.json() as any).id as string;
  if (!sessions.get(id)!.providerSession) startProviderSession(sessions.get(id)!, 3111);

  const res = await handleRestartSession(id, 3111);
  expect(res.status).toBe(200);
  expect(sent).toEqual(['new:q1:en que quedo?']);
  sessions.delete(id);
});
