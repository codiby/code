import { z } from 'zod';
import type { RouteDocs } from '../openapi';
import { automationInputSchema, automationPatchSchema } from '../../automation/types';
import {
  addSessionSchema,
  boardInputSchema,
  boardPatchSchema,
  moveSessionSchema,
  setSessionStatusSchema,
  statusInputSchema,
  statusOrderSchema,
  statusPatchSchema,
  transitionInputSchema,
} from '../../boards/types';
import { proposalInputSchema, requirementInputSchema, requirementPatchSchema, targetSchema } from '../../requirements/types';

// Request bodies reuse the schemas the handlers parse with, so the docs and
// the handlers' own checks cannot drift apart.

const ok = z.object({ ok: z.boolean() });

// ── Automations ─────────────────────────────────────────────────────────────

const automation = z.object({
  id: z.string(),
  name: z.string(),
  description: z.string().nullable().describe('For a managed automation, its label.'),
  triggerType: z.enum(['cron', 'webhook', 'once']),
  cronExpression: z.string().nullable(),
  timezone: z.string(),
  enabled: z.boolean(),
  prompt: z.string(),
  cwd: z.string(),
  provider: z.string(),
  model: z.string().nullable(),
  permissionMode: z.string(),
  effort: z.string().nullable(),
  concurrencyPolicy: z.string(),
  maxRuntimeMs: z.number().nullable(),
  nextRunAt: z.number().nullable().describe('Epoch millis of the next scheduled run.'),
  targetSessionId: z.string().nullable().describe('Runs continue this session instead of spawning a new one.'),
  runAt: z.number().nullable().describe('One-shot automations: when to fire (epoch millis).'),
  createdAt: z.number(),
  updatedAt: z.number(),
  deletedAt: z.number().nullable(),
  managed: z.object({
    by: z.string(),
    kind: z.string(),
    label: z.string(),
    deletable: z.boolean().optional(),
    editHint: z.string().optional(),
  }).nullable().describe('Set when a feature (e.g. the Agent) owns the row; such rows are read-only here.'),
  targetSessionName: z.string().nullable(),
});

const runStatus = z.enum(['scheduled', 'running', 'succeeded', 'failed', 'timed_out', 'cancelled', 'skipped']);

const automationRun = z.object({
  id: z.string(),
  automationId: z.string(),
  automationName: z.string(),
  sessionId: z.string().nullable(),
  trigger: z.string().describe('scheduled, manual or webhook'),
  scheduledFor: z.number().nullable(),
  status: runStatus,
  startedAt: z.number().nullable(),
  finishedAt: z.number().nullable(),
  durationMs: z.number().nullable(),
  resultText: z.string().nullable(),
  error: z.string().nullable(),
  stopReason: z.string().nullable(),
  costUsd: z.number().nullable(),
  inputTokens: z.number().nullable(),
  outputTokens: z.number().nullable(),
  createdAt: z.number(),
});

// ── Boards ──────────────────────────────────────────────────────────────────

const board = z.object({
  id: z.string(),
  name: z.string(),
  description: z.string().nullable(),
  workflowMode: z.enum(['free', 'strict']),
  createdAt: z.number(),
  updatedAt: z.number(),
  deletedAt: z.number().nullable(),
});

const boardStatus = z.object({
  id: z.string(),
  boardId: z.string(),
  name: z.string(),
  color: z.string(),
  category: z.enum(['todo', 'in_progress', 'done']),
  position: z.number(),
  isInitial: z.boolean(),
  wipLimit: z.number().nullable(),
  createdAt: z.number(),
  updatedAt: z.number(),
});

const boardTransition = z.object({
  id: z.string(),
  boardId: z.string(),
  fromStatusId: z.string().nullable().describe('Null means from any status.'),
  toStatusId: z.string(),
  name: z.string().nullable(),
  createdAt: z.number(),
});

const placement = z.object({
  sessionId: z.string(),
  boardId: z.string(),
  statusId: z.string(),
  position: z.number(),
  addedAt: z.number(),
  updatedAt: z.number(),
});

const boardEvent = z.object({
  id: z.string(),
  boardId: z.string(),
  sessionId: z.string(),
  fromStatusId: z.string().nullable(),
  toStatusId: z.string().nullable(),
  actor: z.string(),
  createdAt: z.number(),
});

const placementResult = z.object({
  placement,
  overWipLimit: z.boolean().describe('The target column now holds more sessions than its WIP limit.'),
});

// ── Requirements ────────────────────────────────────────────────────────────

const requirement = z.object({
  id: z.string(),
  sessionId: z.string(),
  position: z.number(),
  title: z.string(),
  kind: z.enum(['command', 'visual']),
  command: z.string().nullable(),
  timeoutMs: z.number().nullable(),
  judgePrompt: z.string().nullable(),
  imagePath: z.string().nullable(),
  captureBrowser: z.string().nullable(),
  captureUrl: z.string().nullable(),
  state: z.enum(['draft', 'locked', 'waived', 'tampered']),
  status: z.enum(['pending', 'running', 'passing', 'failing']),
  waiverReason: z.string().nullable(),
  lastExitCode: z.number().nullable(),
  lastOutput: z.string().nullable(),
  lastVerdict: z.string().nullable(),
  lastImagePath: z.string().nullable(),
  lastRunAt: z.number().nullable(),
  prevHash: z.string().nullable(),
  signature: z.string(),
  resultSignature: z.string().nullable(),
  createdAt: z.number(),
  updatedAt: z.number(),
  degenerateWarning: z.string().nullable().describe('Set when the check cannot really fail (e.g. `true`, a bare echo).'),
});

const proposal = z.object({
  id: z.string(),
  sessionId: z.string(),
  requirementId: z.string(),
  action: z.enum(['edit', 'delete', 'waive']),
  payload: z.string().nullable().describe('JSON-encoded requirement patch for `edit` proposals.'),
  reason: z.string(),
  status: z.enum(['pending', 'approved', 'rejected']),
  createdAt: z.number(),
  resolvedAt: z.number().nullable(),
});

const progress = z.object({
  total: z.number(),
  locked: z.number(),
  draft: z.number(),
  waived: z.number(),
  tampered: z.number(),
  passing: z.number(),
  failing: z.number(),
  pending: z.number(),
  pendingProposals: z.number(),
  complete: z.boolean().describe('At least one locked requirement and all of them pass.'),
});

const snapshotShape = {
  target: z.string().nullable(),
  requirements: z.array(requirement),
  proposals: z.array(proposal).describe('Pending proposals, newest first.'),
  progress,
};
const snapshot = z.object(snapshotShape);

const requirementEvent = z.object({
  id: z.string(),
  sessionId: z.string(),
  requirementId: z.string().nullable(),
  event: z.string(),
  actor: z.enum(['agent', 'user', 'runner']),
  detail: z.string().nullable(),
  createdAt: z.number(),
});

// ── Inbox ───────────────────────────────────────────────────────────────────

const inboxItem = z.object({
  id: z.string().describe('The source\'s own key, e.g. `slack:<channel>:<ts>`.'),
  source: z.enum(['slack', 'pr']),
  kind: z.string(),
  title: z.string(),
  body: z.string(),
  context: z.record(z.string(), z.unknown()).describe('Source-specific data; `sessionId` once handed to an agent.'),
  url: z.string().nullable(),
  occurredAt: z.number(),
  readAt: z.number().nullable(),
  doneAt: z.number().nullable(),
});

/** Docs with zod schemas for this domain's routes; they override api/route-docs.ts. */
export const workDocs: RouteDocs = {
  // ── Automations ──
  'GET /automations': {
    tags: ['Automations'],
    summary: 'List automations',
    response: z.object({ automations: z.array(automation) }),
  },
  'POST /automations': {
    status: 201,
    tags: ['Automations'],
    summary: 'Create an automation',
    description: '`cronExpression` is required for `cron`, `runAt` for `once`; `cwd` may be omitted only with a `targetSessionId`. Answers 201.',
    body: automationInputSchema,
    response: z.object({ automation }),
  },
  'GET /automations/:id': {
    tags: ['Automations'],
    summary: 'Get an automation',
    response: z.object({ automation }),
  },
  'POST /automations/:id/update': {
    tags: ['Automations'],
    summary: 'Update and reschedule an automation',
    description: 'Only the fields sent change. Managed automations (owned by a feature) answer 409.',
    body: automationPatchSchema,
    response: z.object({ automation }),
  },
  'POST /automations/:id/delete': {
    tags: ['Automations'],
    summary: 'Soft-delete an automation',
    response: ok,
  },
  'POST /automations/:id/run': {
    status: 202,
    tags: ['Automations'],
    summary: 'Trigger an automation manually',
    description: 'Answers 202 with the run; 409 when the run was skipped because another is active.',
    response: z.object({ run: automationRun }),
  },
  'POST /automations/:id/webhook': {
    status: 202,
    tags: ['Automations'],
    summary: 'Run an automation from a webhook (the body is passed to the run)',
    description: 'The body is free-form: it is read as text (JSON is re-indented) and handed to the run verbatim, so no body schema applies. Only `webhook` automations accept it. Answers 202 with the run.',
    response: z.object({ run: automationRun }),
  },
  'GET /automations/:id/runs': {
    tags: ['Automations'],
    summary: 'List automation runs',
    query: z.object({
      limit: z.coerce.number().int().optional().describe('Page size, clamped to 1–100 (default 50).'),
      before: z.coerce.number().optional().describe('Cursor: only runs created before this epoch-millis time (`nextCursor` of the previous page).'),
      status: runStatus.optional().describe('Only runs with this status.'),
    }),
    response: z.object({
      runs: z.array(automationRun),
      nextCursor: z.number().nullable().describe('Pass as `before` for the next page; null on the last page.'),
    }),
  },
  'GET /automations/:id/runs/:runId': {
    tags: ['Automations'],
    summary: 'Get a run',
    response: z.object({ run: automationRun }),
  },
  'GET /automations/:id/runs/:runId/result': {
    tags: ['Automations'],
    summary: 'Get a run result and usage',
    response: z.object({
      runId: z.string(),
      status: runStatus,
      resultText: z.string().nullable(),
      error: z.string().nullable(),
      stopReason: z.string().nullable(),
      costUsd: z.number().nullable(),
      inputTokens: z.number().nullable(),
      outputTokens: z.number().nullable(),
    }),
  },
  'POST /automations/:id/runs/:runId/cancel': {
    tags: ['Automations'],
    summary: 'Cancel an active run',
    response: ok,
  },

  // ── Boards ──
  'GET /boards': {
    tags: ['Boards'],
    summary: 'List boards',
    response: z.object({ boards: z.array(board) }),
  },
  'POST /boards': {
    status: 201,
    tags: ['Boards'],
    summary: 'Create a board',
    description: 'Without `statuses`, the board starts with To Do / In Progress / Done. The first status is initial unless another sets `isInitial`. Answers 201.',
    body: boardInputSchema,
    response: z.object({ board }),
  },
  'GET /boards/:id': {
    tags: ['Boards'],
    summary: 'Get a board with its statuses, transitions and sessions',
    description: 'Only sessions the bridge still knows are listed.',
    response: z.object({
      board,
      statuses: z.array(boardStatus),
      transitions: z.array(boardTransition),
      sessions: z.array(placement),
    }),
  },
  'POST /boards/:id/update': {
    tags: ['Boards'],
    summary: 'Rename a board or change its workflow mode',
    body: boardPatchSchema,
    response: z.object({ board }),
  },
  'POST /boards/:id/delete': {
    tags: ['Boards'],
    summary: 'Soft-delete a board and free its sessions',
    response: ok,
  },
  'POST /boards/:id/statuses': {
    status: 201,
    tags: ['Boards'],
    summary: 'Add a status (column) at the end',
    description: 'Answers 201; 409 on a duplicate name.',
    body: statusInputSchema,
    response: z.object({ status: boardStatus }),
  },
  'POST /boards/:id/statuses/reorder': {
    tags: ['Boards'],
    summary: 'Reorder statuses',
    description: '`statusIds` must list every status of the board once.',
    body: statusOrderSchema,
    response: z.object({ statuses: z.array(boardStatus) }),
  },
  'POST /boards/:id/statuses/:statusId/update': {
    tags: ['Boards'],
    summary: 'Update a status; `isInitial: true` takes the flag from the current initial',
    body: statusPatchSchema,
    response: z.object({ status: boardStatus }),
  },
  'POST /boards/:id/statuses/:statusId/delete': {
    tags: ['Boards'],
    summary: 'Delete a status',
    description: '409 when sessions sit in the status and no `reassignTo` is given, or when it is the last status.',
    query: z.object({
      reassignTo: z.string().optional().describe('Status id to move the sessions in this status to. Required when the status has sessions.'),
    }),
    response: ok,
  },
  'POST /boards/:id/transitions': {
    status: 201,
    tags: ['Boards'],
    summary: 'Allow a move between two statuses (strict boards)',
    description: 'Answers 201; 409 when the transition already exists.',
    body: transitionInputSchema,
    response: z.object({ transition: boardTransition }),
  },
  'POST /boards/:id/transitions/:transitionId/delete': {
    tags: ['Boards'],
    summary: 'Remove a transition',
    response: ok,
  },
  'POST /boards/:id/sessions': {
    status: 201,
    tags: ['Boards'],
    summary: 'Put a session on the board',
    description: 'Lands on the initial status unless `statusId`/`status` says otherwise. A session already on another board is moved; the response carries `movedFromBoardId`. Answers 201.',
    body: addSessionSchema,
    response: placementResult.extend({
      movedFromBoardId: z.string().nullable().describe('The board the session was taken off, if any.'),
    }),
  },
  'POST /boards/:id/sessions/:sessionId/move': {
    tags: ['Boards'],
    summary: 'Move a session to another status or position',
    description: '409 when the board is strict and no transition allows the move.',
    body: moveSessionSchema,
    response: placementResult,
  },
  'POST /boards/:id/sessions/:sessionId/remove': {
    tags: ['Boards'],
    summary: 'Take a session off the board',
    response: ok,
  },
  'GET /sessions/:id/board': {
    tags: ['Boards'],
    summary: 'Board, status and move history of a session',
    description: '`{ placement: null }` when the session is on no board.',
    response: z.object({
      placement: placement.nullable(),
      board: board.nullable().optional(),
      status: boardStatus.nullable().optional(),
      events: z.array(boardEvent).optional().describe('Move history of the session.'),
    }),
  },
  'POST /sessions/:id/board/set-status': {
    tags: ['Boards'],
    summary: 'Set the status of a session by session id (for external pollers)',
    description: 'Idempotent: posting the status the session already has returns `changed: false` and records no history. Strict boards still enforce their transitions. `boardId` is only used to put a session that is on no board yet onto one. Answers 201 when the session joined a board, 200 otherwise.',
    body: setSessionStatusSchema,
    response: placementResult.extend({
      changed: z.boolean().describe('False when the session already had this status.'),
      added: z.boolean().describe('True when the session was put on `boardId` by this call.'),
    }),
  },

  // ── Requirements ──
  'GET /sessions/:id/requirements': {
    tags: ['Requirements'],
    summary: 'Target, requirements, pending proposals and progress',
    response: snapshot,
  },
  'POST /sessions/:id/requirements': {
    status: 201,
    tags: ['Requirements'],
    summary: 'Add requirements as the user',
    description: 'A visual check\'s `image` (a path or raw base64) is copied into the session\'s requirement store. Answers 201.',
    body: z.object({ requirements: z.array(requirementInputSchema).min(1).max(50) }),
    response: snapshot,
  },
  'POST /sessions/:id/requirements/target/update': {
    tags: ['Requirements'],
    summary: 'Set the session Target',
    body: targetSchema,
    response: snapshot,
  },
  'GET /sessions/:id/requirements/events': {
    tags: ['Requirements'],
    summary: 'Append-only audit trail',
    query: z.object({
      limit: z.coerce.number().int().optional().describe('Max events, clamped to 1–500 (default 200).'),
    }),
    response: z.object({ events: z.array(requirementEvent).describe('Newest first.') }),
  },
  'POST /sessions/:id/requirements/run': {
    tags: ['Requirements'],
    summary: 'Run the checks server-side',
    description: 'Commands run via `bash -lc` in the session cwd; visual checks are graded by a separate judge model. Outcomes are written by the runner and signed — nothing else can set a requirement to passing. Only draft and locked requirements run. The body is optional.',
    body: z.object({
      ids: z.array(z.string()).optional().describe('Requirement ids to run; omitted or empty runs all of them.'),
    }).optional(),
    response: z.object({
      ...snapshotShape,
      summary: z.object({
        ran: z.number(),
        results: z.array(z.object({
          id: z.string(),
          title: z.string(),
          status: z.enum(['passing', 'failing']),
          detail: z.string(),
        })),
        progress,
        skipped: z.array(z.string()).describe('Requirements not run (waived or tampered), or a note that a run is already in flight.'),
      }),
    }),
  },
  'POST /sessions/:id/requirements/:rid/update': {
    tags: ['Requirements'],
    summary: 'Approve, unlock, waive or edit a requirement',
    description: 'Send `{ action: "lock" | "unlock" | "waive", reason? }` for a lifecycle change, or a `{ title?, check? }` patch to edit it. A tampered requirement answers 409.',
    body: z.union([
      z.object({
        action: z.enum(['lock', 'unlock', 'waive']).describe('lock approves the requirement.'),
        reason: z.string().optional().describe('Waiver reason (waive only; default "Waived by the user").'),
      }),
      requirementPatchSchema,
    ]),
    response: snapshot,
  },
  'POST /sessions/:id/requirements/:rid/delete': {
    tags: ['Requirements'],
    summary: 'Delete a requirement (user only)',
    response: snapshot,
  },
  'POST /sessions/:id/requirements/:rid/proposals': {
    status: 201,
    tags: ['Requirements'],
    summary: 'Queue a change proposal',
    description: 'An `edit` proposal needs a `payload`. Answers 201.',
    body: proposalInputSchema,
    response: z.object({ proposal }),
  },
  'POST /sessions/:id/proposals/:pid/approve': {
    tags: ['Requirements'],
    summary: 'Approve a proposal and apply it',
    description: '404 when the session or proposal does not exist; 409 when the proposal was already resolved.',
    response: z.object({ ...snapshotShape, proposal }),
  },
  'POST /sessions/:id/proposals/:pid/reject': {
    tags: ['Requirements'],
    summary: 'Reject a proposal',
    description: '404 when the session or proposal does not exist; 409 when the proposal was already resolved.',
    response: z.object({ ...snapshotShape, proposal }),
  },

  // ── Inbox ──
  'GET /inbox': {
    tags: ['Inbox'],
    summary: 'Open inbox items (review requests, PR activity, Slack)',
    description: 'Up to 200 items not yet done, newest first.',
    response: z.array(inboxItem),
  },
  'POST /inbox/:id/done': {
    tags: ['Inbox'],
    summary: 'Mark an item done',
    response: ok.describe('`ok: false` when the item does not exist or was already done.'),
  },
  'POST /inbox/:id/read': {
    tags: ['Inbox'],
    summary: 'Mark an item read',
    response: ok.describe('`ok: false` when the item does not exist or was already read.'),
  },
  'POST /inbox/:id/link-session': {
    tags: ['Inbox'],
    summary: 'Link an item to a session',
    description: 'Records in the item\'s context that an agent session is working on it, and marks it read.',
    body: z.object({ sessionId: z.string().describe('The session handling the item.') }),
    response: ok.describe('`ok: false` when the item does not exist.'),
  },
  'POST /inbox/:id/decline-review': {
    tags: ['Inbox'],
    summary: 'Decline a review request (removes you as reviewer on GitHub)',
    response: ok,
  },
  'POST /inbox/refresh': {
    tags: ['Inbox'],
    summary: 'Poll GitHub for pull request activity now',
    response: ok,
  },
};
