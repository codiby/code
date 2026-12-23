//! Terminals: the bridge's PTYs for a session, shown in a pane beside the
//! chat (the web's Terminals dock / `openTerminalId` side panel) or popped
//! out into windows of their own.
//!
//! Emulation, selection, find, mouse reporting and the views come from the
//! `codiby-terminal` crate; this module wires it to the bridge. Lifecycle is
//! REST (`GET|POST /sessions/:id/terminals`, `POST …/:procId/kill`, broadcast
//! back as `terminal_created` / `terminal_removed`); live I/O rides the
//! session's socket (`terminal_attach`, `terminal_input`, `terminal_resize`
//! out; `terminal_reset`, `terminal_data`, `terminal_exit` in). See
//! `lib/claude-client.ts`.
//!
//! `view.rs` is the pane, its tabs and the inline chat bubbles.

mod view;

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use codiby_terminal::{Chrome, Terminal, TerminalEvent, TerminalTheme, TerminalView, TerminalWindow, TerminalWindowEvent, WindowSpec};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::*;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::api::{self, Client};
use crate::app::CodibyApp;
use crate::theme;

pub(crate) use view::render_terminal_bubble;

/// `TerminalInfo` in `claude-client.ts`.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TermInfo {
    pub proc_id: String,
    #[serde(default)]
    pub command: String,
    #[serde(default)]
    pub exit_code: Option<i32>,
    #[serde(default)]
    pub terminal_name: Option<String>,
}

impl TermInfo {
    /// `shellLabel` in `ChatApp.tsx`.
    pub fn label(&self) -> String {
        if let Some(n) = self.terminal_name.as_ref().filter(|n| !n.is_empty()) {
            return n.clone();
        }
        if !self.command.is_empty() && self.command != "(interactive shell)" {
            return self.command.clone();
        }
        "shell".into()
    }
}

/// One PTY being shown: its emulator (shared by every view of it) and the
/// pane's view of it.
pub(crate) struct Live {
    pub term: Entity<Terminal>,
    pub view: Entity<TerminalView>,
    /// `terminal_attach` sent (on the first size the owning view reports).
    attached: bool,
    _sub: Subscription,
}

/// A terminal popped out into its own window.
pub(crate) struct Detached {
    pub window: AnyWindowHandle,
    root: Entity<TerminalWindow>,
    _sub: Subscription,
}

pub(crate) struct Renaming {
    pub proc_id: String,
    pub input: Entity<InputState>,
    _sub: Subscription,
}

#[derive(Default)]
pub(crate) struct Terminals {
    /// session → its terminals, in creation order.
    pub lists: HashMap<String, Vec<TermInfo>>,
    fetched: HashSet<String>,
    /// procId → emulator and pane view, created when a terminal is first shown.
    live: HashMap<String, Live>,
    /// session → the terminal its pane shows.
    pub active: HashMap<String, String>,
    /// Sessions whose pane is open.
    pub open: HashSet<String>,
    /// Focus the active terminal's view on the next render.
    pub want_focus: bool,
    /// Grid size the pane body last measured. New PTYs spawn at it so the
    /// shell starts at the size it is shown at.
    pub grid: Rc<std::cell::Cell<Option<(u16, u16)>>>,
    /// procId → window it is popped out into.
    pub detached: HashMap<String, Detached>,
    /// procId → name the user gave the tab. The bridge has no rename
    /// endpoint, so names live in this app only.
    pub names: HashMap<String, String>,
    pub renaming: Option<Renaming>,
}

/// The pane's look: the web's `DARK_TERM_THEME`, Geist Mono, and the app's
/// tokens around it.
pub(crate) fn terminal_theme() -> TerminalTheme {
    let mut palette = codiby_terminal::Palette::default();
    if !theme::is_light() {
        // The terminal card's own fill, so the grid and its card read as one.
        palette.background = 0x0b0b0d;
    }
    TerminalTheme {
        palette,
        font_family: theme::FONT_MONO.into(),
        font_size: 12.,
        line_height: 14.4,
        padding: 10.,
        bold_weight: FontWeight::MEDIUM,
        chrome: Chrome {
            surface: theme::surface().into(),
            border: theme::border().into(),
            text: theme::zinc_100().into(),
            muted: theme::zinc_500().into(),
            hover: theme::surface_lighter().into(),
            accent: rgb(0x8b5cf6).into(),
            focus_ring: theme::alpha(theme::blue_400(), 0.6).into(),
            danger: rgb(0xf87171).into(),
            font_family: theme::FONT_SANS.into(),
        },
        ..TerminalTheme::default()
    }
}

impl CodibyApp {
    /// Claims `terminal_*` frames. Returns true when the frame was one.
    pub(crate) fn on_terminal_frame(&mut self, kind: &str, frame: &Value, cx: &mut Context<Self>) -> bool {
        let s = |k: &str| frame.get(k).and_then(Value::as_str).unwrap_or_default().to_owned();
        let (sid, pid) = (s("sessionId"), s("procId"));
        match kind {
            "terminal_data" => {
                if let Some(l) = self.terminals.live.get(&pid) {
                    let text = frame.get("text").and_then(Value::as_str).unwrap_or_default();
                    l.term.update(cx, |t, cx| t.feed(text.as_bytes(), cx));
                }
                // The terminal entity redraws its views; the app has nothing to repaint.
                return true;
            }
            "terminal_reset" => {
                if let Some(l) = self.terminals.live.get(&pid) {
                    l.term.update(cx, |t, cx| t.reset(cx));
                }
            }
            "terminal_exit" => {
                let code = frame.get("code").and_then(Value::as_i64).unwrap_or(-1) as i32;
                if let Some(l) = self.terminals.live.get(&pid) {
                    l.term.update(cx, |t, cx| t.set_exited(code, cx));
                }
                if let Some(t) = self.terminals.lists.get_mut(&sid).and_then(|l| l.iter_mut().find(|t| t.proc_id == pid)) {
                    t.exit_code.get_or_insert(code);
                }
                // Its window closes; the exit shows in the pane's tab.
                self.dock_terminal(&pid, cx);
            }
            "terminal_created" => {
                let Some(info) = frame.get("terminal").and_then(|t| serde_json::from_value::<TermInfo>(t.clone()).ok()) else {
                    return true;
                };
                let id = info.proc_id.clone();
                let list = self.terminals.lists.entry(sid.clone()).or_default();
                if !list.iter().any(|t| t.proc_id == id) {
                    list.push(info);
                }
                // A new terminal (the user's or an agent's) surfaces right away,
                // in the target pane (if `+` or `⌘T` targeted one) or the panel.
                if let Some(pane_id) = self.dock.spawn_pane.remove(&sid) {
                    self.insert_term_into_pane(&sid, &id, pane_id, cx);
                } else if self.dock.spawn_below.remove(&sid) {
                    self.dock.bottom_terms.insert(id.clone());
                    self.dock.bottom_active.insert(sid.clone(), id.clone());
                    self.ensure_live(&sid, &id, cx);
                } else {
                    self.show_terminal(&sid, &id, cx);
                }
            }
            "terminal_removed" => {
                if let Some(d) = self.terminals.detached.remove(&pid) {
                    TerminalWindow::close(d.window, cx);
                }
                self.terminals.live.remove(&pid);
                self.terminals.names.remove(&pid);
                self.dock.bottom_terms.remove(&pid);
                if self.dock.bottom_active.get(&sid) == Some(&pid) {
                    self.dock.bottom_active.remove(&sid);
                }
                if let Some(list) = self.terminals.lists.get_mut(&sid) {
                    list.retain(|t| t.proc_id != pid);
                }
                let panel_remaining = self.slot_terms(&sid, crate::dock::Slot::Panel);
                if panel_remaining.is_empty() {
                    self.terminals.active.remove(&sid);
                    self.terminals.open.remove(&sid);
                } else if self.terminals.active.get(&sid) == Some(&pid) {
                    if let Some(next) = panel_remaining.last().map(|t| t.proc_id.clone()) {
                        self.show_terminal(&sid, &next, cx);
                    }
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    /// The socket reconnected: viewers re-attach and lists refresh.
    pub(crate) fn terminals_on_connected(&mut self, cx: &mut Context<Self>) {
        self.terminals.fetched.clear();
        for l in self.terminals.live.values_mut() {
            l.attached = false;
            l.term.update(cx, |t, cx| t.invalidate_size(cx));
        }
    }

    /// The app theme flipped: views and popped-out windows follow.
    pub(crate) fn terminals_on_theme(&mut self, cx: &mut Context<Self>) {
        let theme = terminal_theme();
        for l in self.terminals.live.values() {
            l.view.update(cx, |v, cx| v.set_theme(theme.clone(), cx));
        }
        for d in self.terminals.detached.values() {
            d.root.update(cx, |w, cx| w.set_theme(theme.clone(), cx));
        }
    }

    /// Loads a session's terminal list once (`fetchTerminals` on subscribe).
    pub(crate) fn ensure_terminals(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if crate::new_session::is_pending(session_id) {
            return;
        }
        if !self.terminals.fetched.insert(session_id.to_owned()) {
            return;
        }
        let sid = session_id.to_owned();
        let port = self.port_for(&sid);
        cx.spawn(async move |this, cx| {
            let path = format!("/sessions/{sid}/terminals");
            let res = cx.background_executor().spawn(async move { api::get_json(port, &path) }).await;
            let Ok(v) = res else { return };
            let list: Vec<TermInfo> = v.get("terminals").and_then(|t| serde_json::from_value(t.clone()).ok()).unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                this.terminals.lists.insert(sid, list);
                cx.notify();
            });
        })
        .detach();
    }

    /// Opens the pane on `proc_id`, creating its emulator on first show. A
    /// popped-out terminal comes to the front instead.
    pub(crate) fn show_terminal(&mut self, session_id: &str, proc_id: &str, cx: &mut Context<Self>) {
        self.terminals.active.insert(session_id.to_owned(), proc_id.to_owned());
        self.terminals.open.insert(session_id.to_owned());
        self.ensure_live(session_id, proc_id, cx);
        cx.notify();
    }

    pub(crate) fn ensure_live(&mut self, session_id: &str, proc_id: &str, cx: &mut Context<Self>) {
        if self.terminals.live.contains_key(proc_id) {
            return;
        }
        let exit_code = self.terminals.lists.get(session_id).and_then(|l| l.iter().find(|t| t.proc_id == proc_id)).and_then(|t| t.exit_code);
        let (c, r) = self.terminals.grid.get().unwrap_or((80, 24));
        let term = cx.new(|cx| {
            let mut t = Terminal::new(c, r, 10_000);
            if let Some(code) = exit_code {
                t.set_exited(code, cx);
            }
            t
        });
        let view = cx.new(|cx| TerminalView::new(term.clone(), terminal_theme(), cx));
        let client = self.client_for(session_id).clone();
        let (sid, pid) = (session_id.to_owned(), proc_id.to_owned());
        let sub = cx.subscribe(&term, move |this, _, ev: &TerminalEvent, _| on_terminal_event(this, &client, &sid, &pid, ev));
        self.terminals.live.insert(proc_id.to_owned(), Live { term: term.clone(), view, attached: false, _sub: sub });
        // An exited PTY can't be attached; show what it printed instead.
        if exit_code.is_some() {
            self.load_terminal_output(session_id, proc_id, term, cx);
        }
    }

    fn load_terminal_output(&self, session_id: &str, proc_id: &str, term: Entity<Terminal>, cx: &mut Context<Self>) {
        let path = format!("/sessions/{session_id}/terminals/{proc_id}?output=1");
        let port = self.port_for(session_id);
        cx.spawn(async move |_, cx| {
            let res = cx.background_executor().spawn(async move { api::get_json(port, &path) }).await;
            let Some(out) = res.ok().and_then(|v| v.get("output").and_then(Value::as_str).map(str::to_owned)) else { return };
            let _ = cx.update(|cx| term.update(cx, |t, cx| t.feed(out.as_bytes(), cx)));
        })
        .detach();
    }

    /// Returns `(session_id, proc_id, slot)` when a live terminal pane currently holds keyboard focus.
    pub(crate) fn focused_terminal(&self, window: &Window, cx: &App) -> Option<(String, String, crate::dock::Slot)> {
        let sid = self.active.as_deref()?;
        for sh in self.terminals.lists.get(sid)? {
            if let Some(live) = self.terminals.live.get(&sh.proc_id) {
                if live.view.focus_handle(cx).contains_focused(window, cx) {
                    return Some((sid.to_owned(), sh.proc_id.clone(), self.slot_of(&sh.proc_id)));
                }
            }
        }
        None
    }

    /// The titlebar's terminal button (`spawnNewTerminal`): a bare shell in
    /// the active session's folder. The tab appears on `terminal_created`,
    /// targeting whichever terminal pane currently has focus.
    pub(crate) fn spawn_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.active_session() else { return };
        let (sid, cwd) = (s.id.clone(), if s.cwd.is_empty() { "/".to_owned() } else { s.cwd.clone() });
        if let Some((_, pid, slot)) = self.focused_terminal(window, cx) {
            if let Some((_, pane_id)) = self.pane_of_tab(&sid, &crate::dock_panes::PaneTab::Term(pid)) {
                self.dock.spawn_pane.insert(sid.clone(), pane_id);
            } else if slot == crate::dock::Slot::Below {
                self.dock.spawn_below.insert(sid.clone());
            }
        }
        self.create_terminal(sid, json!({"cwd": cwd}), cx);
        self.focus_terminal(window, cx);
    }

    pub(crate) fn create_terminal(&mut self, session_id: String, mut body: Value, cx: &mut Context<Self>) {
        let newly_open = self.terminals.open.insert(session_id.clone());
        cx.notify();
        let port = self.port_for(&session_id);
        let grid = self.terminals.grid.clone();
        cx.spawn(async move |this, cx| {
            // Let the pane lay out once so the shell starts at its real size.
            // Without a size the bridge picks 120×30, which a narrower pane
            // shows wrapped until the first resize reaches the shell; so wait
            // for the measure (a window that isn't drawing can take a while)
            // and fall back to the last size the pane had.
            if newly_open || grid.get().is_none() {
                let last = grid.replace(None);
                for _ in 0..90 {
                    if grid.get().is_some() {
                        break;
                    }
                    cx.background_executor().timer(std::time::Duration::from_millis(16)).await;
                }
                if grid.get().is_none() {
                    grid.set(last);
                }
            }
            if let Some((cols, rows)) = grid.get() {
                body["cols"] = cols.into();
                body["rows"] = rows.into();
            }
            #[cfg(feature = "snapshot")]
            if std::env::var_os("CODIBY_TERMINAL_TRACE").is_some() {
                eprintln!("terminal: create {}x{}", body["cols"], body["rows"]);
            }
            let path = format!("/sessions/{session_id}/terminals");
            let res = cx.background_executor().spawn(async move { api::send_json(port, "POST", &path, &body) }).await;
            match res {
                Ok(v) => {
                    let Some(info) = v.get("terminal").and_then(|t| serde_json::from_value::<TermInfo>(t.clone()).ok()) else {
                        let _ = this.update(cx, |this, cx| {
                            if this.slot_terms(&session_id, crate::dock::Slot::Panel).is_empty() {
                                this.terminals.open.remove(&session_id);
                                cx.notify();
                            }
                        });
                        return;
                    };
                    let _ = this.update(cx, |this, cx| {
                        let list = this.terminals.lists.entry(session_id.clone()).or_default();
                        let id = info.proc_id.clone();
                        if !list.iter().any(|t| t.proc_id == id) {
                            list.push(info);
                        }
                        this.show_terminal(&session_id, &id, cx);
                    });
                }
                Err(e) => {
                    crate::shell::log_main(&format!("create terminal failed for {session_id}: {e}"));
                    eprintln!("codiby: create terminal: {e}");
                    let _ = this.update(cx, |this, cx| {
                        if this.slot_terms(&session_id, crate::dock::Slot::Panel).is_empty() {
                            this.terminals.open.remove(&session_id);
                            cx.notify();
                        }
                    });
                }
            }
        })
        .detach();
    }

    /// Close === kill (`deleteTerminal`); the tab goes on `terminal_removed`,
    /// and if the bridge already dropped the process (e.g. 404) we clean up locally
    /// so the empty terminal card never gets stuck open.
    pub(crate) fn kill_terminal(&mut self, session_id: &str, proc_id: &str, cx: &mut Context<Self>) {
        let path = format!("/sessions/{session_id}/terminals/{proc_id}/kill");
        let port = self.port_for(session_id);
        let sid = session_id.to_owned();
        let pid = proc_id.to_owned();
        cx.spawn(async move |this, cx| {
            let res = cx.background_executor().spawn(async move { api::send_json(port, "POST", &path, &json!({})) }).await;
            if let Err(e) = res {
                eprintln!("codiby: kill terminal: {e}");
                let _ = this.update(cx, |this, cx| {
                    this.terminals.live.remove(&pid);
                    this.terminals.names.remove(&pid);
                    this.dock.bottom_terms.remove(&pid);
                    if this.dock.bottom_active.get(&sid) == Some(&pid) {
                        this.dock.bottom_active.remove(&sid);
                    }
                    if let Some(list) = this.terminals.lists.get_mut(&sid) {
                        list.retain(|t| t.proc_id != pid);
                    }
                    if this.slot_terms(&sid, crate::dock::Slot::Panel).is_empty() {
                        this.terminals.active.remove(&sid);
                        this.terminals.open.remove(&sid);
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Focuses the active session's terminal (now, or once its view exists).
    pub(crate) fn focus_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.terminals.want_focus = true;
        if let Some(view) = self.active_terminal_view() {
            window.focus(&view.focus_handle(cx), cx);
            self.terminals.want_focus = false;
        }
        cx.notify();
    }

    fn active_terminal_view(&self) -> Option<Entity<TerminalView>> {
        let sid = self.active.as_ref()?;
        let pid = self.terminals.active.get(sid)?;
        if self.terminals.detached.contains_key(pid) {
            return None;
        }
        self.terminals.live.get(pid).map(|l| l.view.clone())
    }

    pub(crate) fn live_terminal(&self, proc_id: &str) -> Option<&Live> {
        self.terminals.live.get(proc_id)
    }

    /// Returns the URL of any link under `pos` in an active live terminal pane.
    pub(crate) fn terminal_link_at(&self, pos: Point<Pixels>, cx: &App) -> Option<String> {
        let sid = self.active.as_deref()?;
        for sh in self.terminals.lists.get(sid)? {
            if self.terminals.detached.contains_key(&sh.proc_id) {
                continue;
            }
            if let Some(live) = self.terminals.live.get(&sh.proc_id) {
                if let Some(url) = live.view.read(cx).link_at_point(pos, cx) {
                    return Some(url);
                }
            }
        }
        None
    }

    /// The tab's name: the user's, else the bridge's label.
    pub(crate) fn terminal_label(&self, info: &TermInfo) -> String {
        self.terminals.names.get(&info.proc_id).cloned().unwrap_or_else(|| info.label())
    }

    fn terminal_info(&self, session_id: &str, proc_id: &str) -> Option<&TermInfo> {
        self.terminals.lists.get(session_id)?.iter().find(|t| t.proc_id == proc_id)
    }

    fn terminal_subtitle(&self, session_id: &str) -> String {
        let name = self.sessions.iter().find(|s| s.id == session_id).map(|s| s.name.clone()).unwrap_or_default();
        match self.remote_of(session_id) {
            Some(r) => format!("{name} · {}", r.name),
            None => name,
        }
    }

    // ── Detach / dock ──────────────────────────────────────────────────────

    /// Pops a terminal out into its own window (or brings that window up).
    pub(crate) fn detach_terminal(&mut self, session_id: &str, proc_id: &str, cx: &mut Context<Self>) {
        if let Some(d) = self.terminals.detached.get(proc_id) {
            TerminalWindow::activate(d.window, cx);
            return;
        }
        self.ensure_live(session_id, proc_id, cx);
        let Some(term) = self.terminals.live.get(proc_id).map(|l| l.term.clone()) else { return };
        let title = self.terminal_info(session_id, proc_id).map(|i| self.terminal_label(i)).unwrap_or_else(|| "shell".into());
        // Start near the size the terminal has now, within a comfortable window.
        let (cols, rows) = term.read(cx).size();
        let size = size(px(cols.clamp(80, 200) as f32 * 7.25 + 18.), px(rows.clamp(24, 40) as f32 * 14.4 + 18. + 38.));
        let spec = WindowSpec { title: title.into(), subtitle: self.terminal_subtitle(session_id).into(), size, kill_button: true };
        let (window, root) = match TerminalWindow::open(term, spec, terminal_theme(), cx) {
            Ok(w) => w,
            Err(e) => {
                eprintln!("codiby: pop out terminal: {e}");
                return;
            }
        };
        let (sid, pid) = (session_id.to_owned(), proc_id.to_owned());
        let sub = cx.subscribe(&root, move |this, _, ev: &TerminalWindowEvent, cx| match ev {
            TerminalWindowEvent::Dock | TerminalWindowEvent::Closed => this.on_terminal_docked(&pid, cx),
            TerminalWindowEvent::Kill => this.kill_terminal(&sid, &pid, cx),
        });
        self.terminals.detached.insert(proc_id.to_owned(), Detached { window, root, _sub: sub });
        cx.notify();
    }

    /// Brings a popped-out terminal back into the pane (closing its window).
    pub(crate) fn dock_terminal(&mut self, proc_id: &str, cx: &mut Context<Self>) {
        if let Some(d) = self.terminals.detached.get(proc_id) {
            TerminalWindow::close(d.window, cx);
            self.on_terminal_docked(proc_id, cx);
        }
    }

    /// Its window is gone: the pane's view takes the grid size back.
    fn on_terminal_docked(&mut self, proc_id: &str, cx: &mut Context<Self>) {
        if self.terminals.detached.remove(proc_id).is_none() {
            return;
        }
        if let Some(l) = self.terminals.live.get(proc_id) {
            l.view.update(cx, |v, cx| v.claim(cx));
        }
        self.terminals.want_focus = true;
        cx.notify();
    }

    /// The active session's terminal, for palette commands.
    pub(crate) fn active_terminal(&self) -> Option<(String, String)> {
        let sid = self.active.clone()?;
        let pid = self.terminals.active.get(&sid).filter(|_| self.terminals.open.contains(&sid))?.clone();
        Some((sid, pid))
    }

    // ── Rename ─────────────────────────────────────────────────────────────

    pub(crate) fn start_rename_terminal(&mut self, session_id: &str, proc_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.terminal_info(session_id, proc_id).map(|i| self.terminal_label(i)).unwrap_or_default();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Terminal name"));
        input.update(cx, |s, cx| {
            s.set_value(current, window, cx);
            s.focus(window, cx);
        });
        let (sid, pid) = (session_id.to_owned(), proc_id.to_owned());
        let sub = cx.subscribe_in(&input, window, move |this, input, ev: &InputEvent, window, cx| match ev {
            InputEvent::PressEnter { .. } | InputEvent::Blur => {
                let name = input.read(cx).value().trim().to_owned();
                this.finish_rename_terminal(&sid, &pid, Some(name), window, cx);
            }
            _ => {}
        });
        self.terminals.renaming = Some(Renaming { proc_id: proc_id.to_owned(), input, _sub: sub });
        cx.notify();
    }

    /// `None` cancels; an empty name goes back to the bridge's label.
    pub(crate) fn finish_rename_terminal(&mut self, session_id: &str, proc_id: &str, name: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.terminals.renaming.as_ref().is_none_or(|r| r.proc_id != proc_id) {
            return;
        }
        self.terminals.renaming = None;
        if let Some(name) = name {
            if name.is_empty() {
                self.terminals.names.remove(proc_id);
            } else {
                self.terminals.names.insert(proc_id.to_owned(), name);
            }
            let title = self.terminal_info(session_id, proc_id).map(|i| self.terminal_label(i)).unwrap_or_default();
            let subtitle = self.terminal_subtitle(session_id);
            if let Some(d) = self.terminals.detached.get(proc_id) {
                let root = d.root.clone();
                let _ = d.window.update(cx, |_, window, cx| root.update(cx, |w, cx| w.set_title(title.into(), subtitle.into(), window, cx)));
            }
        }
        if !self.terminals.detached.contains_key(proc_id) {
            self.focus_terminal(window, cx);
        }
        cx.notify();
    }
}

/// A terminal's request, sent over its session's socket.
fn on_terminal_event(this: &mut CodibyApp, client: &Client, sid: &str, pid: &str, ev: &TerminalEvent) {
    match ev {
        TerminalEvent::Input(data) => {
            client.send(json!({"type": "terminal_input", "sessionId": sid, "procId": pid, "data": data}));
        }
        TerminalEvent::Resize { cols, rows } => {
            let Some(l) = this.terminals.live.get_mut(pid) else { return };
            #[cfg(feature = "snapshot")]
            if std::env::var_os("CODIBY_TERMINAL_TRACE").is_some() {
                eprintln!("terminal: {} {pid} {cols}x{rows}", if l.attached { "terminal_resize" } else { "terminal_attach" });
            }
            if l.attached {
                client.send(json!({"type": "terminal_resize", "sessionId": sid, "procId": pid, "cols": cols, "rows": rows}));
            } else {
                l.attached = true;
                client.send(json!({"type": "terminal_attach", "sessionId": sid, "procId": pid, "cols": cols, "rows": rows}));
            }
        }
        TerminalEvent::Title(_) | TerminalEvent::Bell => {}
    }
}

/// Snapshot aid. `CODIBY_SNAPSHOT_TERMINAL=new|first|<procId>` opens the
/// pane on a fresh shell (killed after the shot), the session's first
/// terminal, or a given one. `CODIBY_SNAPSHOT_TERMINAL_KEYS` is typed into
/// it through the window's key dispatch; `{enter}`, `{ctrl-c}`, `{up}`…
/// are keystrokes, everything else literal characters.
/// `CODIBY_SNAPSHOT_TERMINAL_SELECT=<row>,<col>-<row>,<col>` selects cells,
/// `CODIBY_SNAPSHOT_TERMINAL_FIND=<query>` opens find on it, and
/// `CODIBY_SNAPSHOT_TERMINAL_DETACH=<png>` pops it out and saves that window.
#[cfg(feature = "snapshot")]
pub(crate) mod snapshot {
    use std::time::Duration;

    use codiby_terminal::emu::{CellSide, SelectKind};
    use gpui_kit::*;

    use crate::app::CodibyApp;

    fn keystrokes(spec: &str) -> Vec<Keystroke> {
        let mut out = Vec::new();
        let mut rest = spec;
        while let Some(c) = rest.chars().next() {
            if c == '{' {
                if let Some(end) = rest.find('}') {
                    let name: &'static str = Box::leak(rest[1..end].to_owned().into_boxed_str());
                    if let Ok(k) = Keystroke::parse(name) {
                        out.push(k);
                    }
                    rest = &rest[end + 1..];
                    continue;
                }
            }
            let s = c.to_string();
            out.push(Keystroke {
                modifiers: Modifiers { shift: c.is_ascii_uppercase(), ..Default::default() },
                key: if c == ' ' { "space".into() } else { c.to_lowercase().to_string() },
                key_char: Some(s),
            });
            rest = &rest[c.len_utf8()..];
        }
        out
    }

    /// Types the keystrokes in env var `var`, then lets the output land.
    async fn type_keys(window: AnyWindowHandle, var: &str, cx: &mut AsyncApp) {
        let Ok(spec) = std::env::var(var) else { return };
        for k in keystrokes(&spec) {
            let _ = cx.update_window(window, |_, window, cx| window.dispatch_keystroke(k, cx));
            cx.background_executor().timer(Duration::from_millis(15)).await;
        }
        cx.background_executor().timer(Duration::from_millis(2000)).await;
    }

    /// `CODIBY_SNAPSHOT_TERMINAL_DUMP=1`: the grid size and its rows.
    fn dump(term: &Entity<codiby_terminal::Terminal>, label: &str, cx: &mut AsyncApp) {
        if std::env::var("CODIBY_SNAPSHOT_TERMINAL_DUMP").is_err() {
            return;
        }
        let _ = cx.update(|cx| {
            let t = term.read(cx);
            let (cols, rows) = t.size();
            let e = t.emu();
            let cursor = e.cursor().map(|c| (c.row, c.col));
            eprintln!("term {label}: {cols}x{rows} scrollback={} cursor={cursor:?}", e.history_size());
            for r in 0..rows as usize {
                let line = e.row_text(r);
                if !line.is_empty() {
                    eprintln!("term[{r}]: {line}");
                }
            }
        });
    }

    /// After a `CODIBY_SNAPSHOT_DRAG`: types `CODIBY_SNAPSHOT_TERMINAL_KEYS_AFTER`
    /// into the active terminal and dumps it again.
    pub(crate) async fn after_drag(view: Entity<CodibyApp>, window: AnyWindowHandle, cx: &mut AsyncApp) {
        let Some(term) = cx.update(|cx| {
            let v = view.read(cx);
            let pid = v.terminals.active.get(v.active.as_ref()?)?;
            v.live_terminal(pid).map(|l| l.term.clone())
        }) else {
            return;
        };
        // Past the resize debounce, so the PTY has the final size.
        cx.background_executor().timer(Duration::from_millis(400)).await;
        type_keys(window, "CODIBY_SNAPSHOT_TERMINAL_KEYS_AFTER", cx).await;
        dump(&term, "after", cx);
    }

    fn parse_cell(s: &str) -> Option<(usize, usize)> {
        let (r, c) = s.split_once(',')?;
        Some((r.trim().parse().ok()?, c.trim().parse().ok()?))
    }

    /// Returns the terminal it created, for `kill` after the shot.
    pub(crate) async fn run(view: Entity<CodibyApp>, window: AnyWindowHandle, cx: &mut AsyncApp) -> Option<(String, String)> {
        let mode = std::env::var("CODIBY_SNAPSHOT_TERMINAL").ok()?;
        let sid = cx.update(|cx| view.read(cx).active.clone())?;
        let mut created = None;
        if mode == "new" {
            let _ = cx.update_window(window, |_, window, cx| view.update(cx, |v, cx| v.spawn_terminal(window, cx)));
            // Let the login shell finish its rc files before anything is typed,
            // drawing meanwhile: a window macOS isn't showing draws no frames,
            // and the pane must measure before the PTY is created.
            for _ in 0..45 {
                let _ = cx.update_window(window, |_, window, cx| crate::snapshot_frame(window, cx).map(|_| ()));
                cx.background_executor().timer(Duration::from_millis(100)).await;
            }
            created = cx.update(|cx| view.read(cx).terminals.active.get(&sid).cloned()).map(|p| (sid.clone(), p));
        } else {
            cx.background_executor().timer(Duration::from_millis(1000)).await;
            let _ = cx.update_window(window, |_, window, cx| {
                view.update(cx, |v, cx| {
                    let pid = if mode == "first" {
                        v.terminals.lists.get(&sid).and_then(|l| l.first()).map(|t| t.proc_id.clone())
                    } else {
                        Some(mode.clone())
                    };
                    if let Some(pid) = pid {
                        v.show_terminal(&sid, &pid, cx);
                        v.focus_terminal(window, cx);
                    }
                })
            });
        }
        let _ = cx.update_window(window, |_, window, cx| {
            view.update(cx, |v, cx| v.focus_terminal(window, cx));
            window.refresh();
        });
        cx.background_executor().timer(Duration::from_millis(1200)).await;
        type_keys(window, "CODIBY_SNAPSHOT_TERMINAL_KEYS", cx).await;
        let pid = cx.update(|cx| view.read(cx).terminals.active.get(&sid).cloned())?;
        let live = cx.update(|cx| view.read(cx).live_terminal(&pid).map(|l| (l.term.clone(), l.view.clone())))?;

        dump(&live.0, "before", cx);
        if let Ok(path) = std::env::var("CODIBY_SNAPSHOT_TERMINAL_BEFORE") {
            match cx.update_window(window, |_, window, cx| crate::snapshot_frame(window, cx)) {
                Ok(Ok(img)) => match img.save(&path) {
                    Ok(()) => eprintln!("snapshot: wrote {path}"),
                    Err(e) => eprintln!("snapshot: save failed: {e}"),
                },
                Ok(Err(e)) | Err(e) => eprintln!("snapshot: render failed: {e}"),
            }
        }
        if std::env::var("CODIBY_SNAPSHOT_TERMINAL_CYCLE").is_ok() {
            // A PTY the cycle killed needs no kill after the shot.
            let gone = cycle(view, window, sid, pid, live.0, live.1, cx).await;
            return if gone { None } else { created };
        }
        let detach_png = std::env::var("CODIBY_SNAPSHOT_TERMINAL_DETACH").ok();
        let mut target = (window, live.1.clone());
        if detach_png.is_some() {
            let _ = cx.update(|cx| view.update(cx, |v, cx| v.detach_terminal(&sid, &pid, cx)));
            cx.background_executor().timer(Duration::from_millis(1200)).await;
            if let Some((w, tv)) = cx.update(|cx| {
                let v = view.read(cx);
                v.terminals.detached.get(&pid).map(|d| (d.window, d.root.read(cx).view().clone()))
            }) {
                target = (w, tv);
            }
        }
        if let Some((a, b)) = std::env::var("CODIBY_SNAPSHOT_TERMINAL_SELECT").ok().and_then(|s| {
            let (a, b) = s.split_once('-')?;
            Some((parse_cell(a)?, parse_cell(b)?))
        }) {
            let _ = cx.update(|cx| {
                live.0.update(cx, |t, cx| {
                    t.emu_mut().start_selection(a.0, a.1, CellSide::Left, SelectKind::Cell);
                    t.emu_mut().update_selection(b.0, b.1, CellSide::Right);
                    cx.notify();
                })
            });
        }
        if let Ok(q) = std::env::var("CODIBY_SNAPSHOT_TERMINAL_FIND") {
            let tv = target.1.clone();
            let _ = cx.update_window(target.0, |_, window, cx| tv.update(cx, |v, cx| v.find(&q, window, cx)));
        }
        let _ = cx.update_window(target.0, |_, window, _| window.refresh());
        cx.background_executor().timer(Duration::from_millis(600)).await;
        if let Some(path) = detach_png {
            match cx.update_window(target.0, |_, window, cx| crate::snapshot_frame(window, cx)) {
                Ok(Ok(img)) => match img.save(&path) {
                    Ok(()) => eprintln!("snapshot: wrote {path}"),
                    Err(e) => eprintln!("snapshot: save failed: {e}"),
                },
                Ok(Err(e)) | Err(e) => eprintln!("snapshot: render detached failed: {e}"),
            }
        }
        created
    }

    /// `CODIBY_SNAPSHOT_TERMINAL_CYCLE=1`: pops the terminal out, docks it
    /// with the window's button, pops it out and closes the window, pops it
    /// out and kills it from the window, checking who owns the grid size and
    /// which windows exist at each step. Returns whether the PTY is gone.
    async fn cycle(
        app: Entity<CodibyApp>,
        main: AnyWindowHandle,
        sid: String,
        pid: String,
        term: Entity<codiby_terminal::Terminal>,
        pane: Entity<codiby_terminal::TerminalView>,
        cx: &mut AsyncApp,
    ) -> bool {
        use codiby_terminal::TerminalWindowEvent as Ev;
        let executor = cx.background_executor().clone();
        let wait = |ms| executor.timer(Duration::from_millis(ms));
        let state = |cx: &mut AsyncApp| {
            cx.update(|cx| {
                let a = app.read(cx);
                let d = a.terminals.detached.get(&pid).map(|d| (d.window, d.root.clone()));
                let owner = term.read(cx).owner();
                let owner = match &d {
                    _ if owner == Some(pane.entity_id()) => "pane".to_owned(),
                    Some((_, root)) if owner == Some(root.read(cx).view().entity_id()) => "window".to_owned(),
                    _ => format!("{owner:?}"),
                };
                (d, owner, cx.windows().len(), term.read(cx).size(), a.terminals.live.contains_key(&pid))
            })
        };
        let mut ok = true;
        let mut check = |label: &str, cond: bool| {
            eprintln!("cycle: {} {label}", if cond { "ok  " } else { "FAIL" });
            ok &= cond;
        };
        let (_, owner, base_windows, pane_size, _) = state(cx);
        check(&format!("pane owns the grid at first ({owner}, {pane_size:?})"), owner == "pane");

        for close in [Ev::Dock, Ev::Closed] {
            let _ = cx.update(|cx| app.update(cx, |a, cx| a.detach_terminal(&sid, &pid, cx)));
            wait(900).await;
            let (d, owner, windows, size, _) = state(cx);
            check(&format!("pop out opens a window ({windows} windows)"), d.is_some() && windows == base_windows + 1);
            check(&format!("window owns the grid ({owner}, {size:?})"), owner == "window");
            let Some((w, root)) = d else { return false };
            // What the Dock button / the titlebar close do.
            let _ = cx.update_window(w, |_, window, cx| {
                root.update(cx, |_, cx| cx.emit(close.clone()));
                window.remove_window();
            });
            wait(600).await;
            // The pane takes the size back when the main window next draws.
            let _ = cx.update_window(main, |_, window, cx| crate::snapshot_frame(window, cx).map(|_| ()));
            let (d, owner, windows, size, _) = state(cx);
            check(&format!("{close:?} docks: window gone ({windows} windows)"), d.is_none() && windows == base_windows);
            check(&format!("{close:?} docks: pane owns the grid again ({owner}, {size:?})"), owner == "pane" && size == pane_size);
        }

        let _ = cx.update(|cx| app.update(cx, |a, cx| a.detach_terminal(&sid, &pid, cx)));
        wait(900).await;
        let (d, ..) = state(cx);
        if let Some((_, root)) = d {
            let _ = cx.update(|cx| root.update(cx, |_, cx| cx.emit(Ev::Kill)));
        }
        wait(2500).await;
        let (d, _, windows, _, live) = state(cx);
        check(&format!("kill from the window ends the PTY and closes it ({windows} windows)"), d.is_none() && !live && windows == base_windows);
        eprintln!("cycle: {}", if ok { "PASS" } else { "FAILED" });
        !live
    }

    pub(crate) fn kill(session_id: &str, proc_id: &str) {
        let path = format!("/sessions/{session_id}/terminals/{proc_id}/kill");
        match crate::api::send_json(crate::api::server_port(), "POST", &path, &serde_json::json!({})) {
            Ok(_) => eprintln!("snapshot: killed terminal {proc_id}"),
            Err(e) => eprintln!("snapshot: kill terminal {proc_id}: {e}"),
        }
    }
}
