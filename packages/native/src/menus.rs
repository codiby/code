//! Composer selects (`ChatComposer.tsx`): model, effort and permission mode
//! for the open session, plus the folder of a new one, and creating that
//! session on the first send (`POST /sessions`, as `claude-client.ts` does).

use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};

use crate::api;
use crate::app::CodibyApp;
use crate::format::{home_relative, short_cwd};
use crate::theme;
use crate::ui::icon;

pub(crate) const EFFORTS: &[(&str, &str)] =
    &[("low", "Low"), ("medium", "Medium"), ("high", "High"), ("xhigh", "X-High"), ("max", "Max")];
pub(crate) const MODES: &[(&str, &str)] =
    &[("default", "Default"), ("acceptEdits", "Accept Edits"), ("plan", "Plan"), ("bypassPermissions", "Bypass All")];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Menu {
    Model,
    Effort,
    Mode,
    Folder,
    Host,
}

#[derive(Clone, Debug)]
pub(crate) enum Pick {
    Model(String),
    Effort(String),
    Mode(String),
    Folder(String),
    Host(Option<String>),
}

/// Choices for a session that does not exist yet.
#[derive(Clone, Debug, Default)]
pub(crate) struct Draft {
    pub cwd: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub mode: Option<String>,
    /// Remote the session will run on (`None` = this machine).
    pub host: Option<String>,
    /// The user chose a host; until then the chip reads "Host".
    pub host_picked: bool,
}

impl CodibyApp {
    /// The session the composer acts on (see `composer_target`).
    pub(crate) fn composer_session(&self) -> Option<&crate::api::SessionInfo> {
        let id = self.composer_target()?;
        self.sessions.iter().find(|s| s.id == id)
    }

    /// Current values: the open session's, else the draft's.
    pub(crate) fn current_model(&self) -> Option<String> {
        match self.composer_session() {
            Some(s) => s.model.clone().filter(|m| !m.is_empty()),
            None => self.draft.model.clone(),
        }
    }

    pub(crate) fn current_effort(&self) -> Option<String> {
        match self.composer_session() {
            Some(s) => s.effort.clone().filter(|e| !e.is_empty()),
            None => self.draft.effort.clone(),
        }
    }

    pub(crate) fn current_mode(&self) -> String {
        match self.composer_session() {
            Some(s) if !s.permission_mode.is_empty() => s.permission_mode.clone(),
            Some(_) => "bypassPermissions".into(),
            None => self.draft.mode.clone().unwrap_or_else(|| self.default_mode()),
        }
    }

    fn default_mode(&self) -> String {
        self.host_default_mode().unwrap_or_else(|| "default".into())
    }

    /// The new session's folder: the draft's, else the most recently used one.
    pub(crate) fn draft_cwd(&self) -> Option<String> {
        self.draft.cwd.clone().or_else(|| self.recent_folders().into_iter().next())
    }

    /// Folders of open sessions, most recently used first, then project folders.
    pub(crate) fn recent_folders(&self) -> Vec<String> {
        // Only the draft host's folders: `/Users/…` means nothing on a remote.
        let host = self.draft.host.as_deref();
        let mut by_recent: Vec<_> = self
            .sessions
            .iter()
            .filter(|s| !s.cwd.is_empty() && s.status != "archived" && s.remote_id.as_deref() == host)
            .collect();
        by_recent.sort_by(|a, b| b.last_sent_at.total_cmp(&a.last_sent_at));
        let mut out: Vec<String> = Vec::new();
        let projects = self.prefs.iter().flat_map(|p| {
            p.projects.iter().flat_map(|p| {
                p.folders.iter().zip(&p.folder_hosts).filter(|(_, h)| self.folder_on_host(h, host)).map(|(f, _)| f.clone())
            })
        });
        for cwd in by_recent.into_iter().map(|s| s.cwd.clone()).chain(projects) {
            if !out.contains(&cwd) && !cwd.contains("/.wt/") {
                out.push(cwd);
            }
        }
        out.truncate(14);
        out
    }

    pub(crate) fn toggle_menu(&mut self, m: Menu) {
        self.open_menu = if self.open_menu == Some(m) { None } else { Some(m) };
    }

    pub(crate) fn apply_pick(&mut self, pick: Pick) {
        self.open_menu = None;
        let Some(sid) = self.composer_target() else {
            match pick {
                Pick::Model(m) => self.draft.model = Some(m).filter(|m| !m.is_empty()),
                Pick::Effort(e) => self.draft.effort = Some(e).filter(|e| !e.is_empty()),
                Pick::Mode(m) => self.draft.mode = Some(m),
                Pick::Folder(f) => self.draft.cwd = Some(f),
                Pick::Host(h) => {
                    // The folder can't follow to another machine (`changeTarget`).
                    if h != self.draft.host {
                        self.draft.cwd = None;
                    }
                    self.draft.host = h;
                    self.draft.host_picked = true;
                }
            }
            return;
        };
        let client = self.client_for(&sid).clone();
        let port = self.port_for(&sid);
        let session = self.sessions.iter_mut().find(|s| s.id == sid);
        match pick {
            Pick::Model(m) => {
                client.send(json!({"type": "set_model", "sessionId": sid, "model": m}));
                if let Some(s) = session {
                    s.model = Some(m).filter(|m| !m.is_empty());
                }
            }
            Pick::Effort(e) => {
                client.send(json!({"type": "set_effort", "sessionId": sid, "effort": e}));
                if let Some(s) = session {
                    s.effort = Some(e).filter(|e| !e.is_empty());
                }
            }
            Pick::Mode(m) => {
                client.send(json!({"type": "set_permission_mode", "sessionId": sid, "mode": m}));
                if let Some(s) = session {
                    s.permission_mode = m.clone();
                }
                std::thread::spawn(move || {
                    let _ = api::send_json(port, "PATCH", &format!("/sessions/{sid}"), &json!({"permissionMode": m}));
                });
            }
            Pick::Folder(_) | Pick::Host(_) => {}
        }
    }

    /// The first send from the new-session stage: create the session with
    /// the draft's choices, open it, then send the text.
    pub(crate) fn create_session_and_send(&mut self, text: String, images: Value, cx: &mut Context<Self>) {
        let Some(cwd) = self.draft_cwd() else { return };
        let body = json!({
            "cwd": cwd,
            "model": self.draft.model,
            "effort": self.draft.effort,
            "permissionMode": self.current_mode(),
            "provider": "claude",
            "defer_start": true,
        });
        // A remote session is created on the remote's own bridge, through its
        // tunnel (`createSession`); port 0 (tunnel down) fails, never local.
        let host = self.draft.host.clone();
        let port = self.host_port(host.as_deref());
        cx.spawn(async move |this, cx| {
            let res = cx.background_executor().spawn(async move { api::send_json(port, "POST", "/sessions", &body) }).await;
            let _ = this.update(cx, |this, cx| {
                match res.ok().and_then(|v| v.get("id").and_then(Value::as_str).map(str::to_owned)) {
                    Some(id) => {
                        this.draft = Draft::default();
                        this.note_session_host(&id, host.as_deref());
                        this.select_session(id.clone(), cx);
                        this.client_for(&id).send_message_with_images(&id, &text, images);
                    }
                    None => eprintln!("codiby: could not create a session in {cwd} on {}", host.as_deref().unwrap_or("this machine")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// A select chip with its popover menu above it.
    pub(crate) fn select_chip(&self, which: Menu, label: String, danger: bool, cx: &mut Context<Self>) -> AnyElement {
        let id: &'static str = match which {
            Menu::Model => "sel-model",
            Menu::Effort => "sel-effort",
            Menu::Mode => "sel-mode",
            Menu::Folder => "sel-folder",
            Menu::Host => "sel-host",
        };
        let chip = div()
            .id(id)
            .h(px(28.))
            .pl(px(10.))
            .pr(px(8.))
            .rounded(px(9.))
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(if danger { theme::rose_300() } else { theme::zinc_400() })
            .when(danger, |d| d.bg(theme::red_500_10()))
            .when(self.open_menu == Some(which), |d| d.bg(theme::surface_lighter()))
            .hover(|s| s.bg(theme::surface_lighter()))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.toggle_menu(which);
                cx.notify();
            }))
            .child(label)
            .child(icon(IconName::ChevronDown, 12., if danger { theme::rose_300() } else { theme::zinc_500() }));
        div()
            .relative()
            .child(chip)
            .when(self.open_menu == Some(which), |d| d.child(self.render_menu(which, Anchor::BottomLeft, cx)))
            .into_any_element()
    }

    /// The popover itself, anchored to its parent's top-left corner.
    pub(crate) fn render_menu(&self, which: Menu, corner: Anchor, cx: &mut Context<Self>) -> AnyElement {
        let items: Vec<(String, Option<String>, bool, Pick)> = match which {
            Menu::Model => {
                let current = self.current_model().unwrap_or_default();
                let default_id = self.host_default_model("claude");
                let mut v = vec![(
                    match &default_id {
                        Some(id) => format!("Default ({})", self.model_label(id)),
                        None => "Default".into(),
                    },
                    None,
                    current.is_empty(),
                    Pick::Model(String::new()),
                )];
                v.extend(self.model_choices.iter().map(|m| (m.label.clone(), None, m.id == current, Pick::Model(m.id.clone()))));
                v
            }
            Menu::Effort => {
                let current = self.current_effort().unwrap_or_default();
                let mut v = vec![("Default".to_owned(), None, current.is_empty(), Pick::Effort(String::new()))];
                v.extend(EFFORTS.iter().map(|(id, l)| (l.to_string(), None, *id == current, Pick::Effort(id.to_string()))));
                v
            }
            Menu::Mode => {
                let current = self.current_mode();
                MODES.iter().map(|(id, l)| (l.to_string(), None, *id == current, Pick::Mode(id.to_string()))).collect()
            }
            Menu::Folder => {
                let current = self.draft_cwd().unwrap_or_default();
                self.recent_folders()
                    .into_iter()
                    .map(|f| {
                        let rel = home_relative(&f);
                        let sub = if rel.is_empty() { "~".to_owned() } else if rel.starts_with('/') { rel } else { format!("~/{rel}") };
                        (short_cwd(&f), Some(sub), f == current, Pick::Folder(f))
                    })
                    .collect()
            }
            Menu::Host => self
                .host_menu_items()
                .into_iter()
                .map(|(label, sub, selected, host)| (label, sub, selected, Pick::Host(host)))
                .collect(),
        };
        let mut list = div()
            .id("menu")
            .min_w(px(200.))
            .max_w(px(360.))
            .p(px(4.))
            .rounded(px(10.))
            .bg(theme::surface_light())
            .border_1()
            .border_color(theme::border_light())
            .shadow(vec![BoxShadow {
                color: hsla(0., 0., 0., 0.4),
                offset: point(px(0.), px(8.)),
                blur_radius: px(24.),
                spread_radius: px(0.),
                inset: false,
            }])
            .max_h(px(320.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.open_menu = None;
                cx.notify();
            }));
        for (i, (label, sub, selected, pick)) in items.into_iter().enumerate() {
            list = list.child(
                div()
                    .id(("menu-item", i))
                    .h(px(if sub.is_some() { 40. } else { 28. }))
                    .px(px(8.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .hover(|s| s.bg(theme::surface_lighter()))
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.apply_pick(pick.clone());
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().truncate().text_size(px(12.)).text_color(theme::zinc_200()).child(label))
                            .when_some(sub, |d, s| d.child(div().truncate().text_size(px(11.)).text_color(theme::zinc_500()).child(s))),
                    )
                    .when(selected, |d| d.child(icon(IconName::Check, 13., theme::zinc_300()))),
            );
        }
        let offset = match corner {
            Anchor::BottomLeft | Anchor::BottomRight => point(px(0.), px(-6.)),
            _ => point(px(0.), px(34.)),
        };
        div()
            .absolute()
            .top_0()
            .left_0()
            .child(deferred(anchored().anchor(corner).offset(offset).snap_to_window_with_margin(px(8.)).child(list)).with_priority(1))
            .into_any_element()
    }
}
