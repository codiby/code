//! Composer selects (`ChatComposer.tsx`): model, effort and permission mode
//! for the open session, plus the folder of a new one, and creating that
//! session on the first send (`POST /sessions`, as `claude-client.ts` does).

use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::json;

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
    Provider,
}

#[derive(Clone, Debug)]
pub(crate) enum Pick {
    Model(String),
    Effort(String),
    Mode(String),
    Folder(String),
    Host(Option<String>),
    Provider(String),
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
    /// Provider picked here (`None`: the last one used).
    pub provider: Option<String>,
    /// Main repository when `cwd` is a worktree made or picked here: the
    /// session files under it (`group_cwd`).
    #[allow(dead_code)]
    pub worktree_origin: Option<String>,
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

    /// The new session's folder. None until one is picked: sending without
    /// one hands the request to a direct chat (the unpinned composer).
    pub(crate) fn draft_cwd(&self) -> Option<String> {
        self.draft.cwd.clone()
    }

    /// Folders of open sessions, most recently used first, then project folders.
    pub(crate) fn recent_folders(&self) -> Vec<String> {
        let host = self.composer_session().map(|s| s.remote_id.as_deref()).unwrap_or(self.draft.host.as_deref());
        self.recent_folders_for(host)
    }

    pub(crate) fn recent_folders_for(&self, host: Option<&str>) -> Vec<String> {
        // Only the target host's folders: `/Users/…` means nothing on a remote.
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

    pub(crate) fn apply_pick(&mut self, pick: Pick, cx: &mut Context<Self>) {
        self.open_menu = None;
        let Some(sid) = self.composer_target() else {
            match pick {
                Pick::Model(m) => self.draft.model = Some(m).filter(|m| !m.is_empty()),
                Pick::Effort(e) => self.draft.effort = Some(e).filter(|e| !e.is_empty()),
                Pick::Mode(m) => self.draft.mode = Some(m),
                Pick::Folder(f) => {
                    self.draft.cwd = Some(f);
                    self.draft.worktree_origin = None;
                    self.launch.worktree = None;
                }
                Pick::Host(h) => {
                    self.draft.host_picked = true;
                    // The folder can't follow to another machine (`changeTarget`):
                    // it falls back to the new host's most recent one.
                    if h != self.draft.host {
                        self.draft.host = h;
                        self.draft.cwd = self.recent_folders().into_iter().next();
                        self.draft.worktree_origin = None;
                        self.launch.worktree = None;
                    }
                }
                Pick::Provider(p) => self.pick_provider(p),
            }
            return;
        };
        if crate::new_session::is_instant_pending(&sid) {
            match pick {
                Pick::Model(m) => self.update_pending_settings(&sid, Some(m), None, None),
                Pick::Effort(e) => self.update_pending_settings(&sid, None, Some(e), None),
                Pick::Mode(m) => self.update_pending_settings(&sid, None, None, Some(m)),
                Pick::Provider(p) => self.switch_empty_session(sid, Some(p), None, None, cx),
                Pick::Folder(f) => self.switch_empty_session(sid, None, Some(f), None, cx),
                Pick::Host(h) => self.switch_empty_session(sid, None, None, Some(h), cx),
            }
            return;
        }
        match pick {
            Pick::Provider(p) => {
                if self.is_session_empty(&sid) {
                    self.switch_empty_session(sid, Some(p), None, None, cx);
                } else {
                    self.switch_active_session_provider(sid, p, cx);
                }
                return;
            }
            Pick::Folder(f) => {
                self.switch_empty_session(sid, None, Some(f), None, cx);
                return;
            }
            Pick::Host(h) => {
                self.switch_empty_session(sid, None, None, Some(h), cx);
                return;
            }
            _ => {}
        }
        let client = self.client_for(&sid).clone();
        let port = self.port_for(&sid);
        match pick {
            Pick::Model(m) => {
                client.send(json!({"type": "set_model", "sessionId": sid, "model": m}));
                let next = Some(m).filter(|m| !m.is_empty());
                self.patch_session_row(&sid, |s| s.model = next.clone());
            }
            Pick::Effort(e) => {
                client.send(json!({"type": "set_effort", "sessionId": sid, "effort": e}));
                let next = Some(e).filter(|e| !e.is_empty());
                self.patch_session_row(&sid, |s| s.effort = next.clone());
            }
            Pick::Mode(m) => {
                client.send(json!({"type": "set_permission_mode", "sessionId": sid, "mode": m}));
                self.patch_session_row(&sid, |s| s.permission_mode = m.clone());
                std::thread::spawn(move || {
                    let _ = api::send_json(port, "PATCH", &format!("/sessions/{sid}"), &json!({"permissionMode": m}));
                });
            }
            Pick::Folder(_) | Pick::Host(_) | Pick::Provider(_) => {}
        }
    }

    /// A select chip with its popover menu above it.
    pub(crate) fn select_chip(&self, which: Menu, label: String, danger: bool, cx: &mut Context<Self>) -> AnyElement {
        let id: &'static str = match which {
            Menu::Model => "sel-model",
            Menu::Effort => "sel-effort",
            Menu::Mode => "sel-mode",
            Menu::Folder => "sel-folder",
            Menu::Host => "sel-host",
            Menu::Provider => "sel-provider",
        };
        let chip = div()
            .id(id)
            .h(px(28.))
            .flex_none()
            .pl(px(10.))
            .pr(px(8.))
            .rounded(px(9.))
            .flex()
            .items_center()
            .gap(px(6.))
            .whitespace_nowrap()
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
                let provider = self.composer_provider();
                let default_id = self.host_default_model(&provider);
                let mut v = vec![(
                    match &default_id {
                        Some(id) => format!("Default ({})", self.model_label(id)),
                        None => "Default".into(),
                    },
                    None,
                    current.is_empty(),
                    Pick::Model(String::new()),
                )];
                v.extend(self.models_of(&provider).iter().map(|m| (m.label.clone(), None, m.id == current, Pick::Model(m.id.clone()))));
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
                let current = self
                    .composer_session()
                    .map(|s| s.cwd.clone())
                    .or_else(|| self.draft_cwd())
                    .unwrap_or_default();
                self.recent_folders()
                    .into_iter()
                    .map(|f| {
                        let rel = home_relative(&f);
                        let sub = if rel.is_empty() { "~".to_owned() } else if rel.starts_with('/') { rel } else { format!("~/{rel}") };
                        (short_cwd(&f), Some(sub), f == current, Pick::Folder(f))
                    })
                    .collect()
            }
            Menu::Provider => {
                let current = self.composer_provider();
                crate::new_session::PROVIDERS
                    .iter()
                    .filter(|(k, _)| self.usable_provider(k))
                    .map(|(k, l)| (l.to_string(), None, *k == current, Pick::Provider(k.to_string())))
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
            let dot = match &pick {
                Pick::Provider(p) => Some(crate::new_session::provider_color(p)),
                _ => None,
            };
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
                        this.apply_pick(pick.clone(), cx);
                        cx.notify();
                    }))
                    .when_some(dot, |d, c| d.child(div().size(px(9.)).flex_none().rounded(px(2.5)).bg(c)))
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
