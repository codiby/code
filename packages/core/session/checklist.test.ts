import { describe, expect, test } from 'bun:test';
import {
  applySignals, applyUpdates, applyUserOp, checklistToJSON, describeChecklist, fallbackHandoff,
  planChecklist, restoreChecklist, setHandoff, turnTracker, type Checklist,
} from './checklist';

const TEMPLATE = [
  { title: 'Implement the change' },
  { title: 'Tests pass' },
  { title: 'PR opened', signal: { kind: 'pr_opened' as const } },
  { title: 'Code review approved', owner: 'user' as const, signal: { kind: 'pr_approved' as const } },
  { title: 'QA', owner: 'user' as const },
];

function plan(): Checklist {
  const res = planChecklist(null, { goal: 'Add currency to the export', ticket: 'FEAT-F90', steps: TEMPLATE }, 1);
  if ('error' in res) throw new Error(res.error);
  return res.checklist;
}

describe('planChecklist', () => {
  test('creates ids, template origin and todo status', () => {
    const c = plan();
    expect(c.steps.map(s => s.id)).toEqual(['s1', 's2', 's3', 's4', 's5']);
    expect(c.steps.every(s => s.status === 'todo' && s.addedBy === 'template')).toBe(true);
    expect(c.steps[3].owner).toBe('user');
    expect(c.ticket).toBe('FEAT-F90');
  });

  test('replacing needs a reason and keeps the status of matching titles', () => {
    let c = plan();
    const done = applyUpdates(c, [{ op: 'done', step: 's1', evidence: '3 files' }]);
    if ('error' in done) throw new Error(done.error);
    c = done.checklist;
    expect('error' in planChecklist(c, { goal: 'x', steps: TEMPLATE })).toBe(true);
    const res = planChecklist(c, { goal: 'x', steps: [{ title: 'Implement the change' }, { title: 'Backfill' }], reason: 'scope changed' });
    if ('error' in res) throw new Error(res.error);
    expect(res.checklist.steps[0].status).toBe('done');
    expect(res.checklist.steps[1].addedBy).toBe('agent');
    expect(res.checklist.changes.at(-1)?.before?.length).toBe(5);
  });

  test('a note-only checklist is not a plan to replace', () => {
    const note = setHandoff({ goal: '', ticket: null, steps: [], handoff: null, changes: [], unseenUserChanges: [], updatedAt: 0 }, 'Said hi.', null, 'agent');
    const res = planChecklist(note, { goal: 'Real work', steps: TEMPLATE });
    expect('error' in res).toBe(false);
    if (!('error' in res)) expect(res.checklist.handoff?.did).toBe('Said hi.');
  });

  test('rejects too few steps', () => {
    expect('error' in planChecklist(null, { goal: 'g', steps: [{ title: 'one' }] })).toBe(true);
  });
});

describe('applyUpdates', () => {
  test('start keeps a single active step', () => {
    const a = applyUpdates(plan(), [{ op: 'start', step: 's1' }, { op: 'start', step: 'Tests pass' }]);
    if ('error' in a) throw new Error(a.error);
    expect(a.checklist.steps.filter(s => s.status === 'active').map(s => s.id)).toEqual(['s2']);
  });

  test('add / skip record a plan change with undo snapshot; done does not', () => {
    const c = plan();
    const a = applyUpdates(c, [
      { op: 'add', title: 'Backfill old rows', after: 's2', reason: 'Old rows have no tax rate' },
      { op: 'skip', step: 'QA', reason: 'No UI change' },
      { op: 'done', step: 's1' },
    ]);
    if ('error' in a) throw new Error(a.error);
    const titles = a.checklist.steps.map(s => s.title);
    expect(titles.indexOf('Backfill old rows')).toBe(2);
    expect(a.checklist.steps.find(s => s.title === 'QA')?.status).toBe('skipped');
    expect(a.checklist.changes).toHaveLength(1);
    expect(a.checklist.changes[0].summary).toContain('Backfill old rows');
    expect(a.checklist.changes[0].before).toEqual(c.steps);

    const b = applyUpdates(c, [{ op: 'done', step: 's1' }]);
    if ('error' in b) throw new Error(b.error);
    expect(b.checklist.changes).toHaveLength(0);
  });

  test('unknown step is an error that lists the steps', () => {
    const a = applyUpdates(plan(), [{ op: 'done', step: 'nope' }]);
    expect('error' in a && a.error).toContain('s1 "Implement the change"');
  });

  test('wait stores the ask', () => {
    const a = applyUpdates(plan(), [{ op: 'wait', step: 's4', ask: 'Review PR #412' }]);
    if ('error' in a) throw new Error(a.error);
    expect(a.checklist.steps[3]).toMatchObject({ status: 'waiting', ask: 'Review PR #412' });
  });
});

describe('applyUserOp', () => {
  test('toggle ticks and unticks, and is queued for the agent', () => {
    const a = applyUserOp(plan(), { op: 'toggle', step: 's5' });
    if ('error' in a) throw new Error(a.error);
    expect(a.checklist.steps[4]).toMatchObject({ status: 'done', evidence: 'checked by you' });
    expect(a.checklist.unseenUserChanges).toEqual(['ticked "QA"']);
    const b = applyUserOp(a.checklist, { op: 'toggle', step: 's5' });
    if ('error' in b) throw new Error(b.error);
    expect(b.checklist.steps[4].status).toBe('todo');
  });

  test('undo restores the steps before the last agent change', () => {
    const c = plan();
    const a = applyUpdates(c, [{ op: 'skip', step: 'QA', reason: 'no UI' }]);
    if ('error' in a) throw new Error(a.error);
    const u = applyUserOp(a.checklist, { op: 'undo' });
    if ('error' in u) throw new Error(u.error);
    expect(u.checklist.steps).toEqual(c.steps);
    expect('error' in applyUserOp(u.checklist, { op: 'undo' })).toBe(true);
  });
});

describe('applySignals', () => {
  test('ticks PR steps from the facts and leaves the rest', () => {
    const next = applySignals(plan(), { opened: true, number: 412, merged: false, ciPassed: null, approved: true });
    expect(next?.steps[2]).toMatchObject({ status: 'done', evidence: 'PR #412' });
    expect(next?.steps[3]).toMatchObject({ status: 'done', evidence: 'PR #412 approved' });
    expect(next?.steps[1].status).toBe('todo');
  });

  test('returns null when nothing changes', () => {
    expect(applySignals(plan(), { opened: false, number: null, merged: false, ciPassed: null, approved: null })).toBeNull();
  });
});

describe('persistence and wire', () => {
  test('restore round-trips and drops junk', () => {
    const c = plan();
    expect(restoreChecklist(JSON.parse(JSON.stringify(c)))).toEqual(c);
    expect(restoreChecklist({ goal: '', steps: [] })).toBeNull();
    expect(restoreChecklist({ goal: 'g', steps: [{ id: 's1', title: 't', status: 'weird', signal: { kind: 'nope' } }] })?.steps[0])
      .toMatchObject({ status: 'todo', signal: null });
  });

  test('wire shape is snake_case with can_undo', () => {
    const a = applyUpdates(plan(), [{ op: 'skip', step: 'QA', reason: 'no UI' }]);
    if ('error' in a) throw new Error(a.error);
    const j = checklistToJSON(setHandoff(a.checklist, 'Did it.', 'Review', 'agent', 5))!;
    expect(j.steps[0].added_by).toBe('template');
    expect(j.handoff).toEqual({ did: 'Did it.', next_for_user: 'Review', at: 5, source: 'agent' });
    expect(j.last_change?.can_undo).toBe(true);
    expect(checklistToJSON(null)).toBeNull();
  });

  test('describe lists ids and marks', () => {
    expect(describeChecklist(plan())).toContain('[ ] s1 Implement the change');
    expect(describeChecklist(null)).toContain('checklist_plan');
  });
});

describe('fallbackHandoff', () => {
  test('takes the first sentence without markdown', () => {
    expect(fallbackHandoff('## Done\n\nI added **both** columns. Then more.')).toBe('Done I added both columns.');
    expect(fallbackHandoff('```ts\ncode\n```\nShort reply')).toBe('Short reply');
    expect(fallbackHandoff('')).toBeNull();
  });
});

describe('turnTracker', () => {
  test('bookkeeping tools do not count as work', () => {
    turnTracker.noteToolUse('t1', 'mcp__codiby-code__handoff_note');
    turnTracker.noteToolUse('t1', 'TodoWrite');
    expect(turnTracker.endTurn('t1')).toEqual({ handoff: false, worked: false });
    turnTracker.noteToolUse('t1', 'Bash');
    turnTracker.noteHandoff('t1');
    expect(turnTracker.endTurn('t1')).toEqual({ handoff: true, worked: true });
  });

  test('reminders are deduped and consumed once', () => {
    turnTracker.remind('t2', 'a');
    turnTracker.remind('t2', 'a');
    expect(turnTracker.takeReminders('t2')).toEqual(['a']);
    expect(turnTracker.takeReminders('t2')).toEqual([]);
  });
});
