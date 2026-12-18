import { Database } from 'bun:sqlite';
import { mkdirSync } from 'fs';
import { join } from 'path';
import { drizzle } from 'drizzle-orm/bun-sqlite';
import { CODIBY_DIR } from '../config/config';
import { ensureMemorySearchIndex } from './memory-fts';
import * as schema from './schema';

// Opening the handle here means the first module to import this file fixes the
// path for the whole process. Under `bun test` that first import is whichever
// suite happens to run first, so a test file cannot reliably point itself at a
// sandbox — scripts/test-preload.ts does it before any of them load. Failing
// loudly here beats a suite quietly writing its fixtures into the real data.
if (process.env.NODE_ENV === 'test' && !process.env.CODIBY_DATABASE_FILE) {
  throw new Error(
    'Refusing to open the real database under `bun test`: CODIBY_DATABASE_FILE is unset. ' +
    'Run tests from the repo root so bunfig.toml loads scripts/test-preload.ts.',
  );
}

export const DATABASE_FILE = process.env.CODIBY_DATABASE_FILE || join(CODIBY_DIR, 'database.sqlite');
mkdirSync(CODIBY_DIR, { recursive: true });

const sqlite = new Database(DATABASE_FILE, { create: true, readwrite: true });
sqlite.exec('PRAGMA journal_mode = WAL;');
sqlite.exec('PRAGMA foreign_keys = ON;');
sqlite.exec('PRAGMA busy_timeout = 5000;');
sqlite.exec(`
  CREATE TABLE IF NOT EXISTS inbox_items (
    id TEXT PRIMARY KEY NOT NULL, source TEXT NOT NULL, kind TEXT NOT NULL,
    title TEXT NOT NULL, body TEXT NOT NULL DEFAULT '', context TEXT NOT NULL DEFAULT '{}',
    url TEXT, occurred_at INTEGER NOT NULL, created_at INTEGER NOT NULL,
    read_at INTEGER, done_at INTEGER
  );
  CREATE INDEX IF NOT EXISTS inbox_items_open_idx ON inbox_items (done_at, occurred_at);
  CREATE TABLE IF NOT EXISTS session_notes (
    session_id TEXT PRIMARY KEY NOT NULL, content TEXT NOT NULL,
    revision INTEGER NOT NULL, updated_at INTEGER NOT NULL
  );
  CREATE TABLE IF NOT EXISTS automations (
    id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, description TEXT,
    trigger_type TEXT NOT NULL DEFAULT 'cron',
    cron_expression TEXT, timezone TEXT NOT NULL,
    enabled INTEGER NOT NULL DEFAULT 1, prompt TEXT NOT NULL, cwd TEXT NOT NULL,
    provider TEXT NOT NULL, model TEXT, permission_mode TEXT NOT NULL, effort TEXT,
    concurrency_policy TEXT NOT NULL DEFAULT 'skip', max_runtime_ms INTEGER,
    next_run_at INTEGER, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL,
    deleted_at INTEGER
  );
  CREATE INDEX IF NOT EXISTS automations_enabled_next_run_idx
    ON automations (enabled, next_run_at);
  CREATE TABLE IF NOT EXISTS automation_runs (
    id TEXT PRIMARY KEY NOT NULL, automation_id TEXT NOT NULL,
    automation_name TEXT NOT NULL, session_id TEXT, trigger TEXT NOT NULL,
    scheduled_for INTEGER, status TEXT NOT NULL, started_at INTEGER,
    finished_at INTEGER, duration_ms INTEGER, result_text TEXT, error TEXT,
    stop_reason TEXT, cost_usd REAL, input_tokens INTEGER, output_tokens INTEGER,
    created_at INTEGER NOT NULL
  );
  CREATE INDEX IF NOT EXISTS automation_runs_automation_created_idx
    ON automation_runs (automation_id, created_at DESC);
  CREATE INDEX IF NOT EXISTS automation_runs_session_idx ON automation_runs (session_id);
  CREATE UNIQUE INDEX IF NOT EXISTS automation_runs_scheduled_once_idx
    ON automation_runs (automation_id, scheduled_for) WHERE scheduled_for IS NOT NULL;
  CREATE TABLE IF NOT EXISTS session_targets (
    session_id TEXT PRIMARY KEY NOT NULL, target TEXT NOT NULL,
    updated_at INTEGER NOT NULL
  );
  CREATE TABLE IF NOT EXISTS session_requirements (
    id TEXT PRIMARY KEY NOT NULL, session_id TEXT NOT NULL,
    position INTEGER NOT NULL, title TEXT NOT NULL, kind TEXT NOT NULL,
    command TEXT, timeout_ms INTEGER,
    judge_prompt TEXT, image_path TEXT, capture_browser TEXT, capture_url TEXT,
    state TEXT NOT NULL DEFAULT 'draft', status TEXT NOT NULL DEFAULT 'pending',
    waiver_reason TEXT,
    last_exit_code INTEGER, last_output TEXT, last_verdict TEXT,
    last_image_path TEXT, last_run_at INTEGER,
    prev_hash TEXT, signature TEXT NOT NULL, result_signature TEXT,
    created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL
  );
  CREATE INDEX IF NOT EXISTS session_requirements_session_idx
    ON session_requirements (session_id, position);
  CREATE TABLE IF NOT EXISTS requirement_proposals (
    id TEXT PRIMARY KEY NOT NULL, session_id TEXT NOT NULL,
    requirement_id TEXT NOT NULL, action TEXT NOT NULL, payload TEXT,
    reason TEXT NOT NULL, status TEXT NOT NULL DEFAULT 'pending',
    created_at INTEGER NOT NULL, resolved_at INTEGER
  );
  CREATE INDEX IF NOT EXISTS requirement_proposals_session_idx
    ON requirement_proposals (session_id, status);
  CREATE TABLE IF NOT EXISTS requirement_events (
    id TEXT PRIMARY KEY NOT NULL, session_id TEXT NOT NULL,
    requirement_id TEXT, event TEXT NOT NULL, actor TEXT NOT NULL,
    detail TEXT, created_at INTEGER NOT NULL
  );
  CREATE INDEX IF NOT EXISTS requirement_events_session_idx
    ON requirement_events (session_id, created_at DESC);
  CREATE TABLE IF NOT EXISTS boards (
    id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, description TEXT,
    workflow_mode TEXT NOT NULL DEFAULT 'free',
    created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER
  );
  CREATE TABLE IF NOT EXISTS board_statuses (
    id TEXT PRIMARY KEY NOT NULL,
    board_id TEXT NOT NULL REFERENCES boards(id) ON DELETE CASCADE,
    name TEXT NOT NULL COLLATE NOCASE, color TEXT NOT NULL, category TEXT NOT NULL,
    position INTEGER NOT NULL, is_initial INTEGER NOT NULL DEFAULT 0, wip_limit INTEGER,
    created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL
  );
  CREATE UNIQUE INDEX IF NOT EXISTS board_statuses_board_name_idx
    ON board_statuses (board_id, name);
  CREATE INDEX IF NOT EXISTS board_statuses_board_position_idx
    ON board_statuses (board_id, position);
  CREATE TABLE IF NOT EXISTS board_transitions (
    id TEXT PRIMARY KEY NOT NULL,
    board_id TEXT NOT NULL REFERENCES boards(id) ON DELETE CASCADE,
    from_status_id TEXT REFERENCES board_statuses(id) ON DELETE CASCADE,
    to_status_id TEXT NOT NULL REFERENCES board_statuses(id) ON DELETE CASCADE,
    name TEXT, created_at INTEGER NOT NULL
  );
  CREATE UNIQUE INDEX IF NOT EXISTS board_transitions_move_idx
    ON board_transitions (board_id, from_status_id, to_status_id);
  CREATE TABLE IF NOT EXISTS board_sessions (
    session_id TEXT PRIMARY KEY NOT NULL,
    board_id TEXT NOT NULL REFERENCES boards(id) ON DELETE CASCADE,
    status_id TEXT NOT NULL REFERENCES board_statuses(id),
    position REAL NOT NULL, added_at INTEGER NOT NULL, updated_at INTEGER NOT NULL
  );
  CREATE INDEX IF NOT EXISTS board_sessions_board_status_idx
    ON board_sessions (board_id, status_id, position);
  CREATE TABLE IF NOT EXISTS board_session_events (
    id TEXT PRIMARY KEY NOT NULL, board_id TEXT NOT NULL, session_id TEXT NOT NULL,
    from_status_id TEXT, to_status_id TEXT, actor TEXT NOT NULL,
    created_at INTEGER NOT NULL
  );
  CREATE INDEX IF NOT EXISTS board_session_events_session_idx
    ON board_session_events (session_id, created_at DESC);
  CREATE TABLE IF NOT EXISTS agent_messages (
    id TEXT PRIMARY KEY NOT NULL, direction TEXT NOT NULL,
    channel_id TEXT NOT NULL, channel_type TEXT NOT NULL,
    peer TEXT NOT NULL, peer_name TEXT, trusted INTEGER NOT NULL DEFAULT 0,
    kind TEXT NOT NULL DEFAULT 'text', text TEXT NOT NULL DEFAULT '',
    media TEXT NOT NULL DEFAULT '[]', external_id TEXT, status TEXT NOT NULL,
    attempts INTEGER NOT NULL DEFAULT 0, error TEXT,
    created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, handled_at INTEGER
  );
  CREATE INDEX IF NOT EXISTS agent_messages_created_idx ON agent_messages (created_at DESC);
  CREATE INDEX IF NOT EXISTS agent_messages_peer_idx ON agent_messages (channel_id, peer, created_at DESC);
  CREATE TABLE IF NOT EXISTS agent_activity (
    id TEXT PRIMARY KEY NOT NULL, session_id TEXT NOT NULL, request_id TEXT,
    tool_name TEXT NOT NULL, category TEXT NOT NULL, summary TEXT NOT NULL DEFAULT '',
    input TEXT NOT NULL DEFAULT '{}', decision TEXT NOT NULL, decided_via TEXT,
    rule_id TEXT, reason TEXT, created_at INTEGER NOT NULL, decided_at INTEGER
  );
  CREATE INDEX IF NOT EXISTS agent_activity_created_idx ON agent_activity (created_at DESC);
  CREATE INDEX IF NOT EXISTS agent_activity_request_idx ON agent_activity (request_id);
  CREATE TABLE IF NOT EXISTS agent_rules (
    id TEXT PRIMARY KEY NOT NULL, priority INTEGER NOT NULL DEFAULT 100,
    tool_glob TEXT NOT NULL DEFAULT '*', pattern TEXT, category TEXT,
    action TEXT NOT NULL, note TEXT, source TEXT NOT NULL DEFAULT 'user',
    enabled INTEGER NOT NULL DEFAULT 1, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL
  );
  CREATE TABLE IF NOT EXISTS agent_memory (
    id TEXT PRIMARY KEY NOT NULL, kind TEXT NOT NULL, content TEXT NOT NULL,
    tags TEXT NOT NULL DEFAULT '', source TEXT, pinned INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL,
    last_used_at INTEGER, deleted_at INTEGER
  );
  CREATE TABLE IF NOT EXISTS agent_people (
    id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, aliases TEXT NOT NULL DEFAULT '',
    relation TEXT, handles TEXT NOT NULL DEFAULT '{}', notes TEXT NOT NULL DEFAULT '',
    created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER
  );
  CREATE TABLE IF NOT EXISTS agent_devices (
    id TEXT PRIMARY KEY NOT NULL, platform TEXT NOT NULL, token TEXT NOT NULL,
    name TEXT, app_version TEXT, created_at INTEGER NOT NULL, last_seen_at INTEGER NOT NULL,
    disabled_at INTEGER, last_error TEXT
  );
  CREATE UNIQUE INDEX IF NOT EXISTS agent_devices_token_idx ON agent_devices (token);
  CREATE TABLE IF NOT EXISTS hub_hosts (
    id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, public_key TEXT NOT NULL,
    permissions TEXT NOT NULL, version TEXT, protocol_version INTEGER,
    providers TEXT NOT NULL DEFAULT '[]', status TEXT NOT NULL DEFAULT 'offline',
    last_seen_at INTEGER, created_at INTEGER NOT NULL
  );
  CREATE TABLE IF NOT EXISTS hub_devices (
    id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, kind TEXT NOT NULL,
    token_hash TEXT NOT NULL, public_key TEXT, created_at INTEGER NOT NULL,
    last_seen_at INTEGER, revoked_at INTEGER
  );
  CREATE UNIQUE INDEX IF NOT EXISTS hub_devices_token_idx ON hub_devices (token_hash);
  CREATE TABLE IF NOT EXISTS hub_codes (
    code_hash TEXT PRIMARY KEY NOT NULL, kind TEXT NOT NULL, created_by TEXT,
    expires_at INTEGER NOT NULL, used_at INTEGER
  );
  CREATE TABLE IF NOT EXISTS hub_audit (
    id INTEGER PRIMARY KEY AUTOINCREMENT, at INTEGER NOT NULL, actor TEXT NOT NULL,
    host_id TEXT, action TEXT NOT NULL, detail TEXT
  );
  CREATE INDEX IF NOT EXISTS hub_audit_host_at_idx ON hub_audit (host_id, at);
  CREATE TABLE IF NOT EXISTS hub_memory (
    id TEXT PRIMARY KEY NOT NULL, project_id TEXT, kind TEXT NOT NULL, content TEXT NOT NULL,
    tags TEXT NOT NULL DEFAULT '', pinned INTEGER NOT NULL DEFAULT 0, source TEXT NOT NULL DEFAULT '{}',
    created_by TEXT NOT NULL, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL, deleted_at INTEGER
  );
  CREATE INDEX IF NOT EXISTS hub_memory_project_idx ON hub_memory (project_id);
  CREATE TABLE IF NOT EXISTS hub_memory_projects (
    id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, aliases TEXT NOT NULL DEFAULT '[]',
    created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL
  );
  CREATE TABLE IF NOT EXISTS hub_queue (
    id TEXT PRIMARY KEY NOT NULL, host_id TEXT NOT NULL, kind TEXT NOT NULL,
    path TEXT NOT NULL, body TEXT NOT NULL, summary TEXT NOT NULL, status TEXT NOT NULL,
    created_by TEXT NOT NULL, created_at INTEGER NOT NULL, expires_at INTEGER NOT NULL,
    delivered_at INTEGER, result TEXT, attempts INTEGER NOT NULL DEFAULT 0
  );
  CREATE INDEX IF NOT EXISTS hub_queue_host_status_idx ON hub_queue (host_id, status, created_at);
  CREATE TABLE IF NOT EXISTS hub_approvals (
    id TEXT PRIMARY KEY NOT NULL, host_id TEXT NOT NULL, cmd TEXT NOT NULL, cwd TEXT NOT NULL,
    nonce TEXT NOT NULL, status TEXT NOT NULL, requested_by TEXT NOT NULL, created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL, decided_at INTEGER, device_id TEXT, signature TEXT, queue_id TEXT
  );
  CREATE TABLE IF NOT EXISTS hub_host_sessions (
    host_id TEXT PRIMARY KEY NOT NULL, sessions TEXT NOT NULL, updated_at INTEGER NOT NULL
  );
`);
// Its own exec, after everything else: a SQLite built without FTS5 fails on
// it, and inside the block above that error stopped every later table from
// being created and the bridge from starting at all.
ensureMemorySearchIndex(sqlite);

// ---------------------------------------------------------------------------
// Additive migrations for databases created before a column existed. The
// CREATE TABLE statements above only apply to fresh databases, so anything that
// changed shape after shipping has to be patched here — guarded so it is safe
// to run on every boot.
// ---------------------------------------------------------------------------

type ColumnInfo = { name: string; notnull: number };

function columnsOf(table: string): ColumnInfo[] {
  return sqlite.query(`PRAGMA table_info(${table})`).all() as ColumnInfo[];
}

{
  const columns = columnsOf('automations');

  // Webhook-triggered automations — added alongside the cron-only original.
  if (!columns.some(c => c.name === 'trigger_type')) {
    sqlite.exec(`ALTER TABLE automations ADD COLUMN trigger_type TEXT NOT NULL DEFAULT 'cron'`);
  }

  // `cron_expression` started out NOT NULL; webhook automations have no cron, so
  // the constraint has to go. SQLite cannot drop NOT NULL in place, so rebuild
  // the table — the only way to relax the column without losing rows.
  if (columns.some(c => c.name === 'cron_expression' && c.notnull === 1)) {
    sqlite.exec('PRAGMA foreign_keys = OFF;');
    sqlite.transaction(() => {
      sqlite.exec(`
        CREATE TABLE automations_migrated (
          id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, description TEXT,
          trigger_type TEXT NOT NULL DEFAULT 'cron',
          cron_expression TEXT, timezone TEXT NOT NULL,
          enabled INTEGER NOT NULL DEFAULT 1, prompt TEXT NOT NULL, cwd TEXT NOT NULL,
          provider TEXT NOT NULL, model TEXT, permission_mode TEXT NOT NULL, effort TEXT,
          concurrency_policy TEXT NOT NULL DEFAULT 'skip', max_runtime_ms INTEGER,
          next_run_at INTEGER, created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL,
          deleted_at INTEGER
        );
        INSERT INTO automations_migrated
          SELECT id, name, description, trigger_type, cron_expression, timezone,
                 enabled, prompt, cwd, provider, model, permission_mode, effort,
                 concurrency_policy, max_runtime_ms, next_run_at, created_at,
                 updated_at, deleted_at
          FROM automations;
        DROP TABLE automations;
        ALTER TABLE automations_migrated RENAME TO automations;
        CREATE INDEX IF NOT EXISTS automations_enabled_next_run_idx
          ON automations (enabled, next_run_at);
      `);
    })();
    sqlite.exec('PRAGMA foreign_keys = ON;');
  }

  // Agent: automations that continue an existing session, and one-shot runs.
  const after = columnsOf('automations');
  if (!after.some(c => c.name === 'target_session_id')) {
    sqlite.exec('ALTER TABLE automations ADD COLUMN target_session_id TEXT');
  }
  if (!after.some(c => c.name === 'run_at')) {
    sqlite.exec('ALTER TABLE automations ADD COLUMN run_at INTEGER');
  }
}

// Hub: devices learned their FCM token after the table first shipped.
{
  const hubDeviceColumns = sqlite.query('PRAGMA table_info(hub_devices)').all() as { name: string }[];
  if (!hubDeviceColumns.some(c => c.name === 'fcm_token')) sqlite.exec('ALTER TABLE hub_devices ADD COLUMN fcm_token TEXT');
  if (!hubDeviceColumns.some(c => c.name === 'fcm_platform')) sqlite.exec('ALTER TABLE hub_devices ADD COLUMN fcm_platform TEXT');
  if (!hubDeviceColumns.some(c => c.name === 'host_id')) sqlite.exec('ALTER TABLE hub_devices ADD COLUMN host_id TEXT');
  const hubHostColumns = sqlite.query('PRAGMA table_info(hub_hosts)').all() as { name: string }[];
  if (!hubHostColumns.some(c => c.name === 'is_agent')) sqlite.exec('ALTER TABLE hub_hosts ADD COLUMN is_agent INTEGER NOT NULL DEFAULT 0');
}

export const database = drizzle(sqlite, { schema });
export function closeDatabase(): void { sqlite.close(); }
/** Raw handle for what drizzle can't express (FTS5 queries in agent/memory). */
export const sqliteHandle = sqlite;
