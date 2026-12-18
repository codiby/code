/**
 * Where a session's checklist is read and written: on the Session record, saved
 * to sessions.json and pushed to every client with the session list (the
 * sidebar shows each session's progress). The rules themselves are in
 * session/checklist.ts; this file only stores, broadcasts, and feeds it the PR
 * facts the bridge can see.
 */

import { runGh } from '../handlers/pr';
import { log } from '../lib/logger';
import { isHubAgent } from '../provider/hub-agent';
import { getPRLinks } from './storage';
import { notifySessionList, saveSessions, sessions } from './sessions';
import { getSessionState } from './state';
import {
  applySignals, fallbackHandoff, REMIND_HANDOFF, REMIND_PLAN, setHandoff, turnTracker, userChangesReminder,
  type Checklist, type PrFacts,
} from './checklist';

export function getChecklist(sessionId: string): Checklist | null {
  return sessions.get(sessionId)?.checklist ?? null;
}

export function commitChecklist(sessionId: string, checklist: Checklist | null): boolean {
  const session = sessions.get(sessionId);
  if (!session) return false;
  session.checklist = checklist;
  saveSessions();
  notifySessionList();
  return true;
}

// ---------------------------------------------------------------------------
// PR signals
// ---------------------------------------------------------------------------

const GH_MIN_INTERVAL_MS = 60_000;
const lastGh = new Map<string, number>();
const inFlight = new Set<string>();

type Rollup = { conclusion?: string | null; status?: string | null; state?: string | null }[];

/** CI verdict from `statusCheckRollup`: true when every check passed, false on any failure, null while running or with no checks. */
export function ciFromRollup(rollup: Rollup | null | undefined): boolean | null {
  if (!Array.isArray(rollup) || rollup.length === 0) return null;
  let pending = false;
  for (const c of rollup) {
    const v = (c.conclusion || c.state || '').toUpperCase();
    if (['FAILURE', 'ERROR', 'CANCELLED', 'TIMED_OUT', 'ACTION_REQUIRED', 'STARTUP_FAILURE'].includes(v)) return false;
    if (!['SUCCESS', 'NEUTRAL', 'SKIPPED'].includes(v)) pending = true;
  }
  return pending ? null : true;
}

/**
 * Tick the steps whose signal the session's linked PR satisfies. Opened and
 * merged come from the link itself; CI and review need `gh pr view`, which is
 * only run while a step still waits on them, and at most once a minute per
 * session. Never throws: a missing `gh` just leaves the steps to the agent.
 */
export async function refreshChecklistSignals(sessionId: string, now = Date.now()): Promise<void> {
  const c = getChecklist(sessionId);
  if (!c) return;
  const open = c.steps.filter(s => s.signal && s.status !== 'done' && s.status !== 'skipped');
  if (!open.length) return;
  const links = getPRLinks(sessionId);
  if (!links.length) return;
  const link = [...links].sort((a, b) => (b.linkedAt ?? 0) - (a.linkedAt ?? 0))[0];
  const facts: PrFacts = {
    opened: true,
    number: link.prNumber,
    merged: (link.state || '').toUpperCase() === 'MERGED',
    ciPassed: null,
    approved: null,
  };
  const needsGh = !facts.merged && open.some(s => s.signal!.kind === 'ci_passed' || s.signal!.kind === 'pr_approved' || s.signal!.kind === 'pr_merged');
  if (needsGh && !inFlight.has(sessionId) && now - (lastGh.get(sessionId) ?? 0) >= GH_MIN_INTERVAL_MS) {
    inFlight.add(sessionId);
    lastGh.set(sessionId, now);
    try {
      const cwd = link.cwd || sessions.get(sessionId)?.cwd;
      const res = await runGh(['pr', 'view', link.url || String(link.prNumber), '--json', 'state,reviewDecision,statusCheckRollup'], cwd);
      if (res.ok) {
        const pr = JSON.parse(res.stdout) as { state?: string; reviewDecision?: string; statusCheckRollup?: Rollup };
        facts.merged = (pr.state || '').toUpperCase() === 'MERGED';
        facts.ciPassed = ciFromRollup(pr.statusCheckRollup);
        facts.approved = pr.reviewDecision ? pr.reviewDecision === 'APPROVED' : null;
      }
    } catch (e) {
      log(`[checklist] gh pr view failed for ${sessionId.slice(0, 8)}: ${e instanceof Error ? e.message : String(e)}`);
    } finally {
      inFlight.delete(sessionId);
    }
  }
  // Re-read: the checklist may have changed while gh ran.
  const current = getChecklist(sessionId);
  if (!current) return;
  const next = applySignals(current, facts);
  if (next) commitChecklist(sessionId, next);
}

// ---------------------------------------------------------------------------
// Turn guard: every turn leaves a handoff, every working session has a plan
// ---------------------------------------------------------------------------

/** Text of the last main-thread assistant reply, for the stand-in handoff. */
function lastAssistantText(sessionId: string): string | null {
  const msgs = getSessionState(sessionId).messages;
  for (let i = msgs.length - 1; i >= 0; i--) {
    const m = msgs[i];
    if (m.role === 'user') return null;
    if (m.role === 'assistant' && !m.isThinking && !m.toolName && !m.isToolResult && typeof m.content === 'string' && m.content.trim()) {
      return m.content;
    }
  }
  return null;
}

/**
 * Called when a turn completes. When the agent skipped `handoff_note`, the
 * first sentence of its reply stands in (so the strip and the sidebar never
 * go stale) and the next turn opens with a reminder. A turn that ran tools in
 * a session with no plan gets the plan reminder.
 */
export function onChecklistTurnEnd(sessionId: string, info: { resultText?: string; isError?: boolean }): void {
  const turn = turnTracker.endTurn(sessionId);
  if (!sessions.has(sessionId)) return;
  // The hub's agent has no checklist or handoff tools (provider/hub-agent.ts):
  // reminding it to call them would only send it after tools it lacks.
  if (isHubAgent()) return;
  if (!turn.handoff) {
    const did = fallbackHandoff(info.isError ? null : (info.resultText || lastAssistantText(sessionId)));
    if (did) {
      const base: Checklist = getChecklist(sessionId) ?? {
        goal: '', ticket: null, steps: [], handoff: null, changes: [], unseenUserChanges: [], updatedAt: Date.now(),
      };
      commitChecklist(sessionId, setHandoff(base, did, null, 'auto'));
    }
    if (!info.isError) turnTracker.remind(sessionId, REMIND_HANDOFF);
  }
  if (turn.worked && !info.isError && !(getChecklist(sessionId)?.steps.length)) {
    turnTracker.remind(sessionId, REMIND_PLAN);
  }
  void refreshChecklistSignals(sessionId);
}

/**
 * The `<system-reminder>` to put in front of the next message sent to the
 * provider: the queued guard reminders and the user's checklist edits the
 * agent has not seen. Consumes both. Null when there is nothing to say.
 */
export function takeChecklistNotices(sessionId: string): string | null {
  const lines = turnTracker.takeReminders(sessionId);
  const c = getChecklist(sessionId);
  const edits = c ? userChangesReminder(c) : null;
  if (edits && c) {
    lines.push(edits);
    commitChecklist(sessionId, { ...c, unseenUserChanges: [] });
  }
  if (!lines.length) return null;
  return ['<system-reminder>', ...lines, '</system-reminder>'].join('\n');
}
