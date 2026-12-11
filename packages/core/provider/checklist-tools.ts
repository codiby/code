/**
 * The checklist tools every session gets (session/checklist.ts): plan the
 * work, update it as it moves, read it back, and leave a handoff note at the
 * end of every turn. Served by the in-process SDK server and the HTTP MCP
 * server alike (both go through buildSessionTools), so Claude, Codex and
 * OpenCode sessions all have them.
 *
 * Schemas are flat on purpose (an `op` enum plus optional fields, instead of a
 * discriminated union): some providers' tool-schema converters drop `oneOf`,
 * and a model that cannot see the variants cannot fill them. The handler
 * checks which fields each op needs and says so in the error.
 */

import type { CallToolResult } from '@modelcontextprotocol/sdk/types.js';
import { z } from 'zod';
import {
  applyUpdates, describeChecklist, planChecklist, setHandoff, turnTracker,
  type Checklist, type Signal, type UpdateOp,
} from '../session/checklist';
import { commitChecklist, getChecklist, refreshChecklistSignals } from '../session/checklist-store';
import type { SessionToolDef } from './sdk-tools';

const SIGNAL_KIND = z.enum(['pr_opened', 'ci_passed', 'pr_approved', 'pr_merged', 'ticket_column']);
const SIGNAL_HELP =
  'Lets the app tick the step itself: pr_opened (a PR is linked with ui_link_pr), ci_passed (all checks green on it), pr_approved (review approved), pr_merged, ticket_column (the ticket reached `column` on the board; you still mark it done yourself).';

function toSignal(kind: z.infer<typeof SIGNAL_KIND> | undefined, column: string | undefined): Signal | null {
  if (!kind) return null;
  if (kind === 'ticket_column') return { kind, column: column?.trim() || 'Done' };
  return { kind };
}

const ok = (text: string): CallToolResult => ({ content: [{ type: 'text', text }] });
const err = (text: string): CallToolResult => ({ content: [{ type: 'text', text }], isError: true });

export const CHECKLIST_PLAN_DESCRIPTION = [
  'Create the checklist of what is left to finish the work this session is for. The app pins it above the chat and shows its progress in the sidebar, so the user can see where this session stands without asking you. It mirrors the conversation and never replaces it: what the user must know or do goes in your chat reply.',
  '',
  'Call it ONCE, as soon as you know what the work is (after reading the ticket or the first request), before changing anything. Start from a template and fit it to the work: drop steps that do not apply, add the ones this work needs, rename steps to say what they mean here.',
  '- Ticket: Implement the change → Tests pass → PR opened → Code review approved → QA → Ready to release',
  '- No ticket: Implement → Verify → Hand off',
  '',
  'Steps are outcomes someone could check ("Tests pass", "Migration applied on staging"), not activities ("Look at the tests"). Keep 3–8. Give PR/CI/review/merge steps a `signal` so the app ticks them. Mark steps the user owns (review, QA, approvals) with owner "user".',
  '',
  'The session already has a checklist? Use checklist_update for single steps. Calling this again replaces the plan and needs `reason`; steps with the same title keep their status.',
].join('\n');

export const CHECKLIST_UPDATE_DESCRIPTION = [
  'Update this session\'s checklist. Several ops in one call are applied in order, all or nothing.',
  '',
  'Ops (`step` takes a step id like "s3" or its title):',
  '- start {step}: the step you are working on now (one at a time).',
  '- done {step, evidence}: the moment it is true, with evidence the user can trust ("CI green on a1b2c3", "PR #412", "3 files, +84 −12").',
  '- wait {step, ask}: the step needs the user (approval, review, QA, a decision); `ask` says exactly what they must do. Ask it in your chat reply too, in full: `ask` only repeats it for the checklist.',
  '- add {title, reason, after?, owner?, signal?}: a step the work turned out to need.',
  '- skip {step, reason}: a step that no longer applies. Never drop a step silently; skip it.',
  '- reopen {step, reason}: a done step that broke.',
  '- rename {step, title}.',
  '',
  'add, skip and reopen are shown to the user as "the agent changed the plan", with your reason and an Undo button: write the reason for them, in one line.',
].join('\n');

export const HANDOFF_NOTE_DESCRIPTION = [
  'Leave a note for the user about this turn. Call it as the LAST tool call of EVERY turn, without exception, short turns and greetings included.',
  '',
  '`did`: what happened this turn in one sentence, written for someone coming back hours later who does not want to scroll ("Added both columns and fixed the serializer; the export tests are running.").',
  '`next_for_user`: the one thing the user must do next, if any ("Approve the DB migration", "Review PR #412"). Omit it when the next move is yours.',
  '',
  'Shown as "Where you left off" above the chat and on the session\'s row in the sidebar. Same language as the conversation.',
  '',
  'It summarizes your reply for a glance later; it never replaces it. Anything in `next_for_user` must already be in your chat reply, with its context. Do not refer to this note from the chat.',
].join('\n');

export const CHECKLIST_GET_DESCRIPTION =
  'Read this session\'s checklist: goal, steps with their ids and status, the last handoff and the user\'s recent edits. Call it after the conversation was summarized, when you resume an older session, or when told the user edited the checklist.';

export function checklistTools(sessionId: string): SessionToolDef[] {
  const def = <T extends z.ZodRawShape>(
    name: string, description: string, inputSchema: T,
    handler: (args: z.infer<z.ZodObject<T>>) => Promise<CallToolResult>,
  ): SessionToolDef => ({ name, description, inputSchema, handler });

  const save = (c: Checklist): boolean => commitChecklist(sessionId, c);

  return [
    def('checklist_plan', CHECKLIST_PLAN_DESCRIPTION, {
      goal: z.string().min(1).max(300).describe('What the user asked for, in one sentence. Shown as "You asked".'),
      ticket: z.string().max(40).optional().describe('Ticket id if there is one, e.g. "FEAT-F90".'),
      steps: z.array(z.object({
        title: z.string().min(1).max(80).describe('An outcome someone can check, e.g. "Tests pass".'),
        owner: z.enum(['agent', 'user']).optional().describe('"user" for steps the user does (review, QA, approvals). Default "agent".'),
        signal: SIGNAL_KIND.optional().describe(SIGNAL_HELP),
        column: z.string().max(60).optional().describe('Board column, only with signal "ticket_column".'),
      })).min(2).max(12),
      reason: z.string().max(200).optional().describe('Required only when replacing an existing plan: why, in one line.'),
    }, async (args) => {
      const res = planChecklist(getChecklist(sessionId), {
        goal: args.goal,
        ticket: args.ticket ?? null,
        steps: args.steps.map(s => ({ title: s.title, owner: s.owner, signal: toSignal(s.signal, s.column) })),
        reason: args.reason ?? null,
      });
      if ('error' in res) return err(res.error);
      if (!save(res.checklist)) return err(`Session ${sessionId} not found.`);
      void refreshChecklistSignals(sessionId);
      return ok(`Checklist saved.\n${describeChecklist(res.checklist)}`);
    }),

    def('checklist_update', CHECKLIST_UPDATE_DESCRIPTION, {
      ops: z.array(z.object({
        op: z.enum(['start', 'done', 'wait', 'add', 'skip', 'reopen', 'rename']),
        step: z.string().max(120).optional().describe('Step id ("s3") or title. Required for every op but add.'),
        title: z.string().max(80).optional().describe('add / rename: the step title.'),
        evidence: z.string().max(160).optional().describe('done: what proves it.'),
        ask: z.string().max(240).optional().describe('wait: exactly what the user must do.'),
        reason: z.string().max(240).optional().describe('add / skip / reopen: why, in one line the user will read.'),
        after: z.string().max(120).optional().describe('add: insert after this step (default: at the end).'),
        owner: z.enum(['agent', 'user']).optional().describe('add: who does the step. Default "agent".'),
        signal: SIGNAL_KIND.optional().describe(`add: ${SIGNAL_HELP}`),
        column: z.string().max(60).optional().describe('add: board column, only with signal "ticket_column".'),
      })).min(1).max(12),
    }, async (args) => {
      const current = getChecklist(sessionId);
      if (!current) return err('This session has no checklist yet. Call checklist_plan first.');
      const ops: UpdateOp[] = [];
      for (const [i, o] of args.ops.entries()) {
        const need = (field: string, v: string | undefined) => (v?.trim() ? null : `ops[${i}] (${o.op}) needs \`${field}\`.`);
        const missing =
          o.op === 'add' ? need('title', o.title) ?? need('reason', o.reason)
          : need('step', o.step)
            ?? (o.op === 'wait' ? need('ask', o.ask) : null)
            ?? (o.op === 'skip' || o.op === 'reopen' ? need('reason', o.reason) : null)
            ?? (o.op === 'rename' ? need('title', o.title) : null);
        if (missing) return err(missing);
        switch (o.op) {
          case 'add': ops.push({ op: 'add', title: o.title!, reason: o.reason!, after: o.after, owner: o.owner, signal: toSignal(o.signal, o.column) }); break;
          case 'start': ops.push({ op: 'start', step: o.step! }); break;
          case 'done': ops.push({ op: 'done', step: o.step!, evidence: o.evidence }); break;
          case 'wait': ops.push({ op: 'wait', step: o.step!, ask: o.ask! }); break;
          case 'skip': ops.push({ op: 'skip', step: o.step!, reason: o.reason! }); break;
          case 'reopen': ops.push({ op: 'reopen', step: o.step!, reason: o.reason! }); break;
          case 'rename': ops.push({ op: 'rename', step: o.step!, title: o.title! }); break;
        }
      }
      const res = applyUpdates(current, ops);
      if ('error' in res) return err(res.error);
      if (!save(res.checklist)) return err(`Session ${sessionId} not found.`);
      void refreshChecklistSignals(sessionId);
      return ok(`Updated: ${res.applied.join('; ')}.`);
    }),

    def('checklist_get', CHECKLIST_GET_DESCRIPTION, {}, async () => {
      const c = getChecklist(sessionId);
      if (c?.unseenUserChanges.length) save({ ...c, unseenUserChanges: [] });
      return ok(describeChecklist(c));
    }),

    def('handoff_note', HANDOFF_NOTE_DESCRIPTION, {
      did: z.string().min(1).max(300).describe('What happened this turn, in one sentence.'),
      next_for_user: z.string().max(240).optional().describe('The one thing the user must do next, if any.'),
    }, async (args) => {
      turnTracker.noteHandoff(sessionId);
      const current = getChecklist(sessionId);
      // A turn without a plan (a greeting, a quick question) still leaves its
      // note; it lives on a goal-less checklist the UI shows as a note only.
      const base: Checklist = current ?? {
        goal: '', ticket: null, steps: [], handoff: null, changes: [], unseenUserChanges: [], updatedAt: Date.now(),
      };
      if (!save(setHandoff(base, args.did, args.next_for_user ?? null, 'agent'))) return err(`Session ${sessionId} not found.`);
      return ok(current ? 'Handoff saved.' : 'Handoff saved. This session has no checklist yet: if it is doing work, call checklist_plan next turn.');
    }),
  ];
}
