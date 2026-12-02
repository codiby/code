//! Terminals: the bridge's PTYs for a session, shown in a pane beside the
//! chat (the web's Terminals dock / `openTerminalId` side panel).
//!
//! Lifecycle is REST (`GET|POST /sessions/:id/terminals`,
//! `DELETE …/:procId`, broadcast back as `terminal_created` /
//! `terminal_removed`); live I/O rides the socket (`terminal_attach`,
//! `terminal_input`, `terminal_resize` out; `terminal_reset`,
//! `terminal_data`, `terminal_exit` in). See `lib/claude-client.ts`.
//!
//! `emu.rs` is the VT emulator, `view.rs` the pane and inline chat bubbles.

pub(crate) mod emu;
mod view;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use gpui_kit::*;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::api::{self, Client};
use crate::app::CodibyApp;
use emu::Emu;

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

/// A live view onto one PTY.
pub(crate) struct Live {
    pub emu: Emu,
    pub session_id: String,
    pub proc_id: String,
    /// `terminal_attach` sent (on first paint, once the size is known).
    pub attached: bool,
    pub exit_code: Option<i32>,
    pub client: Client,
}

impl Live {
    fn send_input(&self, data: &str) {
        if self.exit_code.is_some() || data.is_empty() {
            return;
        }
        self.client.send(json!({"type": "terminal_input", "sessionId": self.session_id, "procId": self.proc_id, "data": data}));
    }

    fn feed(&mut self, text: &str) {
        for reply in self.emu.feed(text.as_bytes()) {
            self.send_input(&reply);
        }
    }

    /// Fits the grid to the pane; tells the PTY (attaching the first time).
    pub(crate) fn fit(&mut self, cols: u16, rows: u16) {
        let changed = cols != self.emu.cols || rows != self.emu.rows;
        if changed {
            self.emu.resize(cols, rows);
        }
        if self.exit_code.is_some() {
            return;
        }
        if !self.attached {
            self.attached = true;
            self.client.send(json!({"type": "terminal_attach", "sessionId": self.session_id, "procId": self.proc_id, "cols": cols, "rows": rows}));
        } else if changed {
            self.client.send(json!({"type": "terminal_resize", "sessionId": self.session_id, "procId": self.proc_id, "cols": cols, "rows": rows}));
        }
    }
}

pub(crate) type LiveRef = Rc<RefCell<Live>>;

#[derive(Default)]
pub(crate) struct Terminals {
    /// session → its terminals, in creation order.
    pub lists: HashMap<String, Vec<TermInfo>>,
    fetched: HashSet<String>,
    /// procId → emulator, created when a terminal is first shown.
    live: HashMap<String, LiveRef>,
    /// session → the terminal its pane shows.
    pub active: HashMap<String, String>,
    /// Sessions whose pane is open.
    pub open: HashSet<String>,
    pub focus: Option<FocusHandle>,
    /// Grid size the pane body last measured. New PTYs spawn at it: the
    /// bridge runs the shell under `script(1)`, which takes the size once
    /// at start and does not pass later resizes on to the shell.
    pub grid: Rc<std::cell::Cell<Option<(u16, u16)>>>,
}

impl CodibyApp {
    /// Claims `terminal_*` frames. Returns true when the frame was one.
    pub(crate) fn on_terminal_frame(&mut self, kind: &str, frame: &Value, cx: &mut Context<Self>) -> bool {
        let s = |k: &str| frame.get(k).and_then(Value::as_str).unwrap_or_default().to_owned();
        let (sid, pid) = (s("sessionId"), s("procId"));
        match kind {
            "terminal_data" => {
                if let Some(l) = self.terminals.live.get(&pid) {
                    l.borrow_mut().feed(frame.get("text").and_then(Value::as_str).unwrap_or_default());
                }
            }
            "terminal_reset" => {
                if let Some(l) = self.terminals.live.get(&pid) {
                    l.borrow_mut().emu.reset();
                }
            }
            "terminal_exit" => {
                let code = frame.get("code").and_then(Value::as_i64).unwrap_or(-1) as i32;
                if let Some(l) = self.terminals.live.get(&pid) {
                    l.borrow_mut().exit_code = Some(code);
                }
                if let Some(t) = self.terminals.lists.get_mut(&sid).and_then(|l| l.iter_mut().find(|t| t.proc_id == pid)) {
                    t.exit_code.get_or_insert(code);
                }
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
                // A new terminal (the user's or an agent's) surfaces right away.
                self.show_terminal(&sid, &id, cx);
            }
            "terminal_removed" => {
                self.terminals.live.remove(&pid);
                if let Some(list) = self.terminals.lists.get_mut(&sid) {
                    list.retain(|t| t.proc_id != pid);
                }
                if self.terminals.active.get(&sid) == Some(&pid) {
                    match self.terminals.lists.get(&sid).and_then(|l| l.last()).map(|t| t.proc_id.clone()) {
                        Some(next) => self.show_terminal(&sid, &next, cx),
                        None => {
                            self.terminals.active.remove(&sid);
                            self.terminals.open.remove(&sid);
                        }
                    }
                }
            }
            _ => return false,
        }
        cx.notify();
        true
    }

    /// The socket reconnected: viewers re-attach and lists refresh.
    pub(crate) fn terminals_on_connected(&mut self) {
        self.terminals.fetched.clear();
        for l in self.terminals.live.values() {
            l.borrow_mut().attached = false;
        }
    }

    /// Loads a session's terminal list once (`fetchTerminals` on subscribe).
    pub(crate) fn ensure_terminals(&mut self, session_id: &str, cx: &mut Context<Self>) {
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

    /// Opens the pane on `proc_id`, creating its emulator on first show.
    pub(crate) fn show_terminal(&mut self, session_id: &str, proc_id: &str, cx: &mut Context<Self>) {
        self.terminals.active.insert(session_id.to_owned(), proc_id.to_owned());
        self.terminals.open.insert(session_id.to_owned());
        if !self.terminals.live.contains_key(proc_id) {
            let exit_code =
                self.terminals.lists.get(session_id).and_then(|l| l.iter().find(|t| t.proc_id == proc_id)).and_then(|t| t.exit_code);
            let live = Rc::new(RefCell::new(Live {
                emu: {
                    let (c, r) = self.terminals.grid.get().unwrap_or((80, 24));
                    Emu::new(c, r, 10_000)
                },
                session_id: session_id.to_owned(),
                proc_id: proc_id.to_owned(),
                attached: false,
                exit_code,
                client: self.client_for(session_id).clone(),
            }));
            self.terminals.live.insert(proc_id.to_owned(), live.clone());
            // An exited PTY can't be attached; show what it printed instead.
            if exit_code.is_some() {
                self.load_terminal_output(session_id, proc_id, live, cx);
            }
        }
        cx.notify();
    }

    fn load_terminal_output(&self, session_id: &str, proc_id: &str, live: LiveRef, cx: &mut Context<Self>) {
        let path = format!("/sessions/{session_id}/terminals/{proc_id}?output=1");
        let port = self.port_for(session_id);
        cx.spawn(async move |this, cx| {
            let res = cx.background_executor().spawn(async move { api::get_json(port, &path) }).await;
            let Some(out) = res.ok().and_then(|v| v.get("output").and_then(Value::as_str).map(str::to_owned)) else { return };
            let _ = this.update(cx, |_, cx| {
                live.borrow_mut().emu.feed(out.as_bytes());
                cx.notify();
            });
        })
        .detach();
    }

    /// The titlebar's terminal button (`spawnNewTerminal`): a bare shell in
    /// the active session's folder. The tab appears on `terminal_created`.
    pub(crate) fn spawn_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(s) = self.active_session() else { return };
        let (sid, cwd) = (s.id.clone(), if s.cwd.is_empty() { "/".to_owned() } else { s.cwd.clone() });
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
            if newly_open || grid.get().is_none() {
                grid.set(None);
                for _ in 0..20 {
                    if grid.get().is_some() {
                        break;
                    }
                    cx.background_executor().timer(std::time::Duration::from_millis(16)).await;
                }
            }
            if let Some((cols, rows)) = grid.get() {
                body["cols"] = cols.into();
                body["rows"] = rows.into();
            }
            let path = format!("/sessions/{session_id}/terminals");
            let res = cx.background_executor().spawn(async move { api::send_json(port, "POST", &path, &body) }).await;
            match res {
                Ok(v) => {
                    let Some(info) = v.get("terminal").and_then(|t| serde_json::from_value::<TermInfo>(t.clone()).ok()) else { return };
                    let _ = this.update(cx, |this, cx| {
                        let list = this.terminals.lists.entry(session_id.clone()).or_default();
                        let id = info.proc_id.clone();
                        if !list.iter().any(|t| t.proc_id == id) {
                            list.push(info);
                        }
                        this.show_terminal(&session_id, &id, cx);
                    });
                }
                Err(e) => eprintln!("codiby: create terminal: {e}"),
            }
        })
        .detach();
    }

    /// Close === kill (`deleteTerminal`); the tab goes on `terminal_removed`.
    pub(crate) fn kill_terminal(&mut self, session_id: &str, proc_id: &str, cx: &mut Context<Self>) {
        let path = format!("/sessions/{session_id}/terminals/{proc_id}");
        let port = self.port_for(session_id);
        cx.background_executor()
            .spawn(async move {
                if let Err(e) = api::send_json(port, "DELETE", &path, &Value::Null) {
                    eprintln!("codiby: kill terminal: {e}");
                }
            })
            .detach();
    }

    pub(crate) fn focus_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let f = self.terminals.focus.get_or_insert_with(|| cx.focus_handle()).clone();
        window.focus(&f, cx);
    }

    pub(crate) fn live_terminal(&self, proc_id: &str) -> Option<LiveRef> {
        self.terminals.live.get(proc_id).cloned()
    }
}

/// Snapshot aid. `CODIBY_SNAPSHOT_TERMINAL=new|first|<procId>` opens the
/// pane on a fresh shell (killed after the shot), the session's first
/// terminal, or a given one. `CODIBY_SNAPSHOT_TERMINAL_KEYS` is typed into
/// it through the window's key dispatch; `{enter}`, `{ctrl-c}`, `{up}`…
/// are keystrokes, everything else literal characters.
#[cfg(feature = "snapshot")]
pub(crate) mod snapshot {
    use std::time::Duration;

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

    /// Returns the terminal it created, for `kill` after the shot.
    pub(crate) async fn run(view: Entity<CodibyApp>, window: AnyWindowHandle, cx: &mut AsyncApp) -> Option<(String, String)> {
        let mode = std::env::var("CODIBY_SNAPSHOT_TERMINAL").ok()?;
        let sid = cx.update(|cx| view.read(cx).active.clone())?;
        let mut created = None;
        if mode == "new" {
            let _ = cx.update_window(window, |_, window, cx| view.update(cx, |v, cx| v.spawn_terminal(window, cx)));
            cx.background_executor().timer(Duration::from_millis(2500)).await;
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
        let _ = cx.update_window(window, |_, window, _| window.refresh());
        cx.background_executor().timer(Duration::from_millis(1200)).await;
        if let Ok(spec) = std::env::var("CODIBY_SNAPSHOT_TERMINAL_KEYS") {
            for k in keystrokes(&spec) {
                let _ = cx.update_window(window, |_, window, cx| window.dispatch_keystroke(k, cx));
                cx.background_executor().timer(Duration::from_millis(15)).await;
            }
            cx.background_executor().timer(Duration::from_millis(2000)).await;
        }
        created
    }

    pub(crate) fn kill(session_id: &str, proc_id: &str) {
        let path = format!("/sessions/{session_id}/terminals/{proc_id}");
        match crate::api::send_json(crate::api::server_port(), "DELETE", &path, &serde_json::Value::Null) {
            Ok(_) => eprintln!("snapshot: killed terminal {proc_id}"),
            Err(e) => eprintln!("snapshot: kill terminal {proc_id}: {e}"),
        }
    }
}
