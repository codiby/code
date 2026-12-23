import { z } from 'zod';
import type { RouteDocs } from '../openapi';

// ── Shared shapes ───────────────────────────────────────────────────────────

const ok = z.object({ ok: z.boolean() });

export const hostPermissions = z.object({
  read: z.boolean().describe('Sessions, messages, status.'),
  write: z.boolean().describe('Create sessions, send messages, answer permission requests.'),
  control: z.boolean().describe('Update or restart the bridge.'),
  exec: z.boolean().describe('Arbitrary commands; needs a signed approval (phase 4).'),
  terminals: z.boolean().default(true).describe('Interactive PTY terminals over the hub.'),
});

const memoryKind = z.enum(['preference', 'fact', 'decision', 'howto', 'person', 'note']);
const memory = z.object({
  id: z.string(),
  scope: z.enum(['general', 'project']),
  projectId: z.string().nullable(),
  projectName: z.string().nullable(),
  kind: memoryKind,
  content: z.string(),
  tags: z.array(z.string()),
  pinned: z.boolean().describe('Always in the agents\' prompt, first.'),
  source: z.object({ host: z.string().optional(), session: z.string().optional(), provider: z.string().optional() }),
  createdAt: z.number(),
  updatedAt: z.number(),
  deletedAt: z.number().nullable(),
});
const memoryFields = {
  kind: memoryKind.optional(),
  tags: z.union([z.array(z.string()), z.string()]).optional(),
  pinned: z.boolean().optional(),
  projectKey: z.string().optional().describe('A host\'s key for the project (its git remote, `github.com/owner/repo`); the project is created on first use.'),
  projectName: z.string().optional().describe('Name for a project `projectKey` creates.'),
};
const memoryProject = z.object({
  id: z.string(), name: z.string(), aliases: z.array(z.string()).describe('Git remotes and other keys hosts know it by.'),
  memories: z.number().describe('Live memories.'), createdAt: z.number(), updatedAt: z.number(),
});

const code = z.string().describe('8 characters as `ABCD-EFGH`; case and separators are ignored.');

const trustedDevice = z.object({ id: z.string(), name: z.string(), publicKey: z.string().describe('Raw Ed25519, base64url.') });

const issuedCode = z.object({
  code,
  expiresAt: z.number(),
  link: z.string().nullable().describe('`codiby://hub?url=…&code=…`, the QR\'s content; null for host codes or when the hub has no public URL.'),
});

const hubHost = z.object({
  id: z.string(),
  publicKey: z.string().describe('Raw Ed25519, base64url: the host signs its end of a direct channel with it.'),
  agent: z.boolean().describe('The hub\'s own agent bridge: where the apps\' direct chat runs.'),
  name: z.string(),
  status: z.enum(['online', 'offline', 'needs_update']),
  version: z.string().nullable(),
  protocolVersion: z.number().int().nullable(),
  permissions: hostPermissions,
  providers: z.array(z.string()),
  lastSeenAt: z.number().nullable(),
  createdAt: z.number(),
});

const hubDevice = z.object({
  id: z.string(),
  name: z.string(),
  kind: z.string(),
  hasKey: z.boolean().describe('Whether the device registered its Ed25519 public key.'),
  hasPush: z.boolean().describe('Whether the device registered an FCM token for the hub\'s pushes.'),
  createdAt: z.number(),
  lastSeenAt: z.number().nullable(),
  revokedAt: z.number().nullable(),
});

const queueItem = z.object({
  id: z.string(),
  hostId: z.string(),
  kind: z.enum(['message', 'session.create', 'update', 'exec']),
  summary: z.string(),
  status: z.enum(['queued', 'delivering', 'delivered', 'failed', 'expired', 'cancelled']),
  createdBy: z.string(),
  createdAt: z.number(),
  expiresAt: z.number(),
  deliveredAt: z.number().nullable(),
  result: z.unknown().describe('The host\'s answer `{ status, body }`, or `{ reason }`.'),
  sessionId: z.string().optional(),
});

const pushStatusSchema = z.object({
  configured: z.boolean().describe('A Firebase service account is set.'),
  projectId: z.string().nullable(),
  devices: z.number().describe('Devices with an FCM token.'),
  lastError: z.string().nullable(),
  lastErrorAt: z.number().nullable(),
  lastSuccessAt: z.number().nullable(),
});

const proxyDescription = [
  'Runs `<path>` on the host over its link, as the host\'s own route, and streams the answer back.',
  'The host checks the route\'s scope (`x-codiby-scope`) against the permissions it grants the hub and answers 403 when it does not.',
  'Answers 503 `{ offline: true }` while the host has no link, 404 for an unknown host.',
  'Exception: `POST /sessions/{sid}/messages` to an offline host is queued and answers 202 `{ ok, queued, item }`.',
  'Request bodies are limited to 512 KB.',
].join(' ');

/** Routes only the hub serves (hub/server.ts). */
export const hubDocs: RouteDocs = {
  'POST /hub/devices/enroll': {
    tags: ['Hub'],
    summary: 'Enroll a device with a bootstrap or device code',
    description: 'The device generates its Ed25519 key pair and sends only the public key. Answers the device token, shown once; 403 for an invalid, used or expired code.',
    body: z.object({
      code,
      name: z.string(),
      kind: z.enum(['android', 'ios', 'native', 'agent']).describe('`agent`: the Codiby Agent\'s own bridge on the hub.'),
      publicKey: z.string().optional().describe('Raw Ed25519 public key, base64url.'),
    }),
    response: z.object({ deviceId: z.string(), token: z.string() }),
  },
  'POST /hub/enroll': {
    tags: ['Hub'],
    summary: 'Enroll a host with a host code',
    description: 'Used by `codiby --setup` on a host. Answers the `hostId` the host signs its link challenge with.',
    body: z.object({
      code,
      name: z.string(),
      publicKey: z.string().describe('Raw Ed25519 public key, base64url.'),
      permissions: hostPermissions.optional(),
    }),
    response: z.object({ hostId: z.string(), devices: z.array(trustedDevice).describe('Device keys the host trusts for signed exec.') }),
  },
  'GET /hub/link': {
    tags: ['Hub'],
    summary: 'A host\'s link to the hub (WebSocket)',
    description: 'The hub sends `challenge {nonce}`; the host answers `auth {hostId, ts, sig}` (Ed25519 over `nonce|hostId|ts`, ±60 s), then `hello`; the hub answers `welcome`. Then `http.*`, `ws.*`, `credit`, `ping`/`pong` frames (link/protocol.ts).',
    websocket: true,
  },
  'POST /hub/bootstrap': {
    tags: ['Hub'],
    summary: 'Issue a bootstrap code for the first device',
    description: 'Only from a shell on the hub (`codiby --setup`). `text` is the code with a terminal QR.',
    response: issuedCode.extend({ text: z.string() }),
  },
  'POST /hub/local/codes': {
    tags: ['Hub'],
    summary: 'Create a host or device code from a shell on the hub',
    description: 'Loopback only: the hub\'s own terminal (Dokploy) can enroll machines without a phone.',
    body: z.object({ kind: z.enum(['device', 'host']) }),
    response: issuedCode,
  },
  'POST /hub/codes': {
    tags: ['Hub'],
    summary: 'Create a code to enroll another device or a host',
    body: z.object({ kind: z.enum(['device', 'host']) }),
    response: issuedCode,
  },
  'GET /devices': { tags: ['Hub'], summary: 'Enrolled devices', response: z.object({ devices: z.array(hubDevice) }) },
  'POST /devices/:id/revoke': { tags: ['Hub'], summary: 'Revoke a device; its token stops working at once', response: ok },
  'GET /hosts': { tags: ['Hub'], summary: 'Enrolled hosts and whether they are linked', response: z.object({ hosts: z.array(hubHost) }) },
  'GET /hosts/:id': { tags: ['Hub'], summary: 'One host', response: hubHost },
  'POST /hosts/:id/rename': { tags: ['Hub'], summary: 'Rename a host', body: z.object({ name: z.string() }), response: hubHost },
  'POST /hosts/:id/remove': { tags: ['Hub'], summary: 'Forget a host and drop its link; it must enroll again', response: ok },
  'GET /hosts/:id/api/*': { tags: ['Hub proxy'], summary: 'A GET on the host', description: proxyDescription },
  'POST /hosts/:id/api/*': { tags: ['Hub proxy'], summary: 'A POST on the host', description: proxyDescription },
  'GET /hosts/:id/ws': {
    tags: ['Hub proxy'],
    summary: 'The host\'s `/ws`, through its link (WebSocket)',
    description: 'Same frames as the host\'s `/ws`. Messages that change something need the host\'s `write` permission; terminals need `exec`. Closes with 4503 when the host goes offline.',
    websocket: true,
  },
  'GET /hosts/:id/queue': {
    tags: ['Hub queue'],
    summary: 'What waits for a host, and the last orders settled',
    response: z.object({ items: z.array(queueItem) }),
  },
  'POST /hosts/:id/queue': {
    tags: ['Hub queue'],
    summary: 'Queue an order for a host',
    description: 'Delivered at once if the host is online, else when it reconnects, oldest first. A message is valid 24 h and fails if its session is gone; a new session waits until cancelled (7 days); the latest update replaces older ones.',
    body: z.discriminatedUnion('kind', [
      z.object({ kind: z.literal('message'), sessionId: z.string(), text: z.string().optional(), images: z.array(z.object({ media_type: z.string(), data: z.string() })).optional() }),
      z.object({ kind: z.literal('session.create'), session: z.record(z.string(), z.unknown()).describe('The body of the host\'s `POST /sessions`.') }),
      z.object({ kind: z.literal('update') }),
    ]),
    response: queueItem,
    status: 202,
  },
  'POST /hosts/:id/queue/:qid/cancel': {
    tags: ['Hub queue'],
    summary: 'Cancel an order that is still waiting',
    response: queueItem,
  },
  'GET /sessions': {
    tags: ['Hub sessions'],
    summary: 'Every host\'s sessions, with `hostId`',
    query: z.object({
      hostId: z.string().optional().describe('Only this host (id or name).'),
      status: z.enum(['open', 'archived']).optional(),
      q: z.string().optional().describe('Name or folder contains this.'),
    }),
    description: 'From the last list each host reported (it sends one on every link and after every change), so the sessions of an offline host still show, with `hostStatus`.',
    response: z.object({
      sessions: z.array(z.record(z.string(), z.unknown())),
      hosts: z.array(z.object({ id: z.string(), name: z.string(), status: z.string(), sessionsUpdatedAt: z.number().nullable() })),
    }),
  },
  'GET /sessions/:host/:id': {
    tags: ['Hub sessions'],
    summary: 'One session (`:host` is the host id or name)',
    description: 'Live from the host when it is online; from its last report (`stale: true`) when not.',
    response: z.record(z.string(), z.unknown()),
  },
  'GET /sessions/:host/:id/messages': {
    tags: ['Hub sessions'],
    summary: 'A session\'s latest messages',
    query: z.object({ limit: z.coerce.number().optional().describe('1–500, default 50.'), before: z.coerce.number().optional().describe('Messages before this sequence number.') }),
  },
  'POST /sessions': {
    tags: ['Hub sessions'],
    summary: 'Start a session on a host',
    description: 'Queued (202) while the host is offline; created when it returns. `message` is sent as the first message when the host is online.',
    body: z.object({
      host: z.string().describe('Host id or name.'),
      cwd: z.string(),
      name: z.string().optional(),
      provider: z.string().optional().describe('claude (default), codex, opencode, antigravity.'),
      model: z.string().nullable().optional(),
      permissionMode: z.string().optional(),
      message: z.string().optional(),
    }),
    status: 201,
  },
  'POST /sessions/:host/:id/messages': {
    tags: ['Hub sessions'],
    summary: 'Send a message to a session (queued while its host is offline)',
    body: z.object({ text: z.string().optional(), images: z.array(z.object({ media_type: z.string(), data: z.string() })).optional() }),
  },
  'POST /sessions/:host/:id/stop': { tags: ['Hub sessions'], summary: 'Stop the running turn' },
  'POST /sessions/:host/:id/resume': { tags: ['Hub sessions'], summary: 'Resume a stopped session' },
  'POST /sessions/:host/:id/archive': { tags: ['Hub sessions'], summary: 'Archive (hide; reversible)' },
  'POST /sessions/:host/:id/unarchive': { tags: ['Hub sessions'], summary: 'Bring an archived session back' },
  'POST /sessions/:host/:id/rename': { tags: ['Hub sessions'], summary: 'Rename', body: z.object({ name: z.string() }) },
  'POST /sessions/:host/:id/delete': {
    tags: ['Hub sessions'],
    summary: 'Delete permanently',
    query: z.object({ purge: z.string().optional().describe('`1` also deletes the history on disk.') }),
  },
  'POST /devices/api-keys': {
    tags: ['Hub'],
    summary: 'Create an API key for scripts (a device of kind `api`)',
    description: 'The token is shown once; use it as `Authorization: Bearer <token>`. Revoke with `POST /devices/:id/revoke`.',
    body: z.object({ name: z.string() }),
    response: z.object({ deviceId: z.string(), token: z.string(), note: z.string() }),
    status: 201,
  },
  'GET /search': {
    tags: ['Hub aggregates'],
    summary: 'Search the transcripts of every online host',
    query: z.object({ q: z.string().optional(), status: z.string().optional() }),
    response: z.object({
      results: z.array(z.record(z.string(), z.unknown())),
      errors: z.array(z.object({ hostId: z.string(), error: z.string().optional() })),
    }),
  },
  'GET /events': {
    tags: ['Hub aggregates'],
    summary: 'The hub\'s event stream (server-sent events)',
    description: 'Each event is `{ type, hostId, data, at }`: `host.status`, `queue`, and what hosts report (`sessions`, `approval.requested`, `approval.resolved`, `turn.complete`). Starts with every host\'s status. `?hostId=` follows one host.',
    query: z.object({ hostId: z.string().optional() }),
  },
  'GET /hub/device-keys': {
    tags: ['Hub exec'],
    summary: 'Public keys of the live devices (what hosts may trust for signed exec)',
    response: z.object({ devices: z.array(trustedDevice) }),
  },
  'GET /approvals': {
    tags: ['Hub exec'],
    summary: 'Command requests and their state, newest first',
    response: z.object({ approvals: z.array(z.record(z.string(), z.unknown())) }),
  },
  'POST /approvals': {
    tags: ['Hub exec'],
    summary: 'Ask to run a command on a host (it waits for a device\'s signature)',
    description: 'Valid one hour. The response carries `approval` (the signed fields) and `message` (the exact text to sign). Devices get a push.',
    body: z.object({ hostId: z.string(), cmd: z.string(), cwd: z.string().nullable().optional() }),
    response: z.record(z.string(), z.unknown()),
    status: 201,
  },
  'POST /approvals/:id/approve': {
    tags: ['Hub exec'],
    summary: 'Approve with this device\'s signature of `message`',
    description: 'Checked against the key the device enrolled with, then queued for the host, which checks it again against the devices it trusts.',
    body: z.object({ signature: z.string() }),
    response: z.record(z.string(), z.unknown()),
  },
  'POST /approvals/:id/deny': { tags: ['Hub exec'], summary: 'Deny a command request', response: z.record(z.string(), z.unknown()) },
  'GET /hub/voice': {
    tags: ['Hub'],
    summary: 'Voice settings for devices: the Deepgram key, model and language',
    description: 'Devices dictate straight to Deepgram with it; null when the hub has no `CODIBY_DEEPGRAM_API_KEY`.',
    response: z.object({ deepgram: z.object({ apiKey: z.string(), model: z.string(), language: z.string() }).nullable() }),
  },
  'GET /memories': {
    tags: ['Hub memory'],
    summary: 'The shared memory: list, filter and search',
    description: 'Pinned first, then the latest changed; with `q`, the best match first (any of its words, accents and case ignored).',
    query: z.object({
      q: z.string().optional(),
      scope: z.enum(['general', 'project']).optional(),
      project: z.string().optional().describe('Id, name or alias; 404 when there is none.'),
      projectKey: z.string().optional().describe('Like `project`, but an unknown one just has no memories.'),
      includeGeneral: z.string().optional().describe('`true`: with a project, the general memories too.'),
      kind: memoryKind.optional(),
      tag: z.string().optional(),
      pinned: z.string().optional().describe('`true` or `false`.'),
      deleted: z.enum(['no', 'only', 'any']).optional().describe('Default `no`; `only` is the trash.'),
      updatedSince: z.string().optional().describe('Changed at or after this time (ms). With `deleted=any`, what a copy needs to catch up.'),
      limit: z.string().optional().describe('Default 50, at most 1000.'),
      offset: z.string().optional(),
    }),
    response: z.object({ memories: z.array(memory), total: z.number() }),
  },
  'POST /memories': {
    tags: ['Hub memory'],
    summary: 'Save a memory, general or about a project',
    description: 'General without `project` or `projectKey`. One that already says the same in the same place is refreshed (`existed: true`). Passwords, keys and card numbers are refused with 422.',
    body: z.object({
      content: z.string().describe('At most 2000 characters.'),
      project: z.string().optional().describe('An existing project: id, name or alias.'),
      source: z.object({ host: z.string().optional(), session: z.string().optional(), provider: z.string().optional() }).optional(),
      ...memoryFields,
    }),
    response: z.object({ memory, existed: z.boolean() }),
    status: 201,
  },
  'GET /memories/:id': { tags: ['Hub memory'], summary: 'One memory, deleted or not', response: memory },
  'POST /memories/:id/update': {
    tags: ['Hub memory'],
    summary: 'Change a memory',
    description: 'Only the fields given change. `project: null` makes it general. 409 while it is deleted.',
    body: z.object({ content: z.string().optional(), project: z.string().nullable().optional(), ...memoryFields }),
    response: memory,
  },
  'POST /memories/:id/delete': { tags: ['Hub memory'], summary: 'Delete a memory (it can be restored)', response: memory },
  'POST /memories/:id/restore': { tags: ['Hub memory'], summary: 'Bring a deleted memory back', response: memory },
  'POST /memories/:id/erase': { tags: ['Hub memory'], summary: 'Erase a deleted memory for good', description: '409 unless it is deleted already.', response: ok },
  'GET /memory-projects': { tags: ['Hub memory'], summary: 'The projects that memories are about', response: z.object({ projects: z.array(memoryProject) }) },
  'POST /memory-projects': {
    tags: ['Hub memory'],
    summary: 'Create a project by hand',
    description: 'Seldom needed: saving with `projectKey` creates it. 409 when the name or an alias is taken.',
    body: z.object({ name: z.string(), aliases: z.array(z.string()).optional() }),
    response: memoryProject,
    status: 201,
  },
  'POST /memory-projects/:id/update': {
    tags: ['Hub memory'],
    summary: 'Rename a project or set its aliases',
    body: z.object({ name: z.string().optional(), aliases: z.array(z.string()).optional() }),
    response: memoryProject,
  },
  'POST /memory-projects/:id/merge': {
    tags: ['Hub memory'],
    summary: 'Move a project\'s memories and aliases into another',
    body: z.object({ into: z.string().describe('The project that stays: id, name or alias.') }),
    response: memoryProject,
  },
  'POST /memory-projects/:id/delete': { tags: ['Hub memory'], summary: 'Delete a project that holds no memories', response: ok },
  'GET /hub/push': {
    tags: ['Hub push'],
    summary: 'Whether the hub can push, and to how many devices',
    response: pushStatusSchema,
  },
  'POST /hub/push/register': {
    tags: ['Hub push'],
    summary: 'Register (or clear, with null) this device\'s FCM token',
    description: 'The hub then pushes every host\'s permission requests, their answers and finished turns to it, with `host` set to the `hostId`.',
    body: z.object({ fcmToken: z.string().nullable(), platform: z.enum(['android', 'ios']).optional() }),
    response: pushStatusSchema,
  },
  'POST /hub/push/test': {
    tags: ['Hub push'],
    summary: 'Send a test push to every registered device',
    response: pushStatusSchema.extend({ sent: z.number(), failed: z.number() }),
  },
  'POST /hub/push/firebase': {
    tags: ['Hub push'],
    summary: 'Set the Firebase service account (its JSON as the body)',
    description: 'Only from a shell on the hub; `CODIBY_FIREBASE_SERVICE_ACCOUNT` takes precedence when set.',
    response: pushStatusSchema,
  },
  'GET /hosts/:id/rtc': {
    tags: ['Hub P2P'],
    summary: 'Signalling for a direct WebRTC channel to a host (WebSocket)',
    description: 'The hub first sends `{t:"session", sid, hostId}`. The device then sends `{t:"offer", sdp, sig}` (sig: its Ed25519 signature of `codiby-rtc:v1\\n<hostId>\\n<sid>\\n<fingerprint>`… with the session id the hub assigns; see link/dc-codec.ts) and `{t:"candidate", candidate, mid}`; it gets `answer` (signed by the host key), `candidate`, `error` and `close`. The data channel then carries link frames.',
    websocket: true,
  },
  'GET /hosts/:id/api/dictation/ws': {
    tags: ['Hub proxy'],
    summary: 'The host\'s composer dictation (WebSocket): PCM16 in, live transcript out',
    description: 'Same protocol as the host\'s `/dictation/ws` (`?sample_rate=`). Needs the host\'s read permission and Deepgram configured on it.',
    websocket: true,
  },
  'GET /hosts/:id/api/phone/ws': {
    tags: ['Hub proxy'],
    summary: 'Phone access on the host (WebSocket): the phone takes commands from the host\'s agents',
    description: 'Same protocol as the host\'s `/phone/ws` (integrations/phone.ts): the phone sends `hello` with its capabilities and answers `command` frames with `result`.',
    websocket: true,
  },
  'GET /hub/ice': {
    tags: ['Hub P2P'],
    summary: 'ICE servers for a direct channel: STUN, and TURN with one-day credentials when the hub has coturn',
    response: z.object({ iceServers: z.array(z.object({ urls: z.union([z.string(), z.array(z.string())]), username: z.string().optional(), credential: z.string().optional() })) }),
  },
  'GET /hosts/:id/api/ws': {
    tags: ['Hub proxy'],
    summary: 'Same as `/hosts/{id}/ws` (WebSocket)',
    description: 'For clients that build `<api base>/ws` from a host\'s `/hosts/{id}/api` base.',
    websocket: true,
  },
  'GET /hosts/:id/tcp': {
    tags: ['Hub proxy'],
    summary: 'Raw TCP port tunnel to loopback on the host (WebSocket)',
    description: 'Carries binary TCP frames to `127.0.0.1:<port>` on the host (hub equivalent of `ssh -L`). Requires the host\'s `control` permission.',
    query: z.object({ port: z.coerce.number().int().min(1).max(65535).describe('Loopback port on the target host.') }),
    websocket: true,
  },
  'GET /hosts/:id/shell': {
    tags: ['Hub proxy'],
    summary: 'Ephemeral remote shell or command execution on the host (WebSocket)',
    description: 'Opens an interactive PTY (no `cmd` or `tty=1`) or a piped command (`cmd` with tagged stdout/stderr) on the host. Requires the host\'s `control` permission.',
    query: z.object({
      cwd: z.string().optional().describe('Working directory on the host.'),
      cols: z.coerce.number().int().optional(),
      rows: z.coerce.number().int().optional(),
      cmd: z.string().optional().describe('Command to execute; omit for an interactive login shell.'),
      tty: z.string().optional().describe('`1` forces a PTY when `cmd` is given.'),
    }),
    websocket: true,
  },
  'GET /hosts/:id/xfer': {
    tags: ['Hub proxy'],
    summary: 'Streaming file transfer and incremental sync on the host (WebSocket)',
    description: 'Powers `codiby cp` and `codiby sync` over the hub link with binary streaming and SHA-256 manifests. Read operations need `read`; mutations need `write`.',
    websocket: true,
  },
};

const linkStatus = z.object({
  linked: z.boolean().describe('Enrolled with a hub.'),
  connected: z.boolean().describe('The link is up right now.'),
  hubUrl: z.string().nullable(),
  hostId: z.string().nullable(),
  permissions: hostPermissions,
  lastError: z.string().nullable(),
});

const execApproval = z.object({ hostId: z.string(), cmd: z.string(), cwd: z.string(), expiresAt: z.number(), nonce: z.string() });

/** Routes every host bridge serves to manage its own link. */
export const hostLinkDocs: RouteDocs = {
  'POST /hub/exec': {
    tags: ['Hub link'],
    summary: 'Run a command signed on one of the owner\'s devices',
    description: 'Runs only if the approval names this host, has not expired or been used, and is signed (Ed25519 over `codiby-exec:v1\\n<hostId>\\n<cwd>\\n<expiresAt>\\n<nonce>\\n<cmd>`) by a device in `trustedDevices`, and `exec` is allowed in codiby --setup. Answers 403 otherwise, whoever sent it.',
    body: z.object({ approval: execApproval, deviceId: z.string(), signature: z.string() }),
    response: z.object({ ok: z.boolean(), exitCode: z.number().nullable(), stdout: z.string(), stderr: z.string(), timedOut: z.boolean() }),
    scope: 'exec',
  },
  'GET /hub/trust': { tags: ['Hub link'], summary: 'Devices whose signature this host accepts for commands', response: z.object({ devices: z.array(trustedDevice) }) },
  'POST /hub/trust/refresh': {
    tags: ['Hub link'],
    summary: 'Trust the hub\'s current device keys',
    description: 'For the owner on this machine after enrolling another phone: a compromised hub cannot change what a host trusts on its own.',
    response: z.object({ devices: z.array(trustedDevice) }),
    scope: 'local',
  },
  'GET /hub': { tags: ['Hub link'], summary: 'This bridge\'s link to a hub', response: linkStatus },
  'POST /hub/link': {
    tags: ['Hub link'],
    summary: 'Enroll with a hub using a host code and connect',
    description: 'Generates the host key if needed, redeems the code at the hub and starts the link. 502 when the hub refuses or cannot be reached.',
    body: z.object({ hubUrl: z.string().url(), code, name: z.string().optional(), permissions: hostPermissions.optional() }),
    response: linkStatus,
    scope: 'local',
  },
  'POST /hub/unlink': { tags: ['Hub link'], summary: 'Drop the link and forget the hub', response: linkStatus, scope: 'local' },
  'POST /hub/permissions/update': {
    tags: ['Hub link'],
    summary: 'Change what the hub may do on this bridge',
    description: 'Takes effect at once and is reported to the hub.',
    body: hostPermissions.partial(),
    response: linkStatus,
    scope: 'local',
  },
};

