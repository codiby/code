import { z } from 'zod';
import type { RouteDocs } from '../openapi';

// ── Shared shapes ───────────────────────────────────────────────────────────

const flag = z.enum(['1']);

/** session/checklist.ts `checklistToJSON`. */
const checklist = z.object({
  goal: z.string(),
  ticket: z.string().nullable(),
  steps: z.array(z.object({
    id: z.string(),
    title: z.string(),
    owner: z.enum(['agent', 'user']),
    status: z.enum(['todo', 'active', 'done', 'waiting', 'skipped']),
    signal: z.record(z.string(), z.unknown()).nullable().describe('What ticks the step on its own: `{ kind: "pr_opened" | "ci_passed" | "pr_approved" | "pr_merged" }` or `{ kind: "ticket_column", column }`.'),
    evidence: z.string().nullable().describe('Shown next to a done step, e.g. "CI green on a1b2c3".'),
    ask: z.string().nullable().describe('While waiting: what the user has to do.'),
    reason: z.string().nullable().describe('Why the step was added, skipped or reopened.'),
    added_by: z.enum(['template', 'agent', 'user']),
  })),
  handoff: z.object({
    did: z.string(),
    next_for_user: z.string().nullable(),
    at: z.number(),
    source: z.enum(['agent', 'auto']).describe('`auto` when the bridge wrote it because the agent ended a turn without one.'),
  }).nullable(),
  last_change: z.object({
    at: z.number(),
    by: z.enum(['agent', 'user']),
    summary: z.string(),
    can_undo: z.boolean(),
  }).nullable(),
  updated_at: z.number(),
});

/** session/sessions.ts `sessionToJSON`. */
const session = z.looseObject({
  id: z.string(),
  name: z.string(),
  cwd: z.string(),
  additional_directories: z.array(z.string()),
  created_at: z.number(),
  updated_at: z.number(),
  last_sent_at: z.number().describe('List order: the last message the user sent, or creation time.'),
  last_sent_text: z.string().nullable().describe('Start of that message; null until the next one on older sessions.'),
  status: z.enum(['open', 'archived']).describe('UI lifecycle: archived hides the tab.'),
  runtime_status: z.string().describe('Provider runtime: starting, ready, stopped…'),
  ready: z.boolean(),
  claude_session_id: z.string().nullable().describe("The provider's resume token (any provider, despite the name)."),
  ws_url: z.string().describe('Browser-preview WebSocket for this session.'),
  saved_commands: z.array(z.string()),
  model: z.string().nullable(),
  provider_default_model: z.string().nullable().describe("Claude only: the model Claude's settings.json picks for this cwd."),
  permission_mode: z.string(),
  effort: z.string().nullable(),
  provider: z.string(),
  disposable_ttl_ms: z.number().nullable().describe('Set on a throwaway session: it archives itself after this long idle.'),
  checklist: checklist.nullable(),
});

/** A session as `GET /sessions` lists it. */
const listedSession = session.extend({
  remoteId: z.null(),
  remoteColor: z.null(),
  remoteName: z.null(),
});

/** session/state.ts `ChatMessage`; only the common fields are spelled out. */
const chatMessage = z.looseObject({
  id: z.string(),
  role: z.enum(['user', 'assistant', 'system']),
  content: z.string(),
  timestamp: z.number(),
  seq: z.number().optional(),
  images: z.array(z.object({ media_type: z.string(), data: z.string() })).optional(),
  toolName: z.string().optional(),
  toolInput: z.unknown().optional(),
  isToolResult: z.boolean().optional(),
  toolUseId: z.string().optional(),
  parentToolUseId: z.string().nullable().optional(),
  agentId: z.string().nullable().optional(),
  isThinking: z.boolean().optional(),
  isError: z.boolean().optional(),
});

/** provider/types.ts `SubagentTask`. */
const subagentTask = z.object({
  taskId: z.string(),
  toolUseId: z.string().nullable(),
  taskType: z.string().describe('local_agent, local_workflow, local_bash…'),
  description: z.string(),
  subagentType: z.string().nullable(),
  workflowName: z.string().nullable(),
  prompt: z.string().nullable(),
  status: z.enum(['pending', 'running', 'paused', 'completed', 'failed', 'stopped', 'killed']),
  backgrounded: z.boolean(),
  spawnDepth: z.number().describe('1 = started by the main agent, 2 = by one of its sub-agents…'),
  startedAt: z.number(),
  endedAt: z.number().nullable(),
  totalTokens: z.number(),
  toolUses: z.number(),
  durationMs: z.number(),
  lastToolName: z.string().nullable(),
  progress: z.string().nullable(),
  summary: z.string().nullable(),
  error: z.string().nullable(),
});

/** session/workflow-agents.ts `WorkflowAgent`. */
const workflowAgent = z.object({
  agentId: z.string(),
  label: z.string(),
  phase: z.string().nullable(),
  status: z.enum(['running', 'completed', 'stopped']),
  startedAt: z.number().nullable(),
  endedAt: z.number().nullable(),
  toolUses: z.number(),
  outputTokens: z.number(),
  lastToolName: z.string().nullable(),
  lastText: z.string().nullable().describe('Its latest plain text, on one line.'),
  summary: z.string().nullable().describe('What it returned to the workflow, once done.'),
});

const autoGroupResult = z.object({
  groups: z.array(z.object({
    name: z.string(),
    groupId: z.string().nullable().describe('Null for a group a dry run would create.'),
    exists: z.boolean(),
    sessionIds: z.array(z.string()),
  })),
  moved: z.number().describe('Sessions placed (or that would be placed).'),
});

const notes = z.object({
  sessionId: z.string(),
  content: z.string(),
  revision: z.number().int(),
  updatedAt: z.number(),
});

const ok = z.object({ ok: z.boolean() });

const sendResult = z.object({ ok: z.boolean(), error: z.string().optional() });

/** Docs with zod schemas for this domain's routes; they override api/route-docs.ts. */
export const sessionsDocs: RouteDocs = {
  // ── Listing and search ────────────────────────────────────────────────────
  'GET /sessions': {
    tags: ['Sessions'],
    summary: 'List all sessions on this bridge',
    description: 'Local sessions only; remote sessions are fetched by the client from each remote bridge directly. The `remote*` fields are always null here.',
    query: z.object({ status: z.string().optional().describe('Only sessions with this status (`open` or `archived`); every session when omitted.') }),
    response: z.array(listedSession),
  },
  'GET /sessions/search': {
    tags: ['Sessions'],
    summary: 'Search session transcripts',
    description: 'Case-insensitive fixed-string search over user and assistant text (ripgrep), most recently updated sessions first; at most 100 sessions and 3 matches each. A query shorter than 2 characters returns no results.',
    query: z.object({
      q: z.string().optional().describe('Text to find.'),
      status: z.string().optional().describe('Only sessions with this status (`open` or `archived`); every session when omitted.'),
    }),
    response: z.object({
      results: z.array(z.object({
        sessionId: z.string(),
        matches: z.array(z.object({
          role: z.string(),
          snippet: z.string(),
          seq: z.number().nullable(),
        })),
      })),
      truncated: z.boolean().optional().describe('The search timed out; results are partial.'),
    }),
  },
  'GET /mobile/home': {
    tags: ['Mobile'],
    summary: 'Snapshot for the mobile Home screen (gzip, ETag)',
    description: 'Sessions and preferences trimmed to what the phone reads. Gzipped when `Accept-Encoding` allows it; a matching `If-None-Match` answers 304 with no body.',
    query: z.object({ sessions: z.string().optional().describe('`open` leaves archived sessions out, `archived` brings only those; every session when omitted.') }),
    response: z.object({
      archivedCount: z.number().describe('How many archived sessions there are, whether listed or not.'),
      sessions: z.array(z.object({
        id: z.string(),
        name: z.string(),
        cwd: z.string(),
        updated_at: z.number(),
        last_sent_at: z.number().describe('When the user last sent a message: the list order.'),
        last_sent_text: z.string().nullable().describe('Start of that message.'),
        status: z.string(),
        runtime_status: z.string(),
        provider: z.string(),
        model: z.string().nullable(),
        provider_default_model: z.string().nullable(),
        permission_mode: z.string(),
        disposable_ttl_ms: z.number().nullable().describe('Set on a temporary chat.'),
      })),
      hostId: z.string().nullable(),
      preferences: z.object({
        projects: z.record(z.string(), z.object({
          name: z.string(),
          color: z.unknown(),
          updatedAt: z.unknown(),
          folders: z.array(z.object({ path: z.unknown(), hostId: z.unknown() })),
        })),
        tabGroups: z.record(z.string(), z.object({ name: z.unknown(), color: z.unknown(), parentId: z.unknown() })),
        tabGroupMap: z.record(z.string(), z.unknown()).describe('Session id → tab group id.'),
        pinnedSessionIds: z.array(z.unknown()),
        pinnedGroupIds: z.array(z.unknown()).optional().describe('Absent when never saved.'),
      }),
    }),
  },
  'GET /sessions/auto-group': {
    tags: ['Sessions'],
    summary: 'Preview grouping loose sessions into tab groups',
    description: 'Dry run over local sessions that are open and in no group; nothing changes.',
    response: autoGroupResult,
  },
  'POST /sessions/auto-group': {
    tags: ['Sessions'],
    summary: 'Group loose sessions into tab groups',
    description: 'No body applies the plan to local sessions only.',
    body: z.object({
      dryRun: z.boolean().optional().describe('Only `true` skips applying the plan.'),
      remote: z.array(z.object({ id: z.string(), cwd: z.string() })).optional()
        .describe('Loose sessions from remote bridges to group too; entries without string `id` and `cwd` are skipped.'),
    }),
    response: autoGroupResult,
  },

  // ── Lifecycle ─────────────────────────────────────────────────────────────
  'POST /sessions': {
    tags: ['Sessions'],
    summary: 'Create a session',
    description: '`?focus=1` tells clients to switch to the new tab. Empty strings and nulls fall back to the defaults. Answers 503 when the provider cannot start.',
    query: z.object({
      focus: flag.optional().describe('`1` broadcasts a focus event for the new session.'),
    }),
    body: z.object({
      cwd: z.string().optional().describe('Working directory (defaults to the bridge cwd; ignored for disposables, which run in $HOME).'),
      name: z.string().optional().describe('Empty picks "Session N".'),
      model: z.string().nullable().optional().describe("Null or absent: the provider's default."),
      permissionMode: z.string().optional().describe('default | acceptEdits | plan | bypassPermissions (defaults to the host default).'),
      effort: z.string().nullable().optional(),
      provider: z.string().optional().describe('claude | codex | opencode | antigravity…'),
      group_cwd: z.string().nullable().optional().describe('Worktree spawn hint: group by this folder instead of `cwd`.'),
      group_id: z.string().nullable().optional().describe('Tab group to file the session in; skips the automatic grouping rules.'),
      ungrouped: z.boolean().nullable().optional().describe('`true` leaves the session loose.'),
      defer_start: z.boolean().nullable().optional().describe('`true` records the session and starts its provider with the first message.'),
      disposable_ttl_ms: z.number().nullable().optional().describe('Throwaway session: archived after this long idle. Only the allowed TTLs are honoured.'),
    }),
    response: session.extend({
      group_cwd: z.string().optional(),
      group_id: z.string().optional(),
      ungrouped: z.literal(true).optional(),
    }),
  },
  'POST /sessions/:id/update': {
    tags: ['Sessions'],
    summary: 'Rename / update a session',
    description: 'Partial update — only the supplied fields change. `status` is the reversible UI lifecycle: `archived` hides the tab (nothing is deleted), `open` restores it. Use DELETE for the irreversible path. Also reachable over MCP as `ui_update_session` / `ui_archive_session` / `ui_unarchive_session`.',
    body: z.object({
      name: z.string().optional().describe('New session name; empty is ignored.'),
      status: z.enum(['open', 'archived']).optional().describe('UI lifecycle: archived hides the tab (reversible).'),
      permissionMode: z.string().optional().describe('default | acceptEdits | plan | bypassPermissions'),
      disposable: z.boolean().optional().describe('`false` keeps a disposable session (it becomes a regular one); `true` is ignored.'),
    }),
    response: session,
  },
  'POST /sessions/:id/delete': {
    tags: ['Sessions'],
    summary: 'Delete a session permanently',
    description: 'Irreversible — drops the session record, stops its provider, and purges its stored resources. To merely hide a tab, PATCH `status: "archived"` instead. `?purge=1` also deletes on-disk history + UI state (conversation unrecoverable). `?worktree=1` removes the git worktree when cwd looks like one (uncommitted work is lost). The main session cannot be deleted (403). Also reachable over MCP as `ui_delete_session`.',
    query: z.object({
      purge: flag.optional().describe('`1` also deletes the chat history, notes and board placement on disk.'),
      worktree: flag.optional().describe('`1` also removes the git worktree the session runs in.'),
    }),
    response: z.object({
      ok: z.literal(true),
      purged: z.boolean(),
      worktree: z.object({ removed: z.boolean(), method: z.enum(['git', 'fs', 'none']) }).optional(),
      history: z.boolean().optional().describe('With `purge=1`: whether the on-disk data was deleted.'),
    }),
  },
  'POST /sessions/:id/branch': {
    tags: ['Sessions'],
    summary: 'Fork a session into a new one with the same history',
    description: 'Same folder, provider and settings, and a copy of the transcript. Its provider stays stopped until the first message, which forks the source conversation.',
    response: session,
  },
  'POST /sessions/:id/resume': {
    tags: ['Sessions'],
    summary: 'Resume a stopped session',
    description: '409 when the provider is already running.',
    response: session,
  },
  'POST /sessions/:id/stop': {
    tags: ['Sessions'],
    summary: 'Stop the underlying provider process',
    description: 'Also kills the session\'s tracked terminal processes, LSP servers and file watcher.',
    response: z.object({ ok: z.literal(true) }),
  },
  'POST /sessions/:id/restart': {
    tags: ['Sessions'],
    summary: 'Restart provider preserving history',
    description: 'Resumes the provider conversation and carries queued messages over. Also forgets the cached Codex/OpenCode model catalogs.',
    response: session,
  },
  'POST /sessions/:id/switch-provider': {
    tags: ['Sessions'],
    summary: 'Move a session to another provider, keeping its history',
    description: 'The new runtime starts fresh (model, effort and resume token reset) and gets the transcript in its system prompt. 400 for an unknown provider.',
    body: z.object({ provider: z.string().describe('claude, codex, opencode, antigravity…') }),
    response: session,
  },
  'POST /sessions/:id/clear': {
    tags: ['Sessions'],
    summary: 'Clear the conversation',
    description: 'Keeps the session id and name, drops the chat history and sub-agent tasks, and resets the provider resume token.',
    response: z.object({ ok: z.literal(true), id: z.string() }),
  },

  // ── Messages ──────────────────────────────────────────────────────────────
  'GET /sessions/:id/messages': {
    tags: ['Sessions'],
    summary: 'Message history, paginated by sequence number',
    description: 'Sub-agent text is left out (see the task routes). With `after_seq`, `gap: true` means more arrived than `limit`: replace instead of appending.',
    query: z.object({
      before_seq: z.coerce.number().describe('Return messages before this sequence number (required; Number.MAX_SAFE_INTEGER for the latest page).'),
      after_seq: z.coerce.number().optional().describe('Return only messages after this sequence number (and before `before_seq`).'),
      limit: z.coerce.number().optional().describe('Page size, clamped to 1–500 (default 200).'),
    }),
    response: z.object({
      messages: z.array(chatMessage),
      hasMore: z.boolean().describe('Older messages exist before this page.'),
      gap: z.boolean().optional().describe('With `after_seq` only.'),
      afterSeq: z.number().optional().describe('With `after_seq` only: echoed back.'),
    }),
  },
  'POST /sessions/:id/messages': {
    tags: ['Sessions'],
    summary: 'Send a user message (HTTP equivalent of the `send_message` WS event)',
    description: 'Interrupts the running turn (barge-in). Needs `text` or at least one image (400 otherwise). The message origin comes from the `X-Codiby-Client`, `X-Codiby-Device` and `X-Codiby-Network` headers. Answers 200 with `ok: false` when the session is missing or the provider fails to start.',
    body: z.object({
      text: z.string().optional(),
      images: z.array(z.object({
        media_type: z.string(),
        data: z.string().describe('base64'),
      })).optional(),
    }),
    response: sendResult,
  },
  'GET /sessions/:id/suggestions': {
    tags: ['Sessions'],
    summary: 'Suggested replies to the last assistant message',
    description: 'Up to three one-tap replies for the mobile client, generated on demand. A failure answers `[]`, not an error.',
    response: z.object({
      suggestions: z.array(z.object({
        kind: z.enum(['continuar', 'cuestionar', 'redirigir']),
        text: z.string(),
      })),
    }),
  },
  'GET /sessions/:id/tasks/:taskId/messages': {
    tags: ['Sessions'],
    summary: 'Messages of one task (sub-agent run) in a session',
    query: z.object({
      tool_use_id: z.string().optional().describe('The Agent tool_use that started it; used only when the task is no longer known.'),
    }),
    response: z.object({
      task: subagentTask.nullable(),
      messages: z.array(chatMessage),
    }),
  },
  'GET /sessions/:id/tasks/:taskId/agents': {
    tags: ['Sessions'],
    summary: 'Agents started by a workflow task',
    description: '`found: false` while the Workflow tool has not said where its transcripts live yet.',
    response: z.object({
      found: z.boolean(),
      agents: z.array(workflowAgent),
    }),
  },
  'GET /sessions/:id/tasks/:taskId/agents/:agentId/messages': {
    tags: ['Sessions'],
    summary: 'One workflow agent\'s conversation',
    description: 'At most the newest 2000 messages. `gap: true` means `after_seq` was older than what is kept: replace instead of appending.',
    query: z.object({
      after_seq: z.coerce.number().optional().describe('Return only messages after this sequence number.'),
    }),
    response: z.object({
      agent: workflowAgent.nullable(),
      prompt: z.string().nullable().describe('The brief the workflow gave the agent.'),
      messages: z.array(chatMessage),
      total: z.number().describe('Messages in the whole transcript; `seq` runs 1…total.'),
      truncated: z.boolean(),
      gap: z.boolean(),
    }),
  },

  // ── Notes, checklist, saved commands ──────────────────────────────────────
  'GET /sessions/:id/notes': {
    tags: ['Sessions'],
    summary: 'Read persistent notes for a session',
    description: 'Revision 0 and empty content when none were saved.',
    response: notes,
  },
  'POST /sessions/:id/notes/update': {
    tags: ['Sessions'],
    summary: 'Save notes using their last-read revision',
    description: '409 when the notes changed since `revision`; 400 for invalid content or revision.',
    body: z.object({
      content: z.string().max(100_000),
      revision: z.number().int().min(0).describe('The revision last read; the saved notes get revision + 1.'),
    }),
    response: notes,
  },
  'GET /sessions/:id/checklist': {
    tags: ['Sessions'],
    summary: 'A session\'s checklist',
    response: z.object({ checklist: checklist.nullable() }),
  },
  'POST /sessions/:id/checklist/edit': {
    tags: ['Sessions'],
    summary: 'Edit a session\'s checklist from the UI',
    description: 'Tick/untick a step, add one (title cut to 80 characters), or undo the agent\'s last change. The agent hears about it at the start of its next turn. 404 when the session has no checklist; 400 with `ok: false` for a refused edit.',
    body: z.discriminatedUnion('op', [
      z.object({ op: z.literal('toggle'), step: z.string().describe('Step id.') }),
      z.object({ op: z.literal('add'), title: z.string() }),
      z.object({ op: z.literal('undo') }),
    ]),
    response: z.object({ ok: z.literal(true), checklist: checklist.nullable() }),
  },
  'GET /sessions/:id/notebook': {
    tags: ['Sessions'],
    summary: 'A session\'s notebook',
    description: 'The whole notebook as one Yjs update (merge it into an empty Y.Doc to open the tab), the same content as plain blocks, and whether the agent has an edit to undo. Later changes arrive as `notebook_update` frames on the session WebSocket.',
    response: z.object({
      update: z.string().describe('Base64 Yjs update with the whole document.'),
      blocks: z.array(z.record(z.string(), z.unknown())).describe('notebook/doc.ts `readBlocks`: rich text as inline markdown.'),
      canUndoAgent: z.boolean(),
      repoUrl: z.string().nullable().describe('The session folder\'s GitHub page, where a bare "#612" points.'),
    }),
  },
  'POST /sessions/:id/notebook/update': {
    tags: ['Sessions'],
    summary: 'Send the user\'s notebook edits',
    description: 'Merges a Yjs update made by the app and relays it to the session\'s other viewers. The agent hears which blocks changed at the start of its next turn. 400 for a body without an update or one Yjs cannot read.',
    body: z.object({
      update: z.string().describe('Base64 Yjs update.'),
      client: z.string().max(64).optional().describe('Who sent it; echoed as `client:<id>` in the frame\'s origin so the sender can skip its own change.'),
    }),
    response: z.object({ ok: z.literal(true) }),
  },
  'POST /sessions/:id/notebook/undo-agent': {
    tags: ['Sessions'],
    summary: 'Undo the agent\'s last notebook edit',
    description: 'Reverts the agent\'s most recent notebook_edit call and leaves the user\'s own edits in place. `undone` is false when there was nothing to undo.',
    response: z.object({ ok: z.literal(true), undone: z.boolean(), canUndoAgent: z.boolean() }),
  },
  'POST /sessions/:id/commands/update': {
    tags: ['Sessions'],
    summary: 'Persist a session\'s saved command list',
    body: z.object({
      commands: z.array(z.string()).optional().describe('Replaces the list; absent clears it.'),
    }),
    response: ok,
  },

  // ── Interrupted turns ─────────────────────────────────────────────────────
  'GET /interrupted-sessions': {
    tags: ['Sessions'],
    summary: 'Sessions whose turn a restart cut off',
    response: z.array(z.object({
      id: z.string(),
      name: z.string(),
      cwd: z.string(),
      interruptedAt: z.number(),
    })),
  },
  'POST /interrupted-sessions/resume': {
    tags: ['Sessions'],
    summary: 'Resume interrupted sessions',
    description: 'Sends each one a "continue" message. Ids that are not on the interrupted list are ignored.',
    body: z.object({ ids: z.array(z.string()).optional() }),
    response: z.array(sendResult.extend({ id: z.string() })),
  },
  'POST /interrupted-sessions/dismiss': {
    tags: ['Sessions'],
    summary: 'Dismiss interrupted sessions (all when `ids` is omitted)',
    body: z.object({ ids: z.array(z.string()).optional() }),
    response: ok,
  },

  // ── Codex import ──────────────────────────────────────────────────────────
  'GET /codex/threads': {
    tags: ['Sessions'],
    summary: 'Codex CLI threads that can be imported',
    description: 'Newest first.',
    query: z.object({
      limit: z.coerce.number().optional().describe('At most this many (default 50, max 200).'),
    }),
    response: z.array(z.object({
      id: z.string(),
      name: z.string(),
      cwd: z.string(),
      originator: z.string().describe('Who started it: `codex-tui` for the terminal, `codiby_code` for this app.'),
      createdAt: z.number(),
      updatedAt: z.number(),
      sessionId: z.string().nullable().describe('App session already holding this thread.'),
    })),
  },
  'POST /codex/threads/:id/import': {
    tags: ['Sessions'],
    summary: 'Import a Codex CLI thread as a session',
    description: 'Creates the session, or appends the turns that are new to the one already holding the thread. 404 when the thread is not found.',
    response: z.object({
      session,
      added: z.number().describe('Messages added.'),
      created: z.boolean().describe('A new session was created.'),
    }),
  },

  // ── Misc ──────────────────────────────────────────────────────────────────
  'POST /stats/overview': {
    tags: ['System'],
    summary: 'Usage statistics for a set of sessions',
    description: 'Only local sessions count. 400 when the body is not JSON.',
    body: z.object({
      sessionIds: z.array(z.string()).optional().describe('The scope; non-string entries are skipped.'),
      days: z.number().optional().describe('Window length, clamped to 1–90 (default 7).'),
    }),
    response: z.object({
      days: z.array(z.string()).describe('Day keys, oldest first.'),
      tokensByProvider: z.record(z.string(), z.array(z.number())).describe('Tokens per day, per provider.'),
      spend: z.object({ total: z.number(), previous: z.number(), daily: z.array(z.number()) }),
      sessions: z.object({ active: z.number(), previous: z.number(), daily: z.array(z.number()) }),
      lines: z.object({ additions: z.number(), deletions: z.number(), daily: z.array(z.number()) }).nullable(),
      prs: z.object({ merged: z.number(), opened: z.number(), daily: z.array(z.number()) }).nullable(),
      perSession: z.record(z.string(), z.object({
        branch: z.string().nullable(),
        additions: z.number(),
        deletions: z.number(),
      })).describe("Branch and uncommitted +/- for each session's folder."),
    }),
  },
  'POST /logs': {
    tags: ['Health'],
    summary: 'Append a line to the bridge log from the UI',
    body: z.object({ msg: z.string().optional() }),
    response: z.object({ ok: z.literal(true) }),
  },
  'GET /sessions/:id/debug': {
    tags: ['Debug'],
    summary: 'Diagnostic snapshot of a session\'s runtime state',
    response: z.object({
      id: z.string(),
      status: z.string(),
      runtimeStatus: z.string(),
      ready: z.boolean(),
      provider: z.string().optional(),
      hasProviderSession: z.boolean(),
      browserWsCount: z.number(),
      frontendClientsCount: z.number(),
      subscribedCount: z.number().describe('Frontend clients subscribed to this session.'),
    }),
  },
};
