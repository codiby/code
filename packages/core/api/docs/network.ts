import { z } from 'zod';
import type { RouteDocs } from '../openapi';

// ── Shared shapes ───────────────────────────────────────────────────────────

const ok = z.object({ ok: z.boolean() });

const port = z.number().int().min(1).max(65535);

const hostIdentity = z.object({
  hostId: z.string().describe('Stable `host_<uuid>` id of the bridge.'),
  name: z.string().describe('Hostname.'),
  protocolVersion: z.number().int().describe('Peer protocol version; peers must match.'),
});

const coordination = z.enum(['off', 'read', 'write']);

const remote = z.object({
  id: z.string().describe('`rmt_<uuid>`.'),
  name: z.string().describe('Unique display label.'),
  alias: z.string().describe('Host alias as it appears in `~/.ssh/config`, or `user@hostname`.'),
  bunPort: z.number().int().describe('Port the bridge listens on at the remote (default 3111).'),
  color: z.string().describe('Group colour; drives the tab tint.'),
  createdAt: z.number(),
  hostId: z.string().optional().describe('Identity pinned the first time the remote answered.'),
  serverAlias: z.string().optional().describe('SSH alias as the bridge resolves it; defaults to `alias`.'),
  coordination: coordination.optional().describe('Outbound MCP access to this remote.'),
  pairingId: z.string().optional(),
  ssh: z.object({
    identityFile: z.string(),
    knownHostsFile: z.string(),
    hostKeyAlias: z.string(),
    port: z.number().int(),
  }).optional().describe('Set on the return route a pairing creates.'),
  wsl: z.object({ distro: z.string() }).optional().describe('A WSL distro on this Windows PC, reached over localhost.'),
});

const remoteInput = z.object({
  name: z.string().describe('Display name; must be unique.'),
  alias: z.string().describe('SSH host alias or `user@hostname`, without spaces or options.'),
  bunPort: z.coerce.number().int().optional().describe('Bridge port on the remote (default 3111).'),
  color: z.string().optional().describe('A group colour, or `auto` to pick one.'),
  serverAlias: z.string().optional().describe('SSH alias as the bridge resolves it; empty for the same as `alias`.'),
  coordination: coordination.optional().describe('Outbound MCP access (default `off`).'),
});

const pairing = z.object({
  id: z.string(),
  role: z.enum(['initiator', 'receiver']).describe('`initiator`: this bridge started the pairing.'),
  peer: hostIdentity,
  status: z.enum(['pending', 'ready', 'paired', 'revoked']),
  permission: z.enum(['read', 'write']),
  remoteId: z.string().optional().describe('The remote this pairing pins.'),
});

const pairOptions = z.object({
  returnAlias: z.string().describe('SSH address the other host uses to reach this one (alias or `user@hostname`).'),
  sshPort: z.number().int().min(1).max(65535).describe('SSH port of that return route.'),
  permission: z.enum(['read', 'write']).describe('Coordination the pairing grants.'),
});

const terminalInfo = z.object({
  id: z.string(),
  procId: z.string().describe('Same as `id`.'),
  sessionId: z.string(),
  command: z.string().describe('Auto-run command, or the shell.'),
  cwd: z.string(),
  cols: z.number().int(),
  rows: z.number().int(),
  startedAt: z.number(),
  exitCode: z.number().int().nullable(),
  kind: z.enum(['oneshot', 'pty']),
  label: z.string().optional().describe('MCP lookup key.'),
  terminalName: z.string().optional().describe('Display name of the dock tab.'),
});

const publishedPort = z.object({
  id: z.string(),
  sessionId: z.string(),
  targetPort: z.number().int().describe('Port on this machine traffic is delivered to.'),
  targetHost: z.string().describe('Interface the target is dialled on, almost always loopback.'),
  publicPort: z.number().int().describe('Port bound on every interface: what a remote browser dials.'),
  label: z.string().nullable(),
  createdAt: z.number(),
  connections: z.number().int().describe('Accepted connections so far.'),
  url: z.string().describe('URL a remote viewer opens.'),
  urlIsGuess: z.boolean().describe('True when the host part of `url` is a guess.'),
});

const tunnelStatus = z.enum(['idle', 'connecting', 'online', 'reconnecting', 'offline']);

const tunnelForward = z.object({
  localPort: z.number().int(),
  remotePort: z.number().int(),
  label: z.string().optional(),
});

const probeResult = z.union([
  z.object({ ok: z.literal(true), bridgeUp: z.literal(true) }),
  z.object({ ok: z.literal(false), reason: z.string() }),
]);

const mobilePair = z.object({
  url: z.string().describe('LAN URL of the mobile UI with the token in its fragment (`/m#t=<token>`).'),
  token: z.string(),
  lanIp: z.string(),
  port: z.number().int(),
  funnelUrl: z.string().optional().describe('Tailscale Funnel URL, when the funnel is on.'),
  funnelHostname: z.string().optional(),
});

const debugTarget = z.object({
  id: z.string(),
  title: z.string(),
  url: z.string(),
  type: z.string(),
  webSocketDebuggerUrl: z.string(),
  devtoolsFrontendUrl: z.string().optional(),
}).describe('A target as the inspector\'s `/json` lists it.');

const pluginEntry = z.object({
  id: z.string(),
  name: z.string(),
  version: z.string(),
  description: z.string().optional(),
  enabled: z.boolean(),
  hasUi: z.boolean().describe('A `dist/ui.js` is present and loaded.'),
  hasServer: z.boolean().describe('A `dist/server.js` was loaded into the bridge.'),
  buildHash: z.string().describe('Cache-buster for the ui.js URL.'),
  contributes: z.record(z.string(), z.unknown()).describe('Manifest contributions (what to mount where).'),
  error: z.string().optional().describe('Last load error.'),
});

const projectWire = z.object({
  project: z.record(z.string(), z.unknown()),
  bundle: z.record(z.string(), z.unknown()).nullable(),
}).describe('A project and its org bundle, as replicated between bridges.');

/** Docs with zod schemas for this domain's routes; they override api/route-docs.ts. */
export const networkDocs: RouteDocs = {
  // ── MCP, plugins, health, host ────────────────────────────────────────────
  'ALL /mcp': {
    scope: 'local',
    tags: ['MCP'],
    summary: 'The `codiby-code` MCP server (Streamable HTTP)',
    description: 'Agent sessions reach it at `http://localhost:<port>/mcp` with an `x-session-id` header that binds the calling session; a request for another session\'s MCP session gets 409. The body is MCP JSON-RPC, handled by the SDK.',
    parameters: [{ name: 'x-session-id', in: 'header', required: false, schema: { type: 'string' }, description: 'The calling Codiby session.' }],
  },
  'GET /plugins': {
    tags: ['Plugins'],
    summary: 'List sideloaded plugin manifests',
    description: 'Plugin-registered routes live under `/plugins/<id>/…` and are dispatched dynamically.',
    response: z.array(pluginEntry),
  },
  'ALL /plugins/*': {
    scope: 'local',
    tags: ['Plugins'],
    summary: 'A plugin\'s own routes and static files (`/plugins/<id>/…`)',
    description: 'Routes are registered at runtime by each plugin in `~/.codiby/plugins/<id>`, so they are not listed here. `/plugins/<id>/static/<file>` serves the plugin\'s files.',
  },
  'GET /health': {
    tags: ['Health'],
    summary: 'Liveness probe',
    description: 'Always public (no auth). Returns the session count.',
    response: z.object({ status: z.literal('ok'), sessions: z.number().int().describe('Sessions in memory.') }),
  },
  'GET /host': {
    tags: ['System'],
    summary: 'Host identity, app version and whether the bridge can update itself',
    description: 'Peers read the identity; a desktop app uses `appVersion` to tell an older remote bridge, `canSelfUpdate` to offer `/self-update`, and `commit` to see the restart land.',
    response: hostIdentity.extend({
      appVersion: z.string(),
      commit: z.string().nullable().describe('Git commit the bridge booted from; null outside a git checkout.'),
      canSelfUpdate: z.boolean(),
      providers: z.array(z.string()).describe('Agents this bridge offers (`codiby --setup`).'),
      selfUpdateBlocker: z.string().optional().describe('Why it cannot update itself; present when `canSelfUpdate` is false.'),
    }),
  },
  'POST /host/update': {
    scope: 'control',
    tags: ['System'],
    summary: 'Update this bridge to the latest release and restart it',
    description: 'Fast-forwards the git checkout the bridge runs from and restarts its systemd user unit when the commit changed. Answers 409 with `{ ok: false, error }` when it cannot.',
    response: z.object({
      ok: z.literal(true),
      restarting: z.boolean().describe('False when it already ran the latest commit.'),
      commit: z.string(),
      version: z.string(),
      branch: z.string(),
    }),
  },

  // ── Remotes ───────────────────────────────────────────────────────────────
  'GET /remotes': {
    scope: 'local',
    tags: ['Remotes'],
    summary: 'List configured remotes',
    response: z.array(remote),
  },
  'POST /remotes': {
    scope: 'local',
    tags: ['Remotes'],
    summary: 'Add a remote',
    body: remoteInput,
    response: remote,
  },
  'POST /remotes/:id/update': {
    scope: 'local',
    tags: ['Remotes'],
    summary: 'Update a remote',
    description: 'Fields left out keep their value. A paired remote only accepts `name` and `color`; changing its connection or permissions answers 400. A WSL remote ignores `alias`, `bunPort` and `serverAlias`.',
    body: remoteInput.partial(),
    response: remote,
  },
  'POST /remotes/:id/delete': {
    scope: 'local',
    tags: ['Remotes'],
    summary: 'Remove a remote',
    description: 'Unpairs it first when it is paired, and closes its tunnel.',
    response: ok,
  },
  'POST /remotes/:id/test': {
    scope: 'local',
    tags: ['Remotes'],
    summary: 'Test the bridge-to-bridge connection to a remote',
    description: 'Opens the tunnel and checks the remote\'s identity, as MCP coordination uses it.',
    response: z.object({
      ok: z.boolean(),
      reason: z.string().optional().describe('Why it is not online.'),
      hostId: z.string().optional(),
      coordination: z.string(),
    }),
  },
  'GET /remotes/wsl/distros': {
    scope: 'local',
    tags: ['Remotes'],
    summary: 'WSL distros on this Windows host',
    response: z.object({
      supported: z.boolean().describe('False off Windows.'),
      distros: z.array(z.string()),
      error: z.string().optional().describe('Why listing failed.'),
    }),
  },
  'POST /remotes/wsl/install': {
    scope: 'local',
    tags: ['Remotes'],
    summary: 'Install the bridge in a WSL distro and add it as a remote',
    description: 'Reinstalling is how a WSL remote updates. Fields left out keep the existing remote\'s values.',
    body: z.object({
      distro: z.string().describe('WSL distro name.'),
      name: z.string().optional().describe('Display name (default `<distro> (WSL)`).'),
      bunPort: z.coerce.number().int().optional().describe('Bridge port inside the distro (default 3112); not this PC\'s own bridge port.'),
      color: z.string().optional(),
    }),
    response: z.object({
      remote,
      steps: z.array(z.string()).describe('Install steps the script reported.'),
      health: probeResult,
    }),
  },

  // ── Pairing ───────────────────────────────────────────────────────────────
  'GET /pairings': {
    scope: 'local',
    tags: ['Pairing'],
    summary: 'Bridges paired with this one, and the default permissions',
    response: z.object({
      pairings: z.array(pairing),
      defaults: z.object({
        returnAlias: z.string().describe('`<user>@<LAN ip or hostname>` of this host.'),
        sshPort: z.number().int(),
        permission: z.enum(['read', 'write']),
      }),
    }),
  },
  'POST /remotes/:id/pair': {
    scope: 'local',
    tags: ['Pairing'],
    summary: 'Pair with a remote bridge (this side starts it)',
    description: 'Loopback/SSH connections only. Needs `Content-Type: application/json` and a body of at most 16 KB. Returns the pairing once both hosts committed it (or the existing one, when already paired).',
    body: pairOptions,
    response: pairing,
  },
  'POST /peer/pair/:step{prepare|configure|commit|cancel}': {
    scope: 'local',
    tags: ['Pairing'],
    summary: 'Incoming pairing from another bridge, one step at a time',
    description: 'Loopback/SSH connections only; JSON body of at most 16 KB. Every step carries `id` and `token`. `prepare` adds `source`, `targetHostId` and `permission` and returns `{ publicKey }`; `configure` adds `options`, `hostKeys` and `bunPort` and returns `{ ok, remoteId }`; `commit` and `cancel` return `{ ok }`.',
    body: z.object({
      id: z.string().describe('Pairing id (UUID).'),
      token: z.string().describe('64 hex chars, shared secret of the pairing.'),
      source: hostIdentity.optional().describe('prepare: the initiating bridge.'),
      targetHostId: z.string().optional().describe('prepare: this bridge\'s hostId, as the initiator expects it.'),
      permission: z.enum(['read', 'write']).optional().describe('prepare: coordination granted.'),
      options: pairOptions.optional().describe('configure: the return route.'),
      hostKeys: z.array(z.string()).optional().describe('configure: SSH host keys of the initiator (1 to 4).'),
      bunPort: z.number().int().optional().describe('configure: the initiator\'s bridge port.'),
    }),
    response: z.object({
      publicKey: z.string().optional().describe('prepare: key the initiator authorizes for the return route.'),
      ok: z.boolean().optional(),
      remoteId: z.string().optional().describe('configure: the return remote on this bridge.'),
    }),
  },
  'POST /pairings/:id{[a-f0-9-]+}/unpair': {
    scope: 'local',
    tags: ['Pairing'],
    summary: 'Unpair a bridge',
    description: 'Loopback/SSH connections only. Revokes locally even when the peer is offline.',
    response: z.object({
      ok: z.literal(true),
      remoteNotified: z.boolean().describe('Whether the other bridge was told.'),
    }),
  },

  // ── Peers ─────────────────────────────────────────────────────────────────
  'POST /peer/projects': {
    scope: 'local',
    tags: ['Peers'],
    summary: 'Receive projects replicated from a paired bridge (needs a write pairing)',
    description: 'Loopback/SSH connections only, with the pairing\'s `x-codiby-pair-id` and `Authorization: Bearer <token>` headers. Returns this bridge\'s projects that the sender lacks or holds older.',
    body: z.object({
      protocolVersion: z.number().int(),
      targetHostId: z.string().describe('This bridge\'s hostId.'),
      source: z.looseObject({ hostId: z.string() }),
      projects: z.array(projectWire).optional(),
      versions: z.record(z.string(), z.number()).optional().describe('Project id → `updatedAt` the sender holds.'),
    }),
    response: z.object({ projects: z.array(projectWire) }),
  },
  'POST /hub/peer/projects': {
    tags: ['Peers'],
    summary: 'Project replication from a host linked to the same hub',
    description: 'Like `/peer/projects`, for a request that came through the hub (the hub authenticated the sender; this host\'s write permission applies).',
  },
  'POST /hub/peer/tools': {
    tags: ['Peers'],
    summary: 'Run a codiby-code tool for a host linked to the same hub',
    description: 'Like `/peer/tools`, for a request that came through the hub.',
  },
  'POST /peer/tools': {
    scope: 'local',
    tags: ['Peers'],
    summary: 'Run an MCP tool for a paired bridge (cross-host `ui_*` tools)',
    description: 'Loopback/SSH connections only, with the pairing\'s `x-codiby-pair-id` and `Authorization: Bearer <token>` headers. Body of at most 500 KB. A write tool needs a write pairing.',
    body: z.object({
      protocolVersion: z.number().int(),
      targetHostId: z.string().describe('This bridge\'s hostId.'),
      source: z.object({ hostId: z.string(), sessionId: z.string() }),
      requestId: z.string().optional().describe('Idempotency key for write tools.'),
      tool: z.enum(['ui_list_sessions', 'ui_read_session_messages', 'ui_send_message', 'ui_spawn_session']),
      args: z.record(z.string(), z.unknown()).describe('Tool arguments; `host_id` is not allowed.'),
    }),
    response: z.object({
      hostId: z.string(),
      requestId: z.string().optional(),
      result: z.unknown().describe('The MCP `CallToolResult`.'),
    }),
  },

  // ── Remote tunnels ────────────────────────────────────────────────────────
  'GET /remote-tunnels/events': {
    scope: 'local',
    tags: ['Tunnels'],
    summary: 'Server-sent events: tunnel status changes',
    description: 'Loopback only. `text/event-stream` of `{ remoteId, status, lastError, port }`, with a comment ping every 25 s.',
  },
  'POST /remote-tunnels/:rid/acquire': {
    scope: 'local',
    tags: ['Tunnels'],
    summary: 'Open (or reuse) the SSH tunnel to a remote',
    description: 'Loopback only. Takes a reference the caller gives back with `release`.',
    response: z.object({ port: z.number().int().describe('Local port forwarded to the remote bridge.') }),
  },
  'POST /remote-tunnels/:rid/release': {
    scope: 'local',
    tags: ['Tunnels'],
    summary: 'Release a reference to the tunnel',
    response: ok,
  },
  'GET /remote-tunnels/:rid/status': {
    scope: 'local',
    tags: ['Tunnels'],
    summary: 'Tunnel status and last error',
    response: z.object({ status: tunnelStatus, lastError: z.string().nullable() }),
  },
  'POST /remote-tunnels/:rid/disconnect': {
    scope: 'local',
    tags: ['Tunnels'],
    summary: 'Close the tunnel',
    response: ok,
  },
  'POST /remote-tunnels/:rid/probe': {
    scope: 'local',
    tags: ['Tunnels'],
    summary: 'Check the remote bridge\'s health through the tunnel',
    response: probeResult,
  },
  'GET /remote-tunnels/:rid/forwards': {
    scope: 'local',
    tags: ['Tunnels'],
    summary: 'Active port forwards',
    response: z.array(tunnelForward),
  },
  'POST /remote-tunnels/:rid/forwards': {
    scope: 'local',
    tags: ['Tunnels'],
    summary: 'Forward a remote port to this host',
    description: 'Needs the tunnel online. Without `localPort` it mirrors the remote port when free, else picks a free one.',
    body: z.object({
      remotePort: port,
      localPort: port.nullable().optional(),
      label: z.string().optional(),
    }),
    response: z.object({ localPort: z.number().int() }),
  },
  'POST /remote-tunnels/:rid/forwards/remove': {
    scope: 'local',
    tags: ['Tunnels'],
    summary: 'Remove a port forward',
    query: z.object({
      localPort: z.coerce.number().int().describe('Local port of the forward.'),
      remotePort: z.coerce.number().int().describe('Remote port of the forward.'),
    }),
    response: ok,
  },

  // ── Published ports ───────────────────────────────────────────────────────
  'GET /sessions/:id/published-ports': {
    tags: ['Network'],
    summary: 'Ports a session publishes',
    response: z.array(publishedPort),
  },
  'POST /sessions/:id/published-ports': {
    tags: ['Network'],
    summary: 'Publish one of a session\'s ports',
    description: 'Answers 409 `{ error, port }` when `publicPort` is taken.',
    body: z.object({
      port: z.number().int().describe('Local port to publish.'),
      publicPort: z.number().int().nullable().optional().describe('Port to bind on every interface; picked when absent.'),
      host: z.string().optional().describe('Interface the target is dialled on (default 127.0.0.1).'),
      label: z.string().optional(),
    }),
    response: publishedPort.extend({ listening: z.boolean().describe('Something already serves the target port.') }),
  },
  'POST /sessions/:id/published-ports/:publicPort/delete': {
    tags: ['Network'],
    summary: 'Stop publishing a port',
    response: ok,
  },

  // ── Terminals ─────────────────────────────────────────────────────────────
  'GET /terminal-shells': {
    tags: ['Preferences'],
    summary: 'Host platform and the Windows terminal shells installed (empty off Windows)',
    response: z.object({
      platform: z.string().describe('`process.platform` of the bridge.'),
      shells: z.array(z.object({
        id: z.enum(['auto', 'pwsh', 'powershell', 'cmd', 'git-bash', 'wsl']),
        label: z.string(),
        path: z.string().nullable().describe('Resolved executable; null when not installed.'),
      })),
    }),
  },
  'GET /sessions/:id/terminals': {
    tags: ['Terminals'],
    summary: 'List a session\'s terminals',
    response: z.object({ terminals: z.array(terminalInfo) }),
  },
  'POST /sessions/:id/terminals': {
    // A terminal runs whatever is typed, unsigned: never through the hub (signed exec is /hub/exec).
    scope: 'local',
    tags: ['Terminals'],
    summary: 'Create a terminal (broadcasts terminal_created)',
    description: 'Every field is optional; `cwd` defaults to the session\'s. Answers 500 `{ error }` when the PTY cannot spawn.',
    body: z.object({
      command: z.string().optional().describe('Command typed into the shell once it is ready; omit for a bare shell.'),
      cwd: z.string().optional(),
      cols: z.number().int().optional(),
      rows: z.number().int().optional(),
      terminalName: z.string().optional().describe('Display name of the dock tab.'),
    }),
    response: z.object({ terminal: terminalInfo }),
  },
  'GET /sessions/:id/terminals/:procId': {
    tags: ['Terminals'],
    summary: 'Read one terminal (append ?output=1 for the buffer)',
    query: z.object({
      output: z.string().optional().describe('`1` to include the buffered scrollback.'),
    }),
    response: z.object({
      terminal: terminalInfo,
      output: z.string().nullable().optional().describe('Scrollback, with `?output=1`.'),
    }),
  },
  'POST /sessions/:id/terminals/:procId/kill': {
    tags: ['Terminals'],
    summary: 'Kill a terminal (broadcasts terminal_removed)',
    response: ok,
  },

  // ── Mobile pairing ────────────────────────────────────────────────────────
  'GET /mobile/pair': {
    scope: 'local',
    tags: ['Mobile'],
    summary: 'Get the pairing token + QR (desktop UI only)',
    description: 'Restricted to a page of the bridge\'s own UI on this machine (loopback Host, peer and Origin, or `Sec-Fetch-Site: same-origin`), so only the desktop user can read the token — not a CLI or the agent\'s own shell on localhost.',
    response: mobilePair,
  },
  'POST /mobile/pair/regenerate': {
    scope: 'local',
    tags: ['Mobile'],
    summary: 'Rotate the pairing token (desktop UI only)',
    description: 'Same restriction as GET /mobile/pair. Kicks all authenticated WebSockets so they reconnect with the new token.',
    response: mobilePair,
  },
  'POST /mobile/notify-test': {
    tags: ['Mobile'],
    summary: 'Send a test push notification',
    body: z.object({ message: z.string().optional().describe('Text of the test notification.') }),
    response: ok,
  },

  // ── Debug (CDP) ───────────────────────────────────────────────────────────
  'GET /debug/targets': {
    scope: 'local',
    tags: ['Debug'],
    summary: 'Discover CDP targets on a host:port',
    description: 'An empty list when nothing answers.',
    query: z.object({
      host: z.string().optional().describe('Inspector host (default 127.0.0.1).'),
      port: z.coerce.number().int().optional().describe('Inspector port (default 9229).'),
    }),
    response: z.array(debugTarget),
  },
  'POST /debug/connect': {
    scope: 'local',
    tags: ['Debug'],
    summary: 'Connect to a CDP target',
    description: 'Answers 502 when no target is found.',
    body: z.object({
      host: z.string().optional().describe('Inspector host (default 127.0.0.1).'),
      port: z.number().int().optional().describe('Inspector port (default 9229).'),
      targetId: z.string().optional().describe('Target to attach to; the first one when absent.'),
    }),
    response: z.object({
      connectionId: z.string(),
      host: z.string(),
      port: z.number().int(),
      targetId: z.string(),
    }),
  },
  'POST /debug/disconnect': {
    scope: 'local',
    tags: ['Debug'],
    summary: 'Disconnect a CDP connection',
    body: z.object({ connectionId: z.string() }),
    response: ok,
  },

  // ── WebSockets ────────────────────────────────────────────────────────────
  'GET /dictation/ws': {
    tags: ['WebSockets'],
    summary: 'Composer dictation: PCM16 audio in, live transcript out',
    websocket: true,
    query: z.object({
      sample_rate: z.coerce.number().int().optional().describe('Sample rate of the PCM16 audio, 8000 to 192000 (default 16000).'),
    }),
  },
};
