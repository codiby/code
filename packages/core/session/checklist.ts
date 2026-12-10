/**
 * Session checklist — what is left to finish the work a session was opened
 * for, kept by the agent (checklist_plan / checklist_update / handoff_note) and
 * pinned above the chat, with its progress in the sidebar. The point is that the
 * user can switch between sessions and see where each one stands without
 * asking the agent.
 *
 * Two levels, on purpose:
 *  - this checklist: outcomes for the whole job, across turns and days
 *    ("Tests pass", "PR opened", "Code review approved");
 *  - the provider's own todo list (TodoWrite / Codex plan / OpenCode todos,
 *    see `onTodosUpdate`): the steps of the current turn.
 *
 * The checklist lives on the Session record (sessions.json) rather than in the
 * per-session state folder, because the sidebar needs it for every session,
 * loaded or not, and it is small.
 *
 * Every function here is pure apart from `turnTracker`, which is the per-turn
 * bookkeeping behind the "always call handoff_note" guard.
 */

export type StepStatus = 'todo' | 'active' | 'done' | 'waiting' | 'skipped';
export type StepOwner = 'agent' | 'user';
export type StepOrigin = 'template' | 'agent' | 'user';

export type Signal =
  | { kind: 'pr_opened' }
  | { kind: 'ci_passed' }
  | { kind: 'pr_approved' }
  | { kind: 'pr_merged' }
  | { kind: 'ticket_column'; column: string };

export interface ChecklistStep {
  id: string;
  title: string;
  owner: StepOwner;
  status: StepStatus;
  signal: Signal | null;
  /** Shown next to a done step: "CI green on a1b2c3", "PR #412". */
  evidence: string | null;
  /** Set while waiting: exactly what the user has to do. */
  ask: string | null;
  /** Why the step was added, skipped or reopened. */
  reason: string | null;
  addedBy: StepOrigin;
}

export interface Handoff {
  did: string;
  nextForUser: string | null;
  at: number;
  /** `auto` when the bridge wrote it because the agent ended a turn without one. */
  source: 'agent' | 'auto';
}

export interface ChecklistChange {
  at: number;
  by: 'agent' | 'user';
  summary: string;
  /** Steps as they were before this change, for Undo. Only agent changes keep one. */
  before: ChecklistStep[] | null;
}

export interface Checklist {
  goal: string;
  ticket: string | null;
  steps: ChecklistStep[];
  handoff: Handoff | null;
  /** Newest last; bounded. */
  changes: ChecklistChange[];
  /** User edits the agent has not been told about yet (cleared by the reminder). */
  unseenUserChanges: string[];
  updatedAt: number;
}

export const MAX_STEPS = 12;
const MAX_CHANGES = 20;

// ---------------------------------------------------------------------------
// Wire shape (snake_case, like the rest of sessionToJSON)
// ---------------------------------------------------------------------------

export function checklistToJSON(c: Checklist | null | undefined) {
  if (!c) return null;
  const last = c.changes[c.changes.length - 1] ?? null;
  return {
    goal: c.goal,
    ticket: c.ticket,
    steps: c.steps.map(s => ({
      id: s.id,
      title: s.title,
      owner: s.owner,
      status: s.status,
      signal: s.signal,
      evidence: s.evidence,
      ask: s.ask,
      reason: s.reason,
      added_by: s.addedBy,
    })),
    handoff: c.handoff
      ? { did: c.handoff.did, next_for_user: c.handoff.nextForUser, at: c.handoff.at, source: c.handoff.source }
      : null,
    last_change: last ? { at: last.at, by: last.by, summary: last.summary, can_undo: !!last.before } : null,
    updated_at: c.updatedAt,
  };
}

// ---------------------------------------------------------------------------
// Restore (sessions.json may be old, hand-edited or from a newer build)
// ---------------------------------------------------------------------------

const STATUSES: ReadonlySet<string> = new Set(['todo', 'active', 'done', 'waiting', 'skipped']);
const SIGNAL_KINDS: ReadonlySet<string> = new Set(['pr_opened', 'ci_passed', 'pr_approved', 'pr_merged', 'ticket_column']);
const str = (v: unknown, max = 500): string | null => (typeof v === 'string' && v.trim() ? v.slice(0, max) : null);
const num = (v: unknown, fallback: number): number => (typeof v === 'number' && Number.isFinite(v) ? v : fallback);

export function restoreSignal(v: unknown): Signal | null {
  if (!v || typeof v !== 'object') return null;
  const r = v as Record<string, unknown>;
  if (typeof r.kind !== 'string' || !SIGNAL_KINDS.has(r.kind)) return null;
  if (r.kind === 'ticket_column') {
    const column = str(r.column, 80);
    return column ? { kind: 'ticket_column', column } : null;
  }
  return { kind: r.kind } as Signal;
}

function restoreStep(v: unknown): ChecklistStep | null {
  if (!v || typeof v !== 'object') return null;
  const r = v as Record<string, unknown>;
  const id = str(r.id, 20);
  const title = str(r.title, 120);
  if (!id || !title) return null;
  return {
    id,
    title,
    owner: r.owner === 'user' ? 'user' : 'agent',
    status: typeof r.status === 'string' && STATUSES.has(r.status) ? (r.status as StepStatus) : 'todo',
    signal: restoreSignal(r.signal),
    evidence: str(r.evidence, 200),
    ask: str(r.ask, 300),
    reason: str(r.reason, 300),
    addedBy: r.addedBy === 'agent' || r.addedBy === 'user' ? r.addedBy : 'template',
  };
}

export function restoreChecklist(v: unknown): Checklist | null {
  if (!v || typeof v !== 'object') return null;
  const r = v as Record<string, unknown>;
  const goal = str(r.goal, 500) ?? '';
  if (!Array.isArray(r.steps)) return null;
  const steps = r.steps.map(restoreStep).filter((s): s is ChecklistStep => !!s).slice(0, MAX_STEPS);
  const h = r.handoff as Record<string, unknown> | null | undefined;
  const handoff: Handoff | null = h && typeof h === 'object' && str(h.did)
    ? { did: str(h.did)!, nextForUser: str(h.nextForUser), at: num(h.at, 0), source: h.source === 'auto' ? 'auto' : 'agent' }
    : null;
  const changes: ChecklistChange[] = Array.isArray(r.changes)
    ? r.changes.flatMap((c): ChecklistChange[] => {
        if (!c || typeof c !== 'object') return [];
        const o = c as Record<string, unknown>;
        const summary = str(o.summary);
        if (!summary) return [];
        const before = Array.isArray(o.before) ? o.before.map(restoreStep).filter((s): s is ChecklistStep => !!s) : null;
        return [{ at: num(o.at, 0), by: o.by === 'user' ? 'user' : 'agent', summary, before }];
      }).slice(-MAX_CHANGES)
    : [];
  // Note-only (no plan yet) is valid as long as it carries a handoff.
  if (!goal && !steps.length && !handoff) return null;
  return {
    goal,
    ticket: str(r.ticket, 40),
    steps,
    handoff,
    changes,
    unseenUserChanges: Array.isArray(r.unseenUserChanges) ? r.unseenUserChanges.filter((x): x is string => typeof x === 'string').slice(-10) : [],
    updatedAt: num(r.updatedAt, 0),
  };
}

// ---------------------------------------------------------------------------
// Plan
// ---------------------------------------------------------------------------

export interface PlanStepInput {
  title: string;
  owner?: StepOwner;
  signal?: Signal | null;
}

export interface PlanInput {
  goal: string;
  ticket?: string | null;
  steps: PlanStepInput[];
  reason?: string | null;
}

function nextId(steps: ChecklistStep[]): string {
  let n = 1;
  const taken = new Set(steps.map(s => s.id));
  while (taken.has(`s${n}`)) n++;
  return `s${n}`;
}

function pushChange(c: Checklist, change: ChecklistChange): ChecklistChange[] {
  return [...c.changes, change].slice(-MAX_CHANGES);
}

/**
 * Create the checklist, or replace it. Replacing keeps the status of steps
 * whose title is unchanged, so re-planning does not undo finished work, and
 * needs a reason the user will read.
 */
export function planChecklist(prev: Checklist | null, input: PlanInput, now = Date.now()): { checklist: Checklist } | { error: string } {
  const goal = input.goal.trim();
  if (!goal) return { error: 'goal cannot be empty.' };
  const titles = input.steps.map(s => s.title.trim()).filter(Boolean);
  if (titles.length < 2) return { error: 'A plan needs at least 2 steps.' };
  if (titles.length > MAX_STEPS) return { error: `A plan has at most ${MAX_STEPS} steps.` };
  // A note-only checklist (handoff_note before any plan) is not a plan to replace.
  if (prev && !prev.steps.length) prev = { ...prev, changes: [] };
  const hadPlan = !!prev && prev.steps.length > 0;
  if (hadPlan && !input.reason?.trim()) {
    return { error: 'This session already has a checklist. Pass `reason` to replace it, or use checklist_update to change single steps.' };
  }
  const kept = new Map((prev?.steps ?? []).map(s => [s.title.toLowerCase(), s]));
  const steps: ChecklistStep[] = [];
  for (const s of input.steps) {
    const title = s.title.trim();
    if (!title) continue;
    const old = kept.get(title.toLowerCase());
    steps.push({
      id: nextId(steps),
      title,
      owner: s.owner ?? old?.owner ?? 'agent',
      status: old?.status ?? 'todo',
      signal: s.signal ?? old?.signal ?? null,
      evidence: old?.evidence ?? null,
      ask: old?.ask ?? null,
      reason: old?.reason ?? null,
      addedBy: old?.addedBy ?? (hadPlan ? 'agent' : 'template'),
    });
  }
  const base: Checklist = prev ?? {
    goal, ticket: null, steps: [], handoff: null, changes: [], unseenUserChanges: [], updatedAt: now,
  };
  const checklist: Checklist = {
    ...base,
    goal,
    ticket: input.ticket?.trim() || base.ticket || null,
    steps,
    updatedAt: now,
    changes: hadPlan
      ? pushChange(prev!, { at: now, by: 'agent', summary: `Replaced the plan: ${input.reason!.trim()}`, before: prev!.steps })
      : base.changes,
  };
  return { checklist };
}

// ---------------------------------------------------------------------------
// Agent updates
// ---------------------------------------------------------------------------

export type UpdateOp =
  | { op: 'start'; step: string }
  | { op: 'done'; step: string; evidence?: string }
  | { op: 'wait'; step: string; ask: string }
  | { op: 'add'; title: string; after?: string; owner?: StepOwner; signal?: Signal | null; reason: string }
  | { op: 'skip'; step: string; reason: string }
  | { op: 'reopen'; step: string; reason: string }
  | { op: 'rename'; step: string; title: string };

/** Find a step by id, then by exact title, then by a unique case-insensitive prefix. */
export function findStep(steps: ChecklistStep[], ref: string): ChecklistStep | null {
  const r = ref.trim();
  if (!r) return null;
  const byId = steps.find(s => s.id === r);
  if (byId) return byId;
  const low = r.toLowerCase();
  const byTitle = steps.find(s => s.title.toLowerCase() === low);
  if (byTitle) return byTitle;
  const prefix = steps.filter(s => s.title.toLowerCase().startsWith(low));
  return prefix.length === 1 ? prefix[0] : null;
}

/** Ops that change the shape of the plan, and so are announced and undoable. */
const PLAN_OPS = new Set(['add', 'skip', 'reopen', 'rename']);

export function applyUpdates(prev: Checklist, ops: UpdateOp[], now = Date.now()): { checklist: Checklist; applied: string[] } | { error: string } {
  let steps = prev.steps.map(s => ({ ...s }));
  const applied: string[] = [];
  const planNotes: string[] = [];
  for (const [i, op] of ops.entries()) {
    const where = `ops[${i}] (${op.op})`;
    if (op.op === 'add') {
      const title = op.title.trim();
      if (!title) return { error: `${where}: title cannot be empty.` };
      if (steps.length >= MAX_STEPS) return { error: `${where}: the checklist already has ${MAX_STEPS} steps; skip one first.` };
      const step: ChecklistStep = {
        id: nextId(steps), title, owner: op.owner ?? 'agent', status: 'todo', signal: op.signal ?? null,
        evidence: null, ask: null, reason: op.reason.trim() || null, addedBy: 'agent',
      };
      let at = steps.length;
      if (op.after) {
        const after = findStep(steps, op.after);
        if (!after) return { error: `${where}: no step matches "${op.after}".` };
        at = steps.indexOf(after) + 1;
      }
      steps.splice(at, 0, step);
      applied.push(`added "${title}"`);
      planNotes.push(`added "${title}"`);
      continue;
    }
    const step = findStep(steps, op.step);
    if (!step) return { error: `${where}: no step matches "${op.step}". Steps: ${steps.map(s => `${s.id} "${s.title}"`).join(', ')}.` };
    switch (op.op) {
      case 'start':
        // One step in progress at a time keeps "now" unambiguous.
        for (const s of steps) if (s.status === 'active' && s !== step) s.status = 'todo';
        step.status = 'active';
        step.ask = null;
        applied.push(`started "${step.title}"`);
        break;
      case 'done':
        step.status = 'done';
        step.evidence = op.evidence?.trim() || step.evidence;
        step.ask = null;
        applied.push(`done "${step.title}"`);
        break;
      case 'wait':
        step.status = 'waiting';
        step.ask = op.ask.trim();
        applied.push(`"${step.title}" waits on the user`);
        break;
      case 'skip':
        step.status = 'skipped';
        step.reason = op.reason.trim();
        step.ask = null;
        applied.push(`skipped "${step.title}"`);
        planNotes.push(`skipped "${step.title}"`);
        break;
      case 'reopen':
        step.status = 'todo';
        step.reason = op.reason.trim();
        step.evidence = null;
        applied.push(`reopened "${step.title}"`);
        planNotes.push(`reopened "${step.title}"`);
        break;
      case 'rename': {
        const title = op.title.trim();
        if (!title) return { error: `${where}: title cannot be empty.` };
        applied.push(`renamed "${step.title}" to "${title}"`);
        step.title = title;
        break;
      }
    }
  }
  const planChanged = ops.some(o => PLAN_OPS.has(o.op) && o.op !== 'rename');
  const checklist: Checklist = {
    ...prev,
    steps,
    updatedAt: now,
    changes: planChanged
      ? pushChange(prev, { at: now, by: 'agent', summary: capitalize(planNotes.join(', ')), before: prev.steps })
      : prev.changes,
  };
  return { checklist, applied };
}

function capitalize(s: string): string {
  return s ? s[0].toUpperCase() + s.slice(1) : s;
}

export function setHandoff(prev: Checklist, did: string, nextForUser: string | null, source: Handoff['source'], now = Date.now()): Checklist {
  return { ...prev, handoff: { did: did.trim(), nextForUser: nextForUser?.trim() || null, at: now, source }, updatedAt: now };
}

// ---------------------------------------------------------------------------
// User edits (from the UI)
// ---------------------------------------------------------------------------

export type UserOp = { op: 'toggle'; step: string } | { op: 'add'; title: string } | { op: 'undo' };

export function applyUserOp(prev: Checklist, op: UserOp, now = Date.now()): { checklist: Checklist } | { error: string } {
  let steps = prev.steps.map(s => ({ ...s }));
  let note: string;
  if (op.op === 'undo') {
    const last = prev.changes[prev.changes.length - 1];
    if (!last || last.by !== 'agent' || !last.before) return { error: 'Nothing to undo.' };
    steps = last.before.map(s => ({ ...s }));
    note = `undid the agent's change ("${last.summary}")`;
    return {
      checklist: {
        ...prev, steps, updatedAt: now,
        changes: pushChange(prev, { at: now, by: 'user', summary: capitalize(note), before: null }),
        unseenUserChanges: [...prev.unseenUserChanges, note],
      },
    };
  }
  if (op.op === 'add') {
    const title = op.title.trim();
    if (!title) return { error: 'title cannot be empty.' };
    if (steps.length >= MAX_STEPS) return { error: `The checklist already has ${MAX_STEPS} steps.` };
    steps.push({
      id: nextId(steps), title, owner: 'user', status: 'todo', signal: null,
      evidence: null, ask: null, reason: null, addedBy: 'user',
    });
    note = `added the step "${title}"`;
  } else {
    const step = findStep(steps, op.step);
    if (!step) return { error: `No step matches "${op.step}".` };
    if (step.status === 'done') {
      step.status = 'todo';
      step.evidence = null;
      note = `unticked "${step.title}"`;
    } else {
      step.status = 'done';
      step.ask = null;
      step.evidence = 'checked by you';
      note = `ticked "${step.title}"`;
    }
  }
  return {
    checklist: {
      ...prev, steps, updatedAt: now,
      changes: pushChange(prev, { at: now, by: 'user', summary: capitalize(note), before: null }),
      unseenUserChanges: [...prev.unseenUserChanges, note],
    },
  };
}

// ---------------------------------------------------------------------------
// Signals (PR / CI / review / merge), ticked by the bridge
// ---------------------------------------------------------------------------

export interface PrFacts {
  /** A PR is linked to the session. */
  opened: boolean;
  number: number | null;
  merged: boolean;
  /** null = unknown (not fetched or no checks). */
  ciPassed: boolean | null;
  approved: boolean | null;
}

/** Tick (never untick, except a merged-but-not-approved disagreement) the steps whose signal the facts satisfy. */
export function applySignals(prev: Checklist, facts: PrFacts, now = Date.now()): Checklist | null {
  let changed = false;
  const pr = facts.number ? `PR #${facts.number}` : 'PR';
  const steps = prev.steps.map(s => {
    if (!s.signal || s.status === 'skipped' || s.status === 'done') return s;
    let evidence: string | null = null;
    switch (s.signal.kind) {
      case 'pr_opened': if (facts.opened) evidence = pr; break;
      case 'pr_merged': if (facts.merged) evidence = `${pr} merged`; break;
      case 'ci_passed': if (facts.ciPassed === true) evidence = `CI green on ${pr}`; break;
      case 'pr_approved': if (facts.approved === true || facts.merged) evidence = `${pr} approved`; break;
      case 'ticket_column': break;
    }
    if (!evidence) return s;
    changed = true;
    return { ...s, status: 'done' as const, evidence, ask: null };
  });
  return changed ? { ...prev, steps, updatedAt: now } : null;
}

// ---------------------------------------------------------------------------
// Text the agent reads
// ---------------------------------------------------------------------------

const STATUS_MARK: Record<StepStatus, string> = { todo: '[ ]', active: '[~]', done: '[x]', waiting: '[?]', skipped: '[-]' };

export function describeChecklist(c: Checklist | null | undefined): string {
  if (!c) return 'This session has no checklist yet. Create one with checklist_plan.';
  const lines = [
    `Goal: ${c.goal}${c.ticket ? ` (${c.ticket})` : ''}`,
    ...c.steps.map(s => {
      const extra = [
        s.owner === 'user' ? 'owner: user' : null,
        s.signal ? `signal: ${s.signal.kind}${s.signal.kind === 'ticket_column' ? `=${s.signal.column}` : ''}` : null,
        s.evidence ? `evidence: ${s.evidence}` : null,
        s.ask ? `asks: ${s.ask}` : null,
        s.reason ? `reason: ${s.reason}` : null,
      ].filter(Boolean).join('; ');
      return `${STATUS_MARK[s.status]} ${s.id} ${s.title}${extra ? ` (${extra})` : ''}`;
    }),
  ];
  if (c.handoff) lines.push(`Last handoff: ${c.handoff.did}${c.handoff.nextForUser ? ` Next for the user: ${c.handoff.nextForUser}` : ''}`);
  const userChanges = c.changes.filter(ch => ch.by === 'user').slice(-5);
  if (userChanges.length) lines.push(`Recent user edits: ${userChanges.map(ch => ch.summary).join('; ')}`);
  return lines.join('\n');
}

/** First sentence of the agent's final reply, as a stand-in handoff. */
export function fallbackHandoff(text: string | null | undefined): string | null {
  if (!text) return null;
  const plain = text
    .replace(/```[\s\S]*?```/g, ' ')
    .replace(/<[^>]+>/g, ' ')
    .replace(/^#+\s*/gm, '')
    .replace(/[*_`>|]/g, '')
    .replace(/\s+/g, ' ')
    .trim();
  if (!plain) return null;
  const m = plain.match(/^(.{12,220}?[.!?])(\s|$)/);
  const sentence = (m ? m[1] : plain).trim();
  return sentence.length > 220 ? `${sentence.slice(0, 217).trimEnd()}…` : sentence;
}

// ---------------------------------------------------------------------------
// Per-turn guard
// ---------------------------------------------------------------------------

interface TurnFlags {
  handoff: boolean;
  /** Ran any tool other than codiby bookkeeping. */
  worked: boolean;
}

/** Tools whose use does not count as "doing work" for the plan reminder. */
const BOOKKEEPING = /(^|__)(checklist_plan|checklist_update|checklist_get|handoff_note|rename_session|ui_link_pr|ui_list_pr_links|suggest_archive|suggest_new_session|post_system_note|TodoWrite|TaskCreate|TaskUpdate|TaskGet|TaskList|ToolSearch)$/;

const turns = new Map<string, TurnFlags>();
const pendingReminders = new Map<string, string[]>();

function flags(sessionId: string): TurnFlags {
  let f = turns.get(sessionId);
  if (!f) {
    f = { handoff: false, worked: false };
    turns.set(sessionId, f);
  }
  return f;
}

export const turnTracker = {
  noteToolUse(sessionId: string, toolName: string): void {
    if (!BOOKKEEPING.test(toolName)) flags(sessionId).worked = true;
  },
  noteHandoff(sessionId: string): void {
    flags(sessionId).handoff = true;
  },
  /**
   * Close the turn: returns whether a handoff was written and whether tools
   * ran, and resets the flags for the next turn.
   */
  endTurn(sessionId: string): TurnFlags {
    const f = turns.get(sessionId) ?? { handoff: false, worked: false };
    turns.delete(sessionId);
    return f;
  },
  remind(sessionId: string, text: string): void {
    const list = pendingReminders.get(sessionId) ?? [];
    if (!list.includes(text)) list.push(text);
    pendingReminders.set(sessionId, list);
  },
  /** Reminders queued for the next user turn, consumed. */
  takeReminders(sessionId: string): string[] {
    const list = pendingReminders.get(sessionId) ?? [];
    pendingReminders.delete(sessionId);
    return list;
  },
  forget(sessionId: string): void {
    turns.delete(sessionId);
    pendingReminders.delete(sessionId);
  },
};

export const REMIND_HANDOFF =
  'Your last turn ended without `handoff_note`. Call it as the last tool call of every turn, this one included: one sentence on what you did, and what the user must do next if anything.';
export const REMIND_PLAN =
  'This session is doing work but has no checklist. Call `checklist_plan` now, before continuing: fit the ticket or no-ticket template to the work.';

export function userChangesReminder(c: Checklist): string | null {
  if (!c.unseenUserChanges.length) return null;
  return `The user edited the checklist since your last turn: ${c.unseenUserChanges.join('; ')}. Respect these edits; call checklist_get if you need the full state.`;
}
