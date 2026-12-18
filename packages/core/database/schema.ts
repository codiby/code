import { index, integer, real, sqliteTable, text, uniqueIndex } from 'drizzle-orm/sqlite-core';

export const sessionNotes = sqliteTable('session_notes', {
  sessionId: text('session_id').primaryKey(),
  content: text('content').notNull(),
  revision: integer('revision').notNull(),
  updatedAt: integer('updated_at').notNull(),
});

export const automations = sqliteTable('automations', {
  id: text('id').primaryKey(),
  name: text('name').notNull(),
  description: text('description'),
  /** How the automation fires: 'cron' (the scheduler) or 'webhook' (an HTTP call). */
  triggerType: text('trigger_type').notNull().default('cron'),
  /** Null for webhook automations, which have no schedule of their own. */
  cronExpression: text('cron_expression'),
  timezone: text('timezone').notNull(),
  enabled: integer('enabled', { mode: 'boolean' }).notNull().default(true),
  prompt: text('prompt').notNull(),
  cwd: text('cwd').notNull(),
  provider: text('provider').notNull(),
  model: text('model'),
  permissionMode: text('permission_mode').notNull(),
  effort: text('effort'),
  concurrencyPolicy: text('concurrency_policy').notNull().default('skip'),
  maxRuntimeMs: integer('max_runtime_ms'),
  nextRunAt: integer('next_run_at'),
  /** Run inside this existing session (e.g. the agent's) instead of a new one. */
  targetSessionId: text('target_session_id'),
  /** One-shot automations (`trigger_type = 'once'`): when to fire. */
  runAt: integer('run_at'),
  createdAt: integer('created_at').notNull(),
  updatedAt: integer('updated_at').notNull(),
  deletedAt: integer('deleted_at'),
}, (table) => [index('automations_enabled_next_run_idx').on(table.enabled, table.nextRunAt)]);

export const automationRuns = sqliteTable('automation_runs', {
  id: text('id').primaryKey(),
  automationId: text('automation_id').notNull(),
  automationName: text('automation_name').notNull(),
  sessionId: text('session_id'),
  trigger: text('trigger').notNull(),
  scheduledFor: integer('scheduled_for'),
  status: text('status').notNull(),
  startedAt: integer('started_at'),
  finishedAt: integer('finished_at'),
  durationMs: integer('duration_ms'),
  resultText: text('result_text'),
  error: text('error'),
  stopReason: text('stop_reason'),
  costUsd: real('cost_usd'),
  inputTokens: integer('input_tokens'),
  outputTokens: integer('output_tokens'),
  createdAt: integer('created_at').notNull(),
}, (table) => [
  index('automation_runs_automation_created_idx').on(table.automationId, table.createdAt),
  index('automation_runs_session_idx').on(table.sessionId),
  uniqueIndex('automation_runs_scheduled_once_idx').on(table.automationId, table.scheduledFor),
]);

// ---------------------------------------------------------------------------
// Session requirements — the verifiable acceptance criteria of a session.
// The agent declares them, the server verifies them, the user approves them.
// ---------------------------------------------------------------------------

/** One-line, user-readable description of what the session is trying to build. */
export const sessionTargets = sqliteTable('session_targets', {
  sessionId: text('session_id').primaryKey(),
  target: text('target').notNull(),
  updatedAt: integer('updated_at').notNull(),
});

/**
 * A single requirement. Two verification kinds:
 *   - `command` — shell command; exit 0 means it passes.
 *   - `visual`  — screenshot + prompt, graded by a separate one-shot judge.
 *
 * `signature` covers the *definition* (title, check, state, position) chained
 * through `prevHash`; `resultSignature` covers the *outcome* fields the runner
 * writes. Both are HMACs keyed by a file the session can't read, so editing
 * the sqlite file by hand is detectable — see requirements/signing.ts.
 */
export const sessionRequirements = sqliteTable('session_requirements', {
  id: text('id').primaryKey(),
  sessionId: text('session_id').notNull(),
  position: integer('position').notNull(),
  title: text('title').notNull(),
  kind: text('kind').notNull(),
  // kind = 'command'
  command: text('command'),
  timeoutMs: integer('timeout_ms'),
  // kind = 'visual'
  judgePrompt: text('judge_prompt'),
  imagePath: text('image_path'),
  captureBrowser: text('capture_browser'),
  captureUrl: text('capture_url'),
  // lifecycle
  state: text('state').notNull().default('draft'),
  status: text('status').notNull().default('pending'),
  waiverReason: text('waiver_reason'),
  // last run
  lastExitCode: integer('last_exit_code'),
  lastOutput: text('last_output'),
  lastVerdict: text('last_verdict'),
  lastImagePath: text('last_image_path'),
  lastRunAt: integer('last_run_at'),
  // tamper detection
  prevHash: text('prev_hash'),
  signature: text('signature').notNull(),
  resultSignature: text('result_signature'),
  createdAt: integer('created_at').notNull(),
  updatedAt: integer('updated_at').notNull(),
}, (table) => [
  index('session_requirements_session_idx').on(table.sessionId, table.position),
]);

/**
 * A change the agent wants but cannot make itself (edit/delete/waive on a
 * locked requirement). Sits here until the user approves or rejects it.
 */
export const requirementProposals = sqliteTable('requirement_proposals', {
  id: text('id').primaryKey(),
  sessionId: text('session_id').notNull(),
  requirementId: text('requirement_id').notNull(),
  action: text('action').notNull(),
  payload: text('payload'),
  reason: text('reason').notNull(),
  status: text('status').notNull().default('pending'),
  createdAt: integer('created_at').notNull(),
  resolvedAt: integer('resolved_at'),
}, (table) => [
  index('requirement_proposals_session_idx').on(table.sessionId, table.status),
]);

/** Append-only audit trail. Never updated, never deleted. */
export const requirementEvents = sqliteTable('requirement_events', {
  id: text('id').primaryKey(),
  sessionId: text('session_id').notNull(),
  requirementId: text('requirement_id'),
  event: text('event').notNull(),
  actor: text('actor').notNull(),
  detail: text('detail'),
  createdAt: integer('created_at').notNull(),
}, (table) => [
  index('requirement_events_session_idx').on(table.sessionId, table.createdAt),
]);

// ---------------------------------------------------------------------------
// Boards — Jira-style boards whose cards are sessions. Each board defines its
// own statuses (columns) and, in `strict` mode, which moves between them are
// allowed. A session sits on at most one board at a time.
// ---------------------------------------------------------------------------

export const boards = sqliteTable('boards', {
  id: text('id').primaryKey(),
  name: text('name').notNull(),
  description: text('description'),
  /** 'free' — any move is allowed; 'strict' — only moves in board_transitions. */
  workflowMode: text('workflow_mode').notNull().default('free'),
  createdAt: integer('created_at').notNull(),
  updatedAt: integer('updated_at').notNull(),
  deletedAt: integer('deleted_at'),
});

/**
 * A column. `category` is what the rest of the app reads ("is this done?"),
 * so each board can name its statuses freely. Exactly one per board is
 * `isInitial` — where sessions land when they join the board.
 */
export const boardStatuses = sqliteTable('board_statuses', {
  id: text('id').primaryKey(),
  boardId: text('board_id').notNull().references(() => boards.id, { onDelete: 'cascade' }),
  name: text('name').notNull(),
  color: text('color').notNull(),
  category: text('category').notNull(),
  position: integer('position').notNull(),
  isInitial: integer('is_initial', { mode: 'boolean' }).notNull().default(false),
  /** Soft limit: exceeding it is reported, never blocked. */
  wipLimit: integer('wip_limit'),
  createdAt: integer('created_at').notNull(),
  updatedAt: integer('updated_at').notNull(),
}, (table) => [
  uniqueIndex('board_statuses_board_name_idx').on(table.boardId, table.name),
  index('board_statuses_board_position_idx').on(table.boardId, table.position),
]);

/** An allowed move in a `strict` board. A null `fromStatusId` means "from any status". */
export const boardTransitions = sqliteTable('board_transitions', {
  id: text('id').primaryKey(),
  boardId: text('board_id').notNull().references(() => boards.id, { onDelete: 'cascade' }),
  fromStatusId: text('from_status_id').references(() => boardStatuses.id, { onDelete: 'cascade' }),
  toStatusId: text('to_status_id').notNull().references(() => boardStatuses.id, { onDelete: 'cascade' }),
  name: text('name'),
  createdAt: integer('created_at').notNull(),
}, (table) => [
  uniqueIndex('board_transitions_move_idx').on(table.boardId, table.fromStatusId, table.toStatusId),
]);

/**
 * Where a session sits. `sessionId` is the primary key, which is what keeps a
 * session on a single board. No FK to sessions: they live on disk, not here.
 * `position` is fractional so a drag rewrites one row, not the whole column.
 */
export const boardSessions = sqliteTable('board_sessions', {
  sessionId: text('session_id').primaryKey(),
  boardId: text('board_id').notNull().references(() => boards.id, { onDelete: 'cascade' }),
  statusId: text('status_id').notNull().references(() => boardStatuses.id),
  position: real('position').notNull(),
  addedAt: integer('added_at').notNull(),
  updatedAt: integer('updated_at').notNull(),
}, (table) => [
  index('board_sessions_board_status_idx').on(table.boardId, table.statusId, table.position),
]);

/** Append-only move history. No FKs, so it outlives deleted statuses and boards. */
export const boardSessionEvents = sqliteTable('board_session_events', {
  id: text('id').primaryKey(),
  boardId: text('board_id').notNull(),
  sessionId: text('session_id').notNull(),
  fromStatusId: text('from_status_id'),
  toStatusId: text('to_status_id'),
  actor: text('actor').notNull(),
  createdAt: integer('created_at').notNull(),
}, (table) => [
  index('board_session_events_session_idx').on(table.sessionId, table.createdAt),
]);

export type AutomationRecord = typeof automations.$inferSelect;
export type AutomationRunRecord = typeof automationRuns.$inferSelect;
export type SessionTargetRecord = typeof sessionTargets.$inferSelect;
export type RequirementRecord = typeof sessionRequirements.$inferSelect;
export type RequirementProposalRecord = typeof requirementProposals.$inferSelect;
export type RequirementEventRecord = typeof requirementEvents.$inferSelect;
export type BoardRecord = typeof boards.$inferSelect;
export type BoardStatusRecord = typeof boardStatuses.$inferSelect;
export type BoardTransitionRecord = typeof boardTransitions.$inferSelect;
export type BoardSessionRecord = typeof boardSessions.$inferSelect;
export type BoardSessionEventRecord = typeof boardSessionEvents.$inferSelect;

// ---------------------------------------------------------------------------
// Inbox — things outside a session that wait on the user (Slack mentions and
// DMs, pull requests). Session items are derived live in the frontend and
// never stored here. `id` is the source's own key (e.g. `slack:<ch>:<ts>`), so
// a backfill that sees an item the realtime feed already delivered is a no-op.
// ---------------------------------------------------------------------------

export const inboxItems = sqliteTable('inbox_items', {
  id: text('id').primaryKey(),
  /** 'slack' | 'pr' */
  source: text('source').notNull(),
  /** slack: 'mention' | 'dm' | 'thread_reply' — pr: 'review_requested' | 'checks_failing' */
  kind: text('kind').notNull(),
  title: text('title').notNull(),
  body: text('body').notNull().default(''),
  /** Source-specific fields (channel, thread ts, author, repo…), JSON. */
  context: text('context').notNull().default('{}'),
  url: text('url'),
  /** When it happened at the source. */
  occurredAt: integer('occurred_at').notNull(),
  createdAt: integer('created_at').notNull(),
  readAt: integer('read_at'),
  doneAt: integer('done_at'),
}, (table) => [
  index('inbox_items_open_idx').on(table.doneAt, table.occurredAt),
]);

export type InboxItemRecord = typeof inboxItems.$inferSelect;

// ---------------------------------------------------------------------------
// Codiby Agent (packages/core/agent). Raw DDL + migrations in database/index.ts.
// ---------------------------------------------------------------------------

/** Every message the agent's channels received or sent. */
export const agentMessages = sqliteTable('agent_messages', {
  id: text('id').primaryKey(),
  /** 'in' | 'out' */
  direction: text('direction').notNull(),
  channelId: text('channel_id').notNull(),
  channelType: text('channel_type').notNull(),
  /** Channel-native address (chat id, JID…). */
  peer: text('peer').notNull(),
  peerName: text('peer_name'),
  /** Inbound: sender verified as the owner. Outbound: sent to the owner. */
  trusted: integer('trusted', { mode: 'boolean' }).notNull().default(false),
  /** 'text' | 'file' | 'approval' | 'voice' */
  kind: text('kind').notNull().default('text'),
  text: text('text').notNull().default(''),
  /** JSON array of { kind, mime, path?, name? } — never inline payloads. */
  media: text('media').notNull().default('[]'),
  externalId: text('external_id'),
  /** in: 'received' | 'delivered' | 'consumed' · out: 'queued' | 'sent' | 'failed' */
  status: text('status').notNull(),
  attempts: integer('attempts').notNull().default(0),
  error: text('error'),
  createdAt: integer('created_at').notNull(),
  updatedAt: integer('updated_at').notNull(),
  /** Untrusted inbound: when the owner (or the agent, on request) looked at it. */
  handledAt: integer('handled_at'),
}, (table) => [
  index('agent_messages_created_idx').on(table.createdAt),
  index('agent_messages_peer_idx').on(table.channelId, table.peer, table.createdAt),
]);

/** Each tool call the agent made and how it was decided. */
export const agentActivity = sqliteTable('agent_activity', {
  id: text('id').primaryKey(),
  sessionId: text('session_id').notNull(),
  requestId: text('request_id'),
  toolName: text('tool_name').notNull(),
  /** read | write | shell | network | send_external | mail | calendar | purchase | credentials | destructive | interaction | other */
  category: text('category').notNull(),
  summary: text('summary').notNull().default(''),
  /** Truncated JSON of the tool input. */
  input: text('input').notNull().default('{}'),
  /** auto_allowed | asked | approved | denied | blocked | expired */
  decision: text('decision').notNull(),
  decidedVia: text('decided_via'),
  ruleId: text('rule_id'),
  reason: text('reason'),
  createdAt: integer('created_at').notNull(),
  decidedAt: integer('decided_at'),
}, (table) => [
  index('agent_activity_created_idx').on(table.createdAt),
  index('agent_activity_request_idx').on(table.requestId),
]);

/** Policy rules: allow / ask / deny by tool glob, input pattern or category. */
export const agentRules = sqliteTable('agent_rules', {
  id: text('id').primaryKey(),
  /** Lower wins. Defaults sit at 1000+, user rules at 100. */
  priority: integer('priority').notNull().default(100),
  toolGlob: text('tool_glob').notNull().default('*'),
  /** Regex tested against the tool's summarised input (command, path, recipient…). */
  pattern: text('pattern'),
  category: text('category'),
  /** 'allow' | 'ask' | 'deny' */
  action: text('action').notNull(),
  note: text('note'),
  /** 'default' | 'user' | 'always_allow' */
  source: text('source').notNull().default('user'),
  enabled: integer('enabled', { mode: 'boolean' }).notNull().default(true),
  createdAt: integer('created_at').notNull(),
  updatedAt: integer('updated_at').notNull(),
});

/** Long-term memory. Full-text search lives in the `agent_memory_fts` FTS5 table. */
export const agentMemory = sqliteTable('agent_memory', {
  id: text('id').primaryKey(),
  /** profile | preference | person | fact | note | task */
  kind: text('kind').notNull(),
  content: text('content').notNull(),
  /** Space-separated tags. */
  tags: text('tags').notNull().default(''),
  source: text('source'),
  pinned: integer('pinned', { mode: 'boolean' }).notNull().default(false),
  createdAt: integer('created_at').notNull(),
  updatedAt: integer('updated_at').notNull(),
  lastUsedAt: integer('last_used_at'),
  deletedAt: integer('deleted_at'),
});

/** People the owner talks about, with their handle on each channel. */
export const agentPeople = sqliteTable('agent_people', {
  id: text('id').primaryKey(),
  name: text('name').notNull(),
  /** Comma-separated nicknames ("esposita, Ana"). */
  aliases: text('aliases').notNull().default(''),
  relation: text('relation'),
  /** JSON: { whatsapp?: string[], telegram?: string[], email?: string[], phone?: string[] } */
  handles: text('handles').notNull().default('{}'),
  notes: text('notes').notNull().default(''),
  createdAt: integer('created_at').notNull(),
  updatedAt: integer('updated_at').notNull(),
  deletedAt: integer('deleted_at'),
});

/** Push targets (FCM registration tokens). */
export const agentDevices = sqliteTable('agent_devices', {
  id: text('id').primaryKey(),
  /** 'android' | 'ios' */
  platform: text('platform').notNull(),
  token: text('token').notNull(),
  name: text('name'),
  appVersion: text('app_version'),
  createdAt: integer('created_at').notNull(),
  lastSeenAt: integer('last_seen_at').notNull(),
  disabledAt: integer('disabled_at'),
  lastError: text('last_error'),
}, (table) => [
  uniqueIndex('agent_devices_token_idx').on(table.token),
]);

// ---------------------------------------------------------------------------
// Hub (CODIBY_ROLE=hub, docs/hub.md). Empty on a host.
// ---------------------------------------------------------------------------

/** Bridges enrolled with this hub. */
export const hubHosts = sqliteTable('hub_hosts', {
  id: text('id').primaryKey(),
  name: text('name').notNull(),
  /** Ed25519 raw public key, base64url: what the link's challenge is checked against. */
  publicKey: text('public_key').notNull(),
  /** JSON `HostPermissions`, as the host last reported them. */
  permissions: text('permissions').notNull(),
  version: text('version'),
  protocolVersion: integer('protocol_version'),
  /** JSON list of the agents the host offers. */
  providers: text('providers').notNull().default('[]'),
  /** 'online' | 'offline' | 'needs_update' */
  status: text('status').notNull().default('offline'),
  /** The hub's own agent bridge: the apps' direct chat runs there. */
  isAgent: integer('is_agent', { mode: 'boolean' }).notNull().default(false),
  lastSeenAt: integer('last_seen_at'),
  createdAt: integer('created_at').notNull(),
});

/** Phones and apps that may use the hub's API. */
export const hubDevices = sqliteTable('hub_devices', {
  id: text('id').primaryKey(),
  name: text('name').notNull(),
  /** 'android' | 'ios' | 'native' */
  kind: text('kind').notNull(),
  tokenHash: text('token_hash').notNull(),
  /** Ed25519 raw public key generated on the device, for signed approvals (phase 4). */
  publicKey: text('public_key'),
  /** FCM registration token for the hub's pushes (hub/push.ts). */
  fcmToken: text('fcm_token'),
  /** 'android' | 'ios', for the FCM message shape. */
  fcmPlatform: text('fcm_platform'),
  /** For a host's desktop app (kind 'native'): the host it belongs to. */
  hostId: text('host_id'),
  createdAt: integer('created_at').notNull(),
  lastSeenAt: integer('last_seen_at'),
  revokedAt: integer('revoked_at'),
}, (table) => [
  uniqueIndex('hub_devices_token_idx').on(table.tokenHash),
]);

/** One-time enrollment codes: stored hashed, single use, short-lived. */
export const hubCodes = sqliteTable('hub_codes', {
  codeHash: text('code_hash').primaryKey(),
  /** 'bootstrap' (first device) | 'device' | 'host' */
  kind: text('kind').notNull(),
  createdBy: text('created_by'),
  expiresAt: integer('expires_at').notNull(),
  usedAt: integer('used_at'),
});

export const hubAudit = sqliteTable('hub_audit', {
  id: integer('id').primaryKey({ autoIncrement: true }),
  at: integer('at').notNull(),
  /** `device:<id>`, `host:<id>`, `hub` or `local`. */
  actor: text('actor').notNull(),
  hostId: text('host_id'),
  action: text('action').notNull(),
  detail: text('detail'),
}, (table) => [
  index('hub_audit_host_at_idx').on(table.hostId, table.at),
]);

/** The owner's shared memory (hub/memory.ts). */
export const hubMemory = sqliteTable('hub_memory', {
  id: text('id').primaryKey(),
  /** `hub_memory_projects.id`; null for a general memory. */
  projectId: text('project_id'),
  /** preference | fact | decision | howto | person | note */
  kind: text('kind').notNull(),
  content: text('content').notNull(),
  /** Space-separated. */
  tags: text('tags').notNull().default(''),
  pinned: integer('pinned', { mode: 'boolean' }).notNull().default(false),
  /** JSON `{host, session, provider}`, as the writer said. */
  source: text('source').notNull().default('{}'),
  createdBy: text('created_by').notNull(),
  createdAt: integer('created_at').notNull(),
  updatedAt: integer('updated_at').notNull(),
  deletedAt: integer('deleted_at'),
}, (table) => [
  index('hub_memory_project_idx').on(table.projectId),
]);

/** What a memory can be about: a repository, under every name hosts know it by. */
export const hubMemoryProjects = sqliteTable('hub_memory_projects', {
  id: text('id').primaryKey(),
  name: text('name').notNull(),
  /** JSON list of lowercase keys, e.g. `github.com/owner/repo`. */
  aliases: text('aliases').notNull().default('[]'),
  createdAt: integer('created_at').notNull(),
  updatedAt: integer('updated_at').notNull(),
});

export type HubMemoryRecord = typeof hubMemory.$inferSelect;
export type HubMemoryProjectRecord = typeof hubMemoryProjects.$inferSelect;

/**
 * Orders for hosts that were offline (docs/hub.md, "Offline queue"), sent as
 * requests over the link when the host comes back.
 */
export const hubQueue = sqliteTable('hub_queue', {
  id: text('id').primaryKey(),
  hostId: text('host_id').notNull(),
  /** 'message' | 'session.create' | 'update' */
  kind: text('kind').notNull(),
  /** The host route it becomes: POST <path> with <body>. */
  path: text('path').notNull(),
  body: text('body').notNull(),
  /** Short human description for the app's queue view. */
  summary: text('summary').notNull(),
  /** 'queued' | 'delivering' | 'delivered' | 'failed' | 'expired' | 'cancelled' */
  status: text('status').notNull(),
  createdBy: text('created_by').notNull(),
  createdAt: integer('created_at').notNull(),
  expiresAt: integer('expires_at').notNull(),
  deliveredAt: integer('delivered_at'),
  /** JSON `{ status, body }` of the host's answer, or `{ reason }`. */
  result: text('result'),
  attempts: integer('attempts').notNull().default(0),
}, (table) => [
  index('hub_queue_host_status_idx').on(table.hostId, table.status, table.createdAt),
]);

/** Signed exec requests (docs/hub.md, "Signed exec"), waiting for a device's signature. */
export const hubApprovals = sqliteTable('hub_approvals', {
  id: text('id').primaryKey(),
  hostId: text('host_id').notNull(),
  cmd: text('cmd').notNull(),
  cwd: text('cwd').notNull(),
  nonce: text('nonce').notNull(),
  /** 'pending' | 'approved' | 'denied' | 'expired' */
  status: text('status').notNull(),
  requestedBy: text('requested_by').notNull(),
  createdAt: integer('created_at').notNull(),
  expiresAt: integer('expires_at').notNull(),
  decidedAt: integer('decided_at'),
  deviceId: text('device_id'),
  signature: text('signature'),
  /** The queue order that carries it to the host, once approved. */
  queueId: text('queue_id'),
});

export type HubApprovalRecord = typeof hubApprovals.$inferSelect;

/** The last session list each host sent (event `sessions`): what `/sessions` shows for offline hosts. */
export const hubHostSessions = sqliteTable('hub_host_sessions', {
  hostId: text('host_id').primaryKey(),
  sessions: text('sessions').notNull(),
  updatedAt: integer('updated_at').notNull(),
});

export type HubQueueRecord = typeof hubQueue.$inferSelect;
export type HubHostRecord = typeof hubHosts.$inferSelect;
export type HubDeviceRecord = typeof hubDevices.$inferSelect;

export type AgentMessageRecord = typeof agentMessages.$inferSelect;
export type AgentActivityRecord = typeof agentActivity.$inferSelect;
export type AgentRuleRecord = typeof agentRules.$inferSelect;
export type AgentMemoryRecord = typeof agentMemory.$inferSelect;
export type AgentPersonRecord = typeof agentPeople.$inferSelect;
export type AgentDeviceRecord = typeof agentDevices.$inferSelect;
