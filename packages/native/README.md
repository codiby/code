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
# open the terminal pane: new (a fresh shell, killed after the shot) | first | <procId>,
# optionally typing into it ({enter}, {ctrl-c}, {up}… are keystrokes):
CODIBY_SNAPSHOT_TERMINAL=new CODIBY_SNAPSHOT_TERMINAL_KEYS='ls -G{enter}' CODIBY_SNAPSHOT=… CODIBY_SNAPSHOT_SESSION=… cargo run --features snapshot
# …then select cells (`row,col-row,col`), open find, or pop it out and save that window too:
#   CODIBY_SNAPSHOT_TERMINAL_SELECT=1,0-1,8  CODIBY_SNAPSHOT_TERMINAL_FIND=needle  CODIBY_SNAPSHOT_TERMINAL_DETACH=/tmp/detached.png
# or check pop out / dock / close / kill against the bridge (prints `cycle: PASS`):
#   CODIBY_SNAPSHOT_TERMINAL_CYCLE=1
# open a sidebar overlay (memory | skills | settings | usage), optionally picking inside it:
#   settings:appearance|keyboard|tab-groups|about  settings:project:<n>[:defaults|sessions]
#   memory:<project n>[:edit]  skills:<row n>
CODIBY_SNAPSHOT_MODAL=settings:appearance CODIBY_SNAPSHOT=/tmp/settings.png cargo run --features snapshot
# drag over the fixture thread and show the selection bar; the variants press R / C,
# drag across two messages, or double-click a word:
CODIBY_SNAPSHOT_THREAD=selection|selection-reply|selection-comment|selection-across|selection-word CODIBY_SNAPSHOT=… cargo run --features snapshot
# press every shortcut on the fixture thread and print the action each one reached:
CODIBY_LOG_ACTIONS=1 CODIBY_SNAPSHOT_THREAD=keys CODIBY_SNAPSHOT=… cargo run --features snapshot
# send from the new-session stage (empty folder: a direct chat) and draw the moment
# after Enter (<stem>-0/-1/-2.png); creates a real session and deletes it afterwards:
CODIBY_SNAPSHOT_NEWSEND='/tmp|Reply with the single word: ok|/path/pic.png' CODIBY_SNAPSHOT=/tmp/newsend.png cargo run --features snapshot
# the stage with a folder picked and its provider menu open:
CODIBY_SNAPSHOT_STAGE_CWD=/some/repo CODIBY_SNAPSHOT_MENU=provider CODIBY_SNAPSHOT=… cargo run --features snapshot
```

## Layout

| File | What |
| --- | --- |
| `src/api.rs` | WebSocket thread, frame parsing, REST helpers |
| `src/remotes.rs` | Remote bridges: `/remotes`, tunnels via the bridge's `/remote-tunnels`, one socket per remote, merged sessions and groups, `client_for` / `port_for` routing, host picker |
| `src/tree.rs` | Sidebar tree, ported from `lib/project-scope.ts` + `lib/group-tree.ts` |
| `src/app.rs` | Main window: titlebar, sidebar, workspace (new-session stage, chat), statusbar |
| `src/ui.rs` | Shared pieces: icons, nav chips, badges |
| `src/theme.rs` | Design tokens |
| `src/views/activity.rs` | Per-session status, permissions, finished turns (lite subscriptions to every open session) |
| `src/views/inbox.rs` | Inbox, ported from `Inbox.tsx` + `lib/inbox.ts` |
| `src/views/overview.rs` | Overview, ported from `Overview.tsx` |
| `src/terminal/` | Terminals wired to the bridge: PTY list / lifecycle, frames, pop-out windows, tab names (`mod.rs`); pane, tabs, collapsed bar and inline chat bubble (`view.rs`). Emulation and views come from `packages/terminal` (`codiby-terminal`) |
| `src/overlays/` | Sidebar footer overlays: Memory (`MemoryModal.tsx`), Skills (`SkillsModal.tsx`), Settings (`ProjectSettingsModal.tsx`), Usage popover (`UsagePopover.tsx`) |
| `src/layout.rs` | Resizable panes: sidebar width and collapse, right panel width, chat \| side split, card heights; drag capture; persisted in `~/.codiby/native-layout.json` under the web's localStorage keys |
| `src/spaces.rs` | Arc-style Spaces: per-project ambient shell tinting, Pinned vs. Today split (+ Clear with Undo), cross-Space activity badges, bottom switcher rail, titlebar Space switcher, tint customizer |
| `src/reply.rs` | Reply envelopes, inline `<codiby-quote>` tokens and quote lookup, ported from `lib/message-reply.ts`, `lib/inline-quote.ts`, `lib/quote-locate.ts` |
| `src/selection.rs` | What the thread's text runs report about the window selection and the quotes painted over them |
| `src/quote_ui.rs` | Selection bar (Copy · Reply · Comment), pending quotes above the composer, inline quote chips, quote highlights |
| `src/shortcuts.rs` | Keyboard shortcuts, the macOS menu bar, composer keys |
| `src/right_panel/` | Right panel (`FileExplorer.tsx`): icon rail, Explorer tree, Changes, Search, Notes, MCP; read-only file preview; Resources / Agents drawers |

## Status

Ported: titlebar, sidebar (projects → folders → sessions, pins, ages,
expand/collapse, drag to resize, collapse to the icon rail with the titlebar
toggle or ⌘B), pane resizing (right panel width, chat | browser / terminal /
file split, Explorer and Changes card grips; `CODIBY_SNAPSHOT_DRAG` drives a
drag in snapshot builds), new-session stage, chat thread (Markdown, user bubbles,
thinking, expandable tool calls with results), composer (send / interrupt,
model / effort / permission-mode selects), creating sessions from the
new-session stage (folder picker, `POST /sessions`), permission prompts and
AskUserQuestion, command palette (⌘K), git branch in the status bar, light
theme (follows `prefs.theme`), Board, Automations, Agent overview, Inbox (rows from
`/inbox` + live session state, tabs, sections, read/done, session inline with its
composer, Slack thread + reply, PR detail, hand-off to an agent), Overview (KPIs,
sparklines, usage chart, sessions by status).

Right panel: Explorer tree (lazy folders, git tints and badges, live
`file_changes` refresh), Changes list (Uncommitted / Branch), search in
files, session notes, MCP server list, read-only syntax-highlighted file
preview, Resources and Agents drawers. Not in it yet: file create / rename /
delete / context menu, staging and the diff view, image preview, resource
previews, the agent chat window, tab reordering.

Embedded browser (macOS, `codiby-webview` over WKWebView): `open_browser` /
`close_browser` / `focus_browser` and every `browser_request` action of the
bridge's `browser_*` tools, a tab strip with URL bar and navigation, the web
view following the panel layout. A session's browser (all its tabs) pops
out into a window of its own (the toolbar's pop-out button, or "Pop out
browser" in the palette): the same web views move there live
(`WebView::reparent`), so pages keep their state and every action keeps
answering; the side pane shows "Show window / Dock here", closing the window
or its Dock button docks back, closing the last tab closes it, and several
sessions can be out at once. `CODIBY_BROWSER_SELFTEST=1 cargo run --features
snapshot` drives all actions against the fixture page docked, popped out and
docked again, checking page state across each move (`CODIBY_SNAPSHOT=<stem>.png`
also saves `<stem>-detached.png` and `<stem>-placeholder.png`).

Web views take keyboard input only from a press on them or from the agent's
synthetic input (which hands it back afterwards); a page focusing its own
field can't take it, and a press on GPUI content takes it back.
`CODIBY_SELFTEST_TYPING=1 cargo run --features snapshot` clicks the composer
and types with real AppKit events next to a docked, clicked, agent-driven and
popped-out browser, a cx-html frame, the palette and the new-session stage,
logging the first responder; it exits 1 on any failure.

Terminals: the session's PTYs in a tabbed pane beside the chat (live output
through a VT emulator: colours, cursor, alternate screen, scrollback; keys,
paste and resize go to the PTY), the collapsed "Terminals" bar under the
composer, the titlebar button spawning a shell in the session's folder, kill
from the tab, inline bubbles for agent-run (`isManagedTerminal`) commands.
Drag / double-click / triple-click selection, ⌘C copies (⌘C with nothing
selected sends ^C), ⌘A selects all, ⌘F finds in scrollback (Enter / ⌘G older,
⇧Enter / ⇧⌘G newer, Escape closes), mouse reporting (DECSET 1000/1002/1003,
SGR and UTF-8 encodings; Shift-drag still selects). A terminal pops out into
its own window (pane header button or the palette); its tab shows a window
icon and focuses that window, the window's size drives the PTY, and Dock or
closing the window brings it back; exit or removal closes it. Double-click a
tab to rename it; names stay in this app because the bridge has no rename
endpoint. Not in it yet: `/terminal`, a tab context menu.

The terminal itself is the `codiby-terminal` crate in `packages/terminal`:
it takes bytes and emits `Input` / `Resize` / `Title` events, so any PTY can
drive it (`cargo run --example local_shell` there runs a local shell).

Overlays: Memory (local host: user instruction files and project memories,
Markdown preview, edit / save / discard / delete, share-across-agents switch),
Skills (list, search, scope filters, edit / create / delete), Settings (General
toggles, session defaults, appearance, read-only keyboard shortcuts, per-project
identity / default model / sessions) and the Usage popover with the live sidebar
meter. Not in them yet: remote hosts and host sync in Memory, the Telegram /
voice / Tailscale / mobile / remotes / plugins / hooks / environment settings
pages, rebinding shortcuts, project permissions / env / MCP / hooks tabs.

Not yet: the
Windows shell (the WebView2 backend of `codiby-webview` compiles but the
native app itself is macOS-only so far).

## Keyboard shortcuts

Commands from `lib/keybindings.ts` follow the overrides in
`~/.codiby/keybindings.json`, read once at startup.

| Shortcut | Action | Status |
| --- | --- | --- |
| ⌘K | Command palette | done |
| ⌘P | Go to file | not ported: the palette has no files mode yet |
| ⌘B | Toggle sessions sidebar | done |
| ⇧⌘B | Toggle file explorer | done |
| ⌘J | Toggle terminals (a new shell when there is none), focus moves to the terminal or back to the composer | done |
| ⌘T (terminal focused) | New terminal | done |
| ⌘F (terminal focused) | Find in terminal | done |
| ⌘F | Find in chat | not ported: no find widget in the native chat yet |
| ⌘L | Focus chat input | done |
| ⇧⌘F | Search files | done |
| ⌘O | Open file (open panel, then the read-only preview) | done |
| ⌘S, ⌘N, ⇧⌘V | Save file, new file, Markdown preview | not applicable: the native preview is read-only |
| ⌘W | Close the open file, else the terminal pane, else the session (archived) | done |
| ⇧⌘↵ | Archive session | done |
| ⇧⌘E | Show Explorer card (in the composer: fenced code block) | done |
| ⇧⌘G | Show Changes card | done |
| unbound | New session, Show Tools & MCP card | done |
| unbound | Clear chat, Processes card, Pull Requests card | not ported: no native counterpart yet |
| ⌃Tab / ⌃⇧Tab | Next / previous open session | done, switches at once without the switcher overlay |
| ⌃\` / ⌃1–9 | Spaces / project scope (`⌃\`` All Spaces, `⌃1–9` Space N; `⌃⌘←/→` step) | done |
| ↵ | Send | done |
| ⇧↵ | New line | done |
| ⌘↵ / ⌥↵ | Send queued, without interrupting the turn | done |
| Esc | Remove the last waiting quote | done |
| Esc Esc | Interrupt the running turn (second press within 1.5 s) | done |
| ↑ / ↓ | Composer history (first / last line) | done |
| ⌘E | Inline code around the selection | done |
| \` | Backticks around the selection | done |
| ⇧Tab | Cycle permission mode | done |
| Backspace / Delete / ← / → over a quote chip | The chip as one unit | done (atomic input tokens) |
| / and @ pickers | Slash commands, file mentions | not applicable: the native composer has no pickers yet |
| R | Reply to the selection | done |
| C | Comment on the selection (inline quote chip) | done |
| ⌘C | Copy the selection | done |
| Esc | Dismiss the selection bar | done |
| ↑ ↓ ↵ Esc | Command palette navigation | done |
| Esc ← → | Picture viewer | done |
| Enter / Esc in a quote note | Back to the composer / drop an empty quote | done |
| ⌘Q, ⌘H, ⌥⌘H | Quit, hide, hide others (menu) | done |
| ⌘Z, ⇧⌘Z, ⌘X, ⌘C, ⌘V, ⌘A | Edit menu | done |
| ⌘M, ⌃⌘F | Minimize, full screen (menu) | done |
| ⌘R, ⇧⌘R, ⌥⌘I, F12 | Reload, devtools | not applicable: no web page to reload or inspect |
| ⌘+ / ⌘- / ⌘0 | Zoom | not applicable: the native layout is in pixels, not rem |
| ⌥Space, ⌥Esc | Spotlight, bubbles | not applicable: no bubbles window in the native app |
| 1–9, j / k, Monaco keys | Explain options, diff window, editor actions | not ported: those views are not in the native app yet |
