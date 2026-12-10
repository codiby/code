import { afterEach, describe, expect, test } from 'bun:test';
import { sessions } from './sessions';
import { addMessage } from './state';
import { getChecklist, onChecklistTurnEnd, takeChecklistNotices, ciFromRollup } from './checklist-store';
import { turnTracker } from './checklist';
import { executeSessionMcpTool } from '../provider/sdk-tools';
import type { Session } from '../types';

const DEPS = {
  broadcastToSession: () => {},
  sendBrowserRequest: () => {},
  broadcastSessionList: () => {},
  loadPreferences: () => ({}),
};

function fakeSession(id: string): Session {
  const s = { id, name: 'x', cwd: '/tmp', createdAt: 1, updatedAt: 1, lastUserMessageAt: 0, status: 'open', checklist: null } as unknown as Session;
  sessions.set(id, s);
  return s;
}

const call = (name: string, args: Record<string, unknown>, sid: string) =>
  executeSessionMcpTool(name, args, sid, DEPS as never);
const text = (r: Awaited<ReturnType<typeof call>>) => (r?.content[0] as { text: string }).text;

afterEach(() => {
  for (const id of ['ck-a', 'ck-b', 'ck-c']) {
    sessions.delete(id);
    turnTracker.forget(id);
  }
});

describe('checklist tools', () => {
  test('plan → update → get round trip through the MCP tool path', async () => {
    fakeSession('ck-a');
    const planned = await call('checklist_plan', {
      goal: 'Add currency to the export', ticket: 'FEAT-F90',
      steps: [{ title: 'Implement the change' }, { title: 'Tests pass' }, { title: 'PR opened', signal: 'pr_opened' }],
    }, 'ck-a');
    expect(planned?.isError).toBeFalsy();
    expect(getChecklist('ck-a')?.steps[2].signal).toEqual({ kind: 'pr_opened' });

    const missing = await call('checklist_update', { ops: [{ op: 'skip', step: 's2' }] }, 'ck-a');
    expect(missing?.isError).toBe(true);
    expect(text(missing)).toContain('needs `reason`');

    const upd = await call('checklist_update', { ops: [{ op: 'done', step: 's1', evidence: '3 files' }, { op: 'start', step: 'Tests pass' }] }, 'ck-a');
    expect(upd?.isError).toBeFalsy();
    expect(getChecklist('ck-a')?.steps.map(s => s.status)).toEqual(['done', 'active', 'todo']);

    expect(text(await call('checklist_get', {}, 'ck-a'))).toContain('[x] s1 Implement the change');
  });

  test('update without a plan points at checklist_plan', async () => {
    fakeSession('ck-b');
    const r = await call('checklist_update', { ops: [{ op: 'done', step: 's1' }] }, 'ck-b');
    expect(r?.isError).toBe(true);
    expect(text(r)).toContain('checklist_plan');
  });
});

describe('turn guard', () => {
  test('a turn with handoff_note leaves no reminder', async () => {
    fakeSession('ck-a');
    await call('handoff_note', { did: 'Said hello.' }, 'ck-a');
    onChecklistTurnEnd('ck-a', { resultText: 'Hello!' });
    expect(getChecklist('ck-a')?.handoff).toMatchObject({ did: 'Said hello.', source: 'agent' });
    expect(takeChecklistNotices('ck-a')).toBeNull();
  });

  test('a working turn without handoff or plan gets a stand-in note and both reminders', () => {
    fakeSession('ck-c');
    turnTracker.noteToolUse('ck-c', 'Edit');
    onChecklistTurnEnd('ck-c', { resultText: 'I renamed the column. Tests are next.' });
    expect(getChecklist('ck-c')?.handoff).toMatchObject({ did: 'I renamed the column.', source: 'auto' });
    const notice = takeChecklistNotices('ck-c')!;
    expect(notice).toContain('without `handoff_note`');
    expect(notice).toContain('checklist_plan');
    expect(takeChecklistNotices('ck-c')).toBeNull();
  });

  test('falls back to the last assistant message when the result has no text', () => {
    fakeSession('ck-b');
    addMessage('ck-b', { id: 'm1', role: 'assistant', content: 'Found the bug in the parser.', timestamp: 1 });
    onChecklistTurnEnd('ck-b', {});
    expect(getChecklist('ck-b')?.handoff?.did).toBe('Found the bug in the parser.');
  });

  test('user edits reach the agent once', async () => {
    fakeSession('ck-a');
    await call('checklist_plan', { goal: 'g', steps: [{ title: 'A' }, { title: 'QA', owner: 'user' }] }, 'ck-a');
    const c = getChecklist('ck-a')!;
    sessions.get('ck-a')!.checklist = { ...c, unseenUserChanges: ['ticked "QA"'] };
    expect(takeChecklistNotices('ck-a')).toContain('ticked "QA"');
    expect(takeChecklistNotices('ck-a')).toBeNull();
  });
});

describe('ciFromRollup', () => {
  test('reads check runs and status contexts', () => {
    expect(ciFromRollup([{ conclusion: 'SUCCESS' }, { state: 'SUCCESS' }, { conclusion: 'SKIPPED' }])).toBe(true);
    expect(ciFromRollup([{ conclusion: 'SUCCESS' }, { conclusion: 'FAILURE' }])).toBe(false);
    expect(ciFromRollup([{ conclusion: '', status: 'IN_PROGRESS' }])).toBeNull();
    expect(ciFromRollup([])).toBeNull();
  });
});
