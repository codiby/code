# Codiby Code — native shell (Rust + GPUI)

A native rewrite of the desktop UI with [GPUI](https://gpui.rs) via
[GPUI Kit](https://gpui-kit.com). It is a client of the same bridge server
the Electron app runs (`server.js`, port 3111): one WebSocket to `/ws`
carries sessions, preferences, history and live turns. Loopback needs no token.

The goal is visual parity with `packages/ui`: colours, sizes and fonts are the
values Tailwind computes in the running web UI (see `src/theme.rs`), and the
embedded Geist fonts are static instances of `packages/ui/public/fonts`.

## Run

The bridge must be running (the installed app or `./scripts/install.sh`).

```sh
cd packages/native
cargo run
```

`rust-toolchain.toml` pins Rust 1.100.1 (GPUI needs `str::trim_prefix`).
`CODIBY_PORT` overrides the port read from `~/.codiby/server.port`.

## Snapshot (visual comparison)

Renders the window offscreen to a PNG and exits — no screen-recording
permission needed:

```sh
CODIBY_SNAPSHOT=/tmp/native.png cargo run --features snapshot
# open a session first:
CODIBY_SNAPSHOT=/tmp/chat.png CODIBY_SNAPSHOT_SESSION=<session id> cargo run --features snapshot
# open a nav view (optionally selecting an Inbox row by id):
CODIBY_SNAPSHOT=/tmp/inbox.png CODIBY_SNAPSHOT_NAV=inbox cargo run --features snapshot
CODIBY_SNAPSHOT=/tmp/pr.png CODIBY_SNAPSHOT_NAV='inbox:pr:checks_failing:org/repo#1' cargo run --features snapshot
# put the right panel in a given state (`;`-separated):
#   tab=files|changes|notes|mcp  compare=uncommitted|branch  mcp_open
#   drawer=resources|agents  expand=<dir>  open=<file>  search=<query>  collapsed
CODIBY_SNAPSHOT_RIGHT="tab=changes;drawer=agents" CODIBY_SNAPSHOT=… CODIBY_SNAPSHOT_SESSION=… cargo run --features snapshot
# open a sidebar overlay (memory | skills | settings | usage), optionally picking inside it:
#   settings:appearance|keyboard|tab-groups|about  settings:project:<n>[:defaults|sessions]
#   memory:<project n>[:edit]  skills:<row n>
CODIBY_SNAPSHOT_MODAL=settings:appearance CODIBY_SNAPSHOT=/tmp/settings.png cargo run --features snapshot
```

## Layout

| File | What |
| --- | --- |
| `src/api.rs` | WebSocket thread, frame parsing, REST helpers |
| `src/tree.rs` | Sidebar tree, ported from `lib/project-scope.ts` + `lib/group-tree.ts` |
| `src/app.rs` | Main window: titlebar, sidebar, workspace (new-session stage, chat), statusbar |
| `src/ui.rs` | Shared pieces: icons, nav chips, badges |
| `src/theme.rs` | Design tokens |
| `src/views/activity.rs` | Per-session status, permissions, finished turns (lite subscriptions to every open session) |
| `src/views/inbox.rs` | Inbox, ported from `Inbox.tsx` + `lib/inbox.ts` |
| `src/views/overview.rs` | Overview, ported from `Overview.tsx` |
| `src/overlays/` | Sidebar footer overlays: Memory (`MemoryModal.tsx`), Skills (`SkillsModal.tsx`), Settings (`ProjectSettingsModal.tsx`), Usage popover (`UsagePopover.tsx`) |
| `src/right_panel/` | Right panel (`FileExplorer.tsx`): icon rail, Explorer tree, Changes, Search, Notes, MCP; read-only file preview; Resources / Agents drawers |

## Status

Ported: titlebar, sidebar (projects → folders → sessions, pins, ages,
expand/collapse), new-session stage, chat thread (Markdown, user bubbles,
thinking, tool calls), composer (send / interrupt), statusbar, Inbox (rows from
`/inbox` + live session state, tabs, sections, read/done, session inline with its
composer, Slack thread + reply, PR detail, hand-off to an agent), Overview (KPIs,
sparklines, usage chart, sessions by status).

Right panel: Explorer tree (lazy folders, git tints and badges, live
`file_changes` refresh), Changes list (Uncommitted / Branch), search in
files, session notes, MCP server list, read-only syntax-highlighted file
preview, Resources and Agents drawers. Not in it yet: file create / rename /
delete / context menu, staging and the diff view, image preview, resource
previews, the agent chat window, panel resizing, tab reordering.

Overlays: Memory (local host: user instruction files and project memories,
Markdown preview, edit / save / discard / delete, share-across-agents switch),
Skills (list, search, scope filters, edit / create / delete), Settings (General
toggles, session defaults, appearance, read-only keyboard shortcuts, per-project
identity / default model / sessions) and the Usage popover with the live sidebar
meter. Not in them yet: remote hosts and host sync in Memory, the Telegram /
voice / Tailscale / mobile / remotes / plugins / hooks / environment settings
pages, rebinding shortcuts, project permissions / env / MCP / hooks tabs.

Not yet:
pickers (model, effort, mode, host, folder), creating sessions, command
palette, terminals, permission prompts, light theme, remotes.
