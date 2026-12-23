# Codiby Hub

Status: **phases 1–6 implemented**. What follows is the reference, with the
"as built" notes where the implementation differs from the first plan.
This is the reference plan for the hub; update it as decisions change.

## Goal

One always-on server (the **hub**, on a VPS) that every Codiby host connects
to, so that:

- the Android app talks to a single address and sees every machine (Mac,
  Windows/WSL, ryzen9…);
- the Codiby Agent runs on the hub and can manage the other hosts through MCP
  tools (sessions, updates, restarts, and commands with prior approval);
- no host exposes a port to the internet;
- devices can still talk directly to a host (P2P over WebRTC) when they can
  reach it, with the hub only introducing them.

```
Android ──────► Hub (VPS, role=hub) ◄────── Mac bridge (outbound link)
   │             agent, inventory,   ◄────── Windows/WSL bridge
   │             queue, push, audit  ◄────── ryzen9 bridge
   └── WebRTC (phase 5) ──────────────────► any host, directly
```

## Decisions

| Topic | Decision |
|---|---|
| Hub location | A VPS, deployed with Dokploy (Docker), DNS on Cloudflare. TLS terminates at Traefik. |
| Hub software | The same `packages/core` bridge with `CODIBY_ROLE=hub`. Docker is for the hub only; hosts keep running natively (launchd/systemd) because they need the user's files and CLIs. |
| Agent provider on the hub | Claude Code with the user's subscription, logged in through `claude setup-token`, stored on a volume. |
| Native app (Mac) | Keeps talking to its local bridge; that bridge links to the hub. Other hosts are reached through the hub (later phase). |
| ryzen9 | Becomes a regular host; its Cloudflare Tunnel is retired. |
| `exec` | Allowed only with a prior approval signed on the phone. |
| Offline hosts | Orders are queued and delivered on reconnect, if still valid. Defaults: 24 h for queued messages, 1 h for `exec` approvals. |
| P2P | WebRTC (data channels), hub as signalling, Google STUN, coturn on the VPS as TURN, hub relay as last resort. |
| Installer | Interactive (`codiby --setup`, built on `@clack/prompts`), with flags for unattended installs. |
| Hub in phase 1 | Serves only `/health`, `/docs`, `/hub/*`, `/hosts/*` and `/devices`: no sessions or agents of its own until phase 3. |
| Android | Talks only to the hub from phase 1: the manual host list is gone (moved up from phase 6). Enrollment by QR (`react-native-camera-kit`), the `codiby://hub` link, or typing the code. |
| Device key | Generated on the phone at enrollment (`@noble/curves`), kept with the token in the Keychain; only the public key reaches the hub. Used for signed `exec` in phase 4. |

## Identities

| Who | Credential | How it is obtained |
|---|---|---|
| Owner | — | The first hub start prints a one-time bootstrap code (and QR). |
| Device (Android, native app) | Device token + Ed25519 key pair | The first device redeems the bootstrap code; later devices are added from an enrolled one. |
| Host (each bridge) | Ed25519 key pair (`~/.codiby/hub-key.pem`); the hub stores the public key | `codiby --setup` redeems a host code; the hub assigns a `hostId`. |

Codes are 8 characters shown as `ABCD-EFGH` (no 0/O/1/I/L), single-use, valid
10 minutes, stored hashed. The bootstrap QR holds
`codiby://hub?url=<hub>&code=<code>`; the hub prints one at every start while
no device is enrolled, and `codiby --setup` on the hub prints a fresh one.
Revoking a device token or a host key takes effect immediately.

## Host permissions

Each host decides what the hub may do; the hub cannot override it.

| Level | Allows | Default |
|---|---|---|
| `read` | Sessions, messages, status | on |
| `write` | Create sessions, send messages, answer agent permission requests | on |
| `control` | Update / restart the bridge | on |
| `terminals` | Interactive PTY terminals over the hub | on |
| `exec` | Arbitrary commands | with prior approval only |

Every route gets a `scope` in its `RouteDoc` (read / write / control / exec /
local), so a request arriving through the hub is checked against the host's
permissions from the same metadata that already drives validation and the
OpenAPI spec (`x-codiby-scope`). GET defaults to `read` and the rest to
`write`; `local` routes (pairing, tunnels, the vault, the hub link itself,
anything behind `local-ui` or `loopback`) are never reachable through the hub.
On the proxied `/ws`, each message type has its own scope
(`link/ws-scope.ts`): terminals use the `terminals` permission (default on,
can be disabled per host in `config.json`).

### Signed `exec`

1. The agent asks to run `cmd` on host X.
2. The approval reaches the phone with the exact command, host and folder.
3. On approval, the phone signs `{hostId, cmd, cwd, expiresAt, nonce}` with
   its device key.
4. The host verifies the signature against the device keys it trusts and only
   then runs the command.

A compromised hub can read and write sessions but cannot run commands on a
host, because it cannot sign as the phone.

As built (phase 4): the signed text is
`codiby-exec:v1\n<hostId>\n<cwd>\n<expiresAt>\n<nonce>\n<cmd>`; the phone
builds it from the fields it shows. Requests live in `hub_approvals`
(`/approvals`), approved ones travel as `exec` queue orders to the host's
`POST /hub/exec`. A host trusts the device keys the hub listed when it
enrolled (`config.json` `trustedDevices`); `POST /hub/trust/refresh` on the
host (owner, local) takes the hub's current ones after a new phone. Nonces are
single-use. `exec` covers signed commands only; interactive terminals are
controlled separately by the `terminals` permission.

## Host ↔ hub link (`WS /hub/link`)

Authentication: the hub sends `{t:"challenge", nonce}`; the host answers
`{t:"auth", hostId, ts, sig}` with an Ed25519 signature of
`nonce | hostId | ts` (rejected if `ts` is more than 60 s off); then
`hello {version, protocolVersion, permissions, providers, sessionsSummary}`.

Frames are JSON (binary as base64, at most 1 MB per frame, larger payloads
chunked):

| Frame | Fields | Direction |
|---|---|---|
| `http.request` | `id, method, path, query, headers` (allowlist), `body?` | hub → host |
| `http.response`, `http.chunk` | `id, status, headers` / `id, data, end` | host → hub |
| `http.cancel` | `id`: the device left; the host stops streaming | hub → host |
| `ws.open`, `ws.data`, `ws.close` | `ch, path, query` / `ch, data, binary, b64?, more?` / `ch, code` | both |
| `permissions` | the host changed what it grants | host → hub |
| `credit` | `ch, bytes` (256 KB window per channel) | both |
| `event` | session state, permission requests, turns finished | host → hub |
| `command`, `command.result` | control / exec actions, idempotent `commandId` | hub → host → hub |
| `ping`, `pong` | every 20 s; offline after 60 s without an answer | both |

On the host, `http.request` runs in-process through the bridge's own
`app.fetch` (no network hop), and `ws.*` frames attach to the existing
WebSocket handlers through an adapter that mimics Bun's socket. The host
reconnects with exponential backoff and receives its queue on `welcome`. A
host with an old `protocolVersion` is marked "needs update" and only accepts
`host_update`.

## Offline queue

| Order | Delivered on reconnect if |
|---|---|
| Message to a session | the session still exists and it is younger than 24 h |
| Create a session | nobody cancelled it |
| `update` / `restart` | deduplicated (latest wins); dropped if the host is already on that version |
| `exec` | the signed approval has not expired; otherwise the approval is requested again |
| Agent-originated orders | optionally, the agent confirms they are still needed |

The queue of each host is visible and cancellable from the app. Wake-on-LAN
through another host on the same network is a later option.

As built (phase 2): orders are `message`, `session.create` and `update`
(no `restart` route exists on hosts yet; `exec` comes in phase 4). Each goes
over the link as a plain request with `x-codiby-command-id`; the host keeps
its answer in `hub-commands.json`, so a delivery cut off mid-way is retried
without running twice. A `POST /sessions/:id/messages` through the proxy to an
offline host is queued and answers 202 `{ queued: true }`.

## Push from the hub

The hub pushes every host's permission requests, their answers and finished
turns through FCM (`hub/push.ts`), with the hosts' payload format and `host`
set to the `hostId`. Devices register their token with
`POST /hub/push/register`. The Firebase service account comes from
`CODIBY_FIREBASE_SERVICE_ACCOUNT` (Dokploy env) or a file set with
`POST /hub/push/firebase` from a shell on the hub.

## Hub API (devices)

GET and POST only, like the rest of the bridge API. All behind a `device`
gate (`Authorization: Bearer <device token>`).

| Group | Routes |
|---|---|
| Hosts | `GET /hosts`, `GET /hosts/:id`, `POST /hosts/:id/rename`, `/remove`, `/update`, `/restart` |
| Queue | `GET /hosts/:id/queue`, `POST /hosts/:id/queue/:qid/cancel` |
| Proxy | `GET\|POST /hosts/:id/api/*`, `WS /hosts/:id/ws` (also `/hosts/:id/api/ws`) (503 `{offline:true}` while offline in phase 1; request bodies up to 512 KB) |
| Aggregates | `GET /sessions` (every host, with `hostId`; offline hosts from their last report), `GET /search`, `GET /events` (SSE) |
| Push | `GET /hub/push`, `POST /hub/push/register`, `/test`, `/firebase` (loopback) |
| Approvals | `GET /approvals`, `POST /approvals/:id/approve` (with signature), `/deny` |
| Devices | `GET /devices`, `POST /hub/devices/enroll`, `POST /devices/:id/revoke` |
| Enrollment | `POST /hub/codes`, `POST /hub/enroll` (used by hosts), `WS /hub/link`, `POST /hub/bootstrap` (loopback only) |
| Audit | `GET /audit?hostId=&since=` |

On each host bridge: `GET /hub` (link status), `POST /hub/link` (redeem a
code), `POST /hub/unlink`, `POST /hub/permissions/update`.

## Agent MCP tools (on the hub)

| Tool | Level | Notes |
|---|---|---|
| `hosts_list`, `host_status` | read | online/offline, version, permissions |
| `host_sessions`, `host_session_read` | read | |
| `host_session_spawn`, `host_session_send`, `host_session_stop` | write | queued when the host is offline |
| `host_permission_respond` | write | answer a permission request of an agent on that host |
| `host_update`, `host_restart` | control | go through the agent's approval policy |
| `host_exec` | exec | always creates a signed approval; never runs directly |
| `host_queue`, `host_queue_cancel` | write | |
| `route_request` | read | picks the host and project for a request (replaces the Android direct-chat routing) |

The host inventory and status are injected into the agent's prompt.

As built (phase 3): with `CODIBY_HUB_AGENT=1` the hub container runs the
agent in its own bridge on `127.0.0.1:3112` (`docker/hub/start.sh`, data in
`/data/agent`). On first start it enrolls with the hub as a device (no
signing key) for the host tools, and as a host so the phone chats with it
through the hub like with any machine. Tools live in `agent/hosts/`; reads are
allowed, session work runs without asking, answering another session's
permission request and `host_update` ask, and `host_exec` only files a
signed-exec request. `host_restart` is not there: hosts have no restart route.

## P2P (WebRTC)

1. A device asks the hub to reach host X directly.
2. The hub relays the WebRTC offer/answer and ICE candidates over the device's
   connection and the host's link; it never sees the payload.
3. Both sides use STUN (`stun:stun.l.google.com:19302`) to find their public
   address; coturn on the VPS relays when NAT traversal fails (common on
   mobile carriers).
4. The data channel carries the same frames as the hub link, so clients only
   switch transport.

Each side signs its DTLS fingerprint with its device/host key in the
signalling messages, so a compromised hub cannot sit in the middle.

Attempt order: same LAN → STUN → TURN (coturn) → relay through the hub.

Libraries: `react-native-webrtc` on Android; `node-datachannel`
(libdatachannel) in the bridge. The spike confirmed 0.33.7 under Bun 1.4.4 on
macOS arm64 (call `cleanup()` on exit; prebuilds for linux-x64 glibc ≥ 2.30).

As built (phase 5): devices signal over `WS /hosts/:id/rtc` (the hub first
sends `{t:"session", sid}`) and the hub relays `rtc.*` frames on the host's
link; `GET /hub/ice` gives STUN and, with `CODIBY_TURN_URLS` and
`CODIBY_TURN_SECRET`, TURN credentials (coturn REST, one day). Each side
signs `codiby-rtc:v1\n<hostId>\n<sid>\n<DTLS fingerprint>`; hosts only accept
devices they trust. The data channel carries link frames, fragmented to fit
(`link/dc-codec.ts`), served by the same `FrameServer` as the hub link. The
app routes a host's requests and `/ws` over the channel while it is up and
falls back to the hub otherwise. The prebuilt `.node` ships in
`node_modules/@node-datachannel/<platform>` next to `server.js`. coturn is an
optional compose service (`COMPOSE_PROFILES=turn`, host network, UDP 3478 and
49160–49200).

## Installer (`codiby --setup`)

`install.sh` prepares Bun and runs `bun scripts/setup.ts`:

1. Role: hub or host.
2. Agents to enable (Claude Code, Codex, OpenCode, Antigravity): detect, offer
   to install, log in (the CLI's headless flow, or an API key when it has
   none), test, and save the list to `~/.codiby/config.json` (`providers`).
   The bridge only offers enabled agents.
3. Hub: domain, agent provider for the Codiby Agent, optional channels
   (Telegram, WhatsApp), bootstrap code with a QR in the terminal.
4. Host: hub URL, link code, permissions.
5. Service: launchd/systemd on hosts (Dokploy runs the hub), then a health and
   link check.

`codiby --setup` re-runs it. `install.sh` runs it on a first install or when
given setup flags (`--skip-setup` to never), and `--check` after restarting
the service. Every answer has a flag for unattended installs, e.g.
`install.sh --yes --role host --providers claude,codex --hub https://hub… --code ABCD-EFGH --permissions read,write,control`.
Without a TTY it never prompts.

## Hub deployment (Dokploy)

- Image: `oven/bun`, the bundled `server.js`, the Claude Code CLI.
- Volumes: `/data` (`CODIBY_DATA_DIR`: database, keys, config, queue) and
  `/root/.claude` (the `setup-token` credential).
- Env: `CODIBY_ROLE=hub`, `CLAUDE_UI_HOST=0.0.0.0`; healthcheck on `/health`.
- Traefik terminates TLS for the hub's domain on Cloudflare DNS (enable
  WebSockets if the record is proxied).
- `CODIBY_HUB_URL` is the public address that goes into the bootstrap QR.
- First run: read the bootstrap code and QR in the logs, or open the container
  terminal in Dokploy and run `codiby --setup`.
- Phase 5 adds a `coturn` service next to it.

## Code layout

| Path | Contents |
|---|---|
| `packages/core/main.ts` | Entry of the bundle: the hub (`hub/server.ts`) or the host bridge (`index.ts`) |
| `packages/core/hub/` | Hub role: store, enrollment, link registry and proxy transport, the hub process |
| `packages/core/api/routes/hub.ts`, `hosts-proxy.ts`, `hub-link.ts` | The hub's routers, and the host's `/hub` routes |
| `packages/core/link/` | Shared protocol and keys; host side: link client, reconnection, local execution of hub requests |
| `packages/core/api/scope.ts` | Route scopes against a host's permissions |
| `packages/core/config/node.ts` | `~/.codiby/config.json`: `{ role, providers, hub: { url, hostId }, permissions, publicUrl }` |
| `packages/mobile/src/config/hub.ts` | Android: enrollment, device key, Keychain, hub API |
| `scripts/setup.ts` | The interactive installer |
| `docker/hub/` | `Dockerfile` and an example `compose.yaml` for Dokploy |

Hub tables (drizzle, SQLite): `hub_hosts` (id, name, publicKey, permissions,
version, protocolVersion, status, lastSeenAt), `hub_devices` (id, name, kind,
tokenHash, publicKey, createdAt, revokedAt), `hub_codes` (codeHash, kind,
expiresAt, usedAt), `hub_audit` (at, actor, hostId, action, detail); the queue
queue is `hub_queue`, and `hub_host_sessions` keeps each host's last session
list.

## Phases

| Phase | Delivers | Done when |
|---|---|---|
| 1. Minimal hub | Hub role and Docker image, `codiby setup`, enrollment, signed link, `GET /hosts`, HTTP/WS proxy; Android connects only to the hub (QR enrollment, host picker) | From the Android, connected only to the hub, you open a session on the Mac and on Windows and chat live, with no open ports on either |
| 2. Queue and events | Queue with validity rules, host events, aggregates (`/sessions`, `/events`), push from the hub | A message to a powered-off host is delivered when it comes back |
| 3. Managing agent | Codiby Agent on the hub, host MCP tools, `route_request` | "Open a session on my Windows in repo X" from Telegram works |
| 4. Signed exec | Device keys, signed approvals, host-side verification, audit | An `exec` without a valid phone signature is refused by the host even when it comes from the hub |
| 5. P2P | Spike (`node-datachannel` in Bun, `react-native-webrtc`), signalling on the hub, direct transport, coturn, automatic fallback | The Android reaches the Mac directly on the same LAN and through STUN/TURN outside it |
| 6. Cleanup | Native app reaches other hosts through the hub; remove SSH pairing, `/peer/*` and the mobile server list | No host exposes a port to the internet |

As built (phase 6): a linked host asks the hub over its link for a device
token for its own desktop app (`device.request`, kind `native`, one per
host). The bridge then lists the hub's other hosts as remotes `hub_<hostId>`
with write coordination; acquiring one starts a local proxy to the hub, so the
macOS app, project sync and cross-host MCP tools use them like SSH remotes.
Bridge-to-bridge calls go to `/hub/peer/projects` and `/hub/peer/tools`. SSH
pairing and the loopback `/peer/*` routes are gone; plain SSH remotes and WSL
distros still open, without coordination. Retiring the Cloudflare tunnels on
the hosts is an operations step.

## Phase 1 tests

- Unit: link challenge/signature, frame codec, credit flow control.
- Integration: a hub and two hosts in temporary homes (`startTestBridge`):
  enroll, link, proxy `GET /sessions` and a `/ws` stream, drop a host and see
  it go offline.

## Memory

The hub keeps one memory for all the owner's agents (`hub/memory.ts`, tables
`hub_memory` and `hub_memory_projects`): short notes, general or about one
project.

- **Projects** are repositories, not folders. A host names one by its git
  remote (`projects/identity.ts`), so clones on different machines share their
  memories. The remote is an alias of the project; aliases can be edited and
  projects merged. A repository without a remote is a project of that machine.
- **Agents** on every linked host get `memory_save`, `memory_search`,
  `memory_update`, `memory_delete` and `memory_projects` in the codiby-code MCP
  (`mcp/hub-memory.ts`). Only deleting asks for approval.
- **Sessions** start with the general memories and their project's in the
  prompt, pinned ones first, from a copy each host refreshes every minute
  (`<CODIBY_DIR>/hub-memory.json`). It keeps working while the hub is away;
  saving and searching do not. The "share memory" setting turns it off.
- **REST**: `GET /memories` (filters, `q`, paging, trash), `POST /memories`,
  `/memories/:id/{update,delete,restore,erase}`, and `/memory-projects` with
  `update`, `merge` and `delete`. Any enrolled device may use it; for a panel or
  a script, `POST /devices/api-keys` gives a revocable key. `GET /events` sends
  a `memory` event on every change.

Text that looks like a password, key or card number is refused.
