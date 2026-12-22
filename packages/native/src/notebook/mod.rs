//! The session notebook: a block document beside the chat that the user and the
//! agent edit together (packages/core/notebook/).

pub mod doc;
mod links;
mod table;
pub mod view;

use std::collections::{HashMap, HashSet};

use gpui_kit::*;
use serde_json::Value;

use crate::app::CodibyApp;
use crate::dock::Slot;
use view::{NotebookEvent, NotebookView};

/// The app's notebooks: one view per session that has opened its notebook.
#[derive(Default)]
pub(crate) struct Notebooks {
    views: HashMap<String, Entity<NotebookView>>,
    /// Sessions whose notebook tab is in the dock.
    pub open: HashSet<String>,
    /// Where a newly opened notebook tab goes.
    pub slot: Option<Slot>,
    subs: Vec<Subscription>,
}

impl CodibyApp {
    /// `open_notebook`, `notebook_update` and `notebook_presence` frames.
    pub(crate) fn on_notebook_frame(&mut self, kind: &str, frame: &Value, cx: &mut Context<Self>) -> bool {
        if !matches!(kind, "open_notebook" | "notebook_update" | "notebook_presence") {
            return false;
        }
        let Some(sid) = frame.get("sessionId").and_then(Value::as_str).map(str::to_owned) else { return true };
        match kind {
            "open_notebook" => self.open_notebook(&sid, cx),
            "notebook_update" => {
                if let Some(v) = self.notebooks.views.get(&sid).cloned() {
                    v.update(cx, |v, cx| v.on_update_frame(frame, cx));
                }
            }
            _ => {
                if let Some(v) = self.notebooks.views.get(&sid).cloned() {
                    v.update(cx, |v, cx| v.on_presence_frame(frame, cx));
                }
            }
        }
        true
    }

    pub(crate) fn notebook_view(&mut self, sid: &str, cx: &mut Context<Self>) -> Entity<NotebookView> {
        if let Some(v) = self.notebooks.views.get(sid) {
            return v.clone();
        }
        let port = self.port_for(sid);
        let v = cx.new(|cx| NotebookView::new(sid.to_owned(), port, cx));
        let sub = cx.subscribe(&v, |this, _, ev: &NotebookEvent, cx| match ev {
            NotebookEvent::AskAbout { block, label } => this.quote_notebook_block(block, label, cx),
            NotebookEvent::OpenAppLink(url) => {
                if let Some(id) = url.strip_prefix("codiby-session:") {
                    this.open_session(id.to_owned(), cx);
                } else if let Some(path) = url.strip_prefix("codiby-file:") {
                    this.open_file(path.to_owned(), cx);
                }
            }
        });
        self.notebooks.subs.push(sub);
        self.notebooks.views.insert(sid.to_owned(), v.clone());
        v
    }

    /// Show the session's notebook tab (creating its view on first use).
    pub(crate) fn open_notebook(&mut self, sid: &str, cx: &mut Context<Self>) {
        self.notebook_view(sid, cx);
        self.notebooks.open.insert(sid.to_owned());
        self.show_notebook_tab(sid, cx);
        cx.notify();
    }

    pub(crate) fn close_notebook(&mut self, sid: &str, cx: &mut Context<Self>) {
        self.notebooks.open.remove(sid);
        cx.notify();
    }

    pub(crate) fn render_notebook_body(&mut self, sid: &str, cx: &mut Context<Self>) -> AnyElement {
        let v = self.notebook_view(sid, cx);
        div().flex_1().min_h_0().child(v).into_any_element()
    }
}

impl CodibyApp {
    /// Bring the notebook tab forward: unhide the panel and activate the tab in
    /// whichever pane holds it (sync_session_panes adds it on the next render).
    fn show_notebook_tab(&mut self, sid: &str, cx: &mut Context<Self>) {
        if self.notebooks.slot.unwrap_or(Slot::Panel) == Slot::Panel {
            self.reveal_panel(cx);
        }
        let tab = crate::dock_panes::PaneTab::Notebook;
        if let Some(sp) = self.dock.panes.get_mut(sid) {
            if let Some((_, pane_id)) = sp.find_tab_slot(&tab) {
                if let Some(p) = sp.find_pane_mut(pane_id) {
                    p.activate(&tab);
                }
            }
        }
    }
}

impl CodibyApp {
    /// ✦ on a notebook block: put a reference to it in the composer, so the
    /// user's next message is about that block. The agent finds it with
    /// notebook_read by its id.
    fn quote_notebook_block(&mut self, block: &str, label: &str, cx: &mut Context<Self>) {
        let text = format!("[notebook · {label} · {block}] ");
        let composer = self.composer.clone();
        let _ = cx.update_window(self.main_window, |_, window, cx| {
            composer.update(cx, |s, cx| {
                s.insert(text, window, cx);
                s.focus(window, cx);
            });
        });
    }
}

#[cfg(feature = "snapshot")]
impl CodibyApp {
    /// `CODIBY_SNAPSHOT_NOTEBOOK_CURSOR=<block id>`: the agent's cursor heads to that block.
    pub(crate) fn notebook_point(&mut self, sid: &str, block: &str, cx: &mut Context<Self>) {
        if let Some(v) = self.notebooks.views.get(sid).cloned() {
            let frame = serde_json::json!({"sessionId": sid, "phase": "point", "blocks": [block]});
            v.update(cx, |v, cx| v.on_presence_frame(&frame, cx));
        }
    }

    pub(crate) fn notebook_selftest_links(&mut self, sid: &str) -> Option<Entity<NotebookView>> {
        self.notebooks.views.get(sid).cloned()
    }

    pub(crate) fn notebook_selftest_menu(&mut self, sid: &str, which: &str, cx: &mut Context<Self>) {
        if let Some(v) = self.notebooks.views.get(sid).cloned() {
            v.update(cx, |v, cx| v.selftest_menu(which, cx));
        }
    }

    pub(crate) fn notebook_selftest_agent_typing(&mut self, sid: &str, cx: &mut Context<Self>) {
        if let Some(v) = self.notebooks.views.get(sid).cloned() {
            v.update(cx, |v, cx| v.selftest_agent_typing(cx));
        }
    }

    pub(crate) fn notebook_selftest(&mut self, sid: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(v) = self.notebooks.views.get(sid).cloned() {
            v.update(cx, |v, cx| v.selftest_type(window, cx));
        }
    }
}
