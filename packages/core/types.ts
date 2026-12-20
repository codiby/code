import type { ChildProcess } from 'child_process';
import type { ProviderSession } from './provider/types';
import type { PtyHandle } from './process/pty';
import type { Checklist } from './session/checklist';

/** A configured remote — points at an entry in the user's ~/.ssh/config. */
export type Remote = {
  id: string;          // rmt_<uuid>
  name: string;        // unique display label
  alias: string;       // Host alias as it appears in ~/.ssh/config
  bunPort: number;     // port where the bun server listens on the remote (default 3111)
  color: string;       // one of GROUP_COLORS; drives tab tint
  createdAt: number;
  hostId?: string; // pinned identity learned over SSH
  serverAlias?: string; // SSH alias resolved on Bun; defaults to alias
  coordination?: 'off' | 'read' | 'write'; // outbound MCP access
  pairingId?: string;
  ssh?: { identityFile: string; knownHostsFile: string; hostKeyAlias: string; port: number };
  /** A WSL distro on this Windows PC: reached over localhost, kept alive by `wsl.exe` instead of SSH. */
  wsl?: { distro: string };
  /** Another host linked to the same hub, reached through it (network/hub-remotes.ts); never saved. */
  hub?: { hostId: string; status: string };
};

/** Per-session port forward declaration. localPort=null → pick a free one at open time. */
export type PortForward = {
  localPort: number | null;
  remotePort: number;
  label?: string;
};

/** Lifecycle / visibility state of a session, persisted on disk.
 *   - `open`     — visible in the UI as a tab.
 *   - `archived` — hidden from the tab bar; reachable via the archived list. */
export type SessionStatus = 'open' | 'archived';

/** Which sessions a list asks for; undefined means every one. */
export type SessionListStatus = SessionStatus | undefined;

/** Reads a `status` filter off a query string; anything else means every session. */
export function sessionListStatus(value: string | null | undefined): SessionListStatus {
  return value === 'open' || value === 'archived' ? value : undefined;
}

/** Runtime state of the underlying Claude/provider process. Lives in memory
 *  only — never persisted (a session's process state is meaningless across
 *  server restarts). Renamed from `status` to disambiguate from the persisted
 *  UI lifecycle status above. */
export type RuntimeStatus = 'starting' | 'running' | 'stopped';

export type Session = {
  id: string;
  name: string;
  /** Primary working directory — the editor, watcher, git and terminals
   *  follow it. Can change mid-session; see session/workspace.ts. */
  cwd: string;
  /** Extra folders the agent may work in, besides `cwd`. Persisted. */
  additionalDirectories?: string[];
  /** Where the provider conversation was started. A resume has to spawn
   *  there even after `cwd` moved, or the transcript isn't found. Persisted. */
  providerCwd?: string | null;
  createdAt: number;
  /** Wall-clock of the last meaningful activity (message added, archive
   *  toggled, rename, etc). Drives the "most recent first" ordering in
   *  the restore-archived dropdown so a session you just closed jumps
   *  to the top. Persisted. */
  updatedAt: number;
  /** When the user last sent a message (agent replies, tool calls and
   *  metadata edits don't count). Drives the session-list order. 0 = never.
   *  Persisted. */
  lastUserMessageAt: number;
  /** Start of that message, so a list can say what was last asked. Missing
   *  until the next message on sessions older than the field. Persisted. */
  lastUserMessageText?: string;
  claudeSessionId: string | null;
  browserWs: Set<any>;
  providerSession: ProviderSession | null;
  /** Bumped every time `startProviderSession` is called. The bridge
   *  captures the current value when it subscribes; on `onExit` it
   *  no-ops if the session's gen has moved on, which prevents a
   *  late-firing exit for a previous provider (e.g. during a restart)
   *  from clobbering the freshly-spawned one. In-memory only — like
   *  `providerSession`, meaningless across server restarts. */
  providerSessionGen: number;
  ready: boolean;
  /** UI lifecycle / visibility — persisted. */
  status: SessionStatus;
  /** Live process state — in-memory only. */
  runtimeStatus: RuntimeStatus;
  replayDone: boolean;
  savedCommands: string[];
  model: string | null;
  permissionMode: string;
  /** Reasoning-effort level. Null → provider default. Applied
   *  at spawn time; changing it live respawns the provider with resume. */
  effort: string | null;
  provider: string;
  /** Null for local sessions; otherwise the Remote.id this session lives on. */
  remoteId: string | null;
  /** Port forwards opened while this session has at least one pane visible. */
  portForwards: PortForward[];
  /** Files/folders the user attached to a message; read-only tools on them are
   *  auto-approved (see session/granted-paths.ts). In-memory only — the badge
   *  stays in the transcript, and re-sending it re-grants. */
  grantedReadPaths?: Set<string>;
  /** Set on throwaway sessions started from the launcher: after this long
   *  without activity (`updatedAt`) the session is archived on its own. Null
   *  for regular sessions. See session/disposables.ts. */
  disposableTtlMs?: number | null;
  /** Set on a branch until its provider starts: `claudeSessionId` still holds
   *  the source's conversation, which the provider must fork instead of
   *  resume. Cleared once the fork reports its own id. */
  forkPending?: boolean;
  /** Set when the session moved to another provider (the one it came from):
   *  the next fresh spawn gets the transcript in its system prompt
   *  (provider/handoff.ts). Cleared once the new provider reports its id. */
  handoffFrom?: string | null;
  /** What is left to finish this session's work (session/checklist.ts). Persisted. */
  checklist?: Checklist | null;
};

export type PersistedSession = {
  id: string;
  name: string;
  cwd: string;
  additionalDirectories?: string[];
  providerCwd?: string | null;
  createdAt: number;
  /** Last-touched timestamp. Defaults to createdAt when missing. */
  updatedAt?: number;
  /** Missing on files written before it existed: backfilled from the log. */
  lastUserMessageAt?: number;
  lastUserMessageText?: string;
  claudeSessionId: string | null;
  /** Persisted UI status; defaults to 'open' when missing (legacy files). */
  status?: SessionStatus;
  savedCommands?: string[];
  model?: string | null;
  permissionMode?: string;
  effort?: string | null;
  provider?: string;
  remoteId?: string | null;
  portForwards?: PortForward[];
  disposableTtlMs?: number | null;
  forkPending?: boolean;
  handoffFrom?: string | null;
  checklist?: Checklist | null;
};

export interface TrackedProcess {
  id: string;
  pid: number;
  command: string;
  cwd: string;
  sessionId: string;
  startedAt: number;
  // For oneshot processes spawned with child_process.spawn this is the
  // ChildProcess; for re-adopted entries (after server restart) it's null.
  // PTY entries leave this null and use `pty` instead.
  proc: ChildProcess | null;
  viewers: Set<any>;
  outputBuffer: string[];
  exitCode: number | null;
  // Interactive PTY sessions (spawned via exec_shell):
  //   kind === 'pty' — long-lived shell driven by Bun.Terminal.
  //   kind === undefined/'oneshot' — `>` one-shot command via child_process.spawn.
  kind?: 'oneshot' | 'pty';
  cols?: number;
  rows?: number;
  // Bun-native PTY handle. Only set when kind === 'pty' and the entry was
  // spawned in *this* server lifetime (re-adopted PTY entries are killed
  // rather than restored — see restoreProcessRegistry).
  pty?: PtyHandle;
  // Optional human-readable label for processes spawned via the
  // `spawn_terminal` SDK tool ("API Server", "Vite Dev", etc). Lets the
  // model look the process up by name in `read_terminal_output`.
  label?: string;
  // Display name surfaced in the terminals dock tab + status strip. Set by
  // named spawners (spawn_terminal → its name). Distinct from `label`,
  // which is the MCP lookup key; `terminalName` is purely cosmetic.
  terminalName?: string;
  // Command the terminal auto-runs on its first byte. Kept so a re-attach /
  // list can show what's running; the raw `command` may be "(interactive
  // shell)" for a bare shell.
  autoRunCommand?: string;
}

/**
 * Wire shape for a terminal as a first-class resource. Served by the
 * `/sessions/:id/terminals` CRUD endpoints and broadcast to subscribed
 * frontend clients on `terminal_created` / `terminal_removed`. The frontend
 * terminals dock renders straight from a list of these — terminals are no
 * longer inferred from chat messages.
 *
 * `id === procId` so it can double as a stable React key.
 */
export interface TerminalInfo {
  id: string;
  procId: string;
  sessionId: string;
  command: string;
  cwd: string;
  cols: number;
  rows: number;
  startedAt: number;
  exitCode: number | null;
  kind: 'oneshot' | 'pty';
  label?: string;
  terminalName?: string;
}
