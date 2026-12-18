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

const BYPASS_WARN_KEY: &str = "bypass-warning-dismissed";

pub(crate) fn effort_bars_level(effort: Option<&str>) -> u8 {
    match effort.unwrap_or("") {
        "low" => 1,
        "medium" => 2,
        "high" => 3,
        "xhigh" | "max" => 4,
        _ => 0,
    }
}

pub(crate) fn render_effort_bars(level: u8) -> Div {
    let mut row = div().flex().items_end().gap(px(1.5)).h(px(11.));
    for idx in 1..=4u8 {
        let h = match idx {
            1 => 4.,
            2 => 6.5,
            3 => 9.,
            _ => 11.,
        };
        let active = idx <= level;
        row = row.child(
            div()
                .w(px(2.))
                .h(px(h))
                .rounded(px(1.))
                .bg(if active { theme::zinc_300() } else { theme::zinc_600() }),
        );
    }
    row
}

#[derive(Clone, Debug)]
pub(crate) enum Pick {
    Model(String),
    Effort(String),
    Mode(String),
    Folder(String),
    Host(Option<String>),
    /// A folder together with the host it is on (the folder menu and picker).
    Place { host: Option<String>, cwd: String },
    Provider(String),
    SetDefaultModel { provider: String, model: String },
    SetDefaultMode(String),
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
        match pick {
            Pick::SetDefaultModel { provider, model } => {
                let port = self.active_port();
                let mut map = self.default_models.clone();
                if model.is_empty() {
                    map.remove(&provider);
                } else {
                    map.insert(provider.clone(), model.clone());
                }
                self.default_models = map.clone();
                if let Some(rid) = self.composer_host() {
                    if let Some(r) = self.remotes.list.iter_mut().find(|r| r.id == rid) {
                        if model.is_empty() {
                            r.default_models.remove(&provider);
                        } else {
                            r.default_models.insert(provider.clone(), model.clone());
                        }
                    }
                }
                let body = json!({ "defaultModels": map });
                std::thread::spawn(move || {
                    let _ = api::send_json(port, "POST", "/preferences/update", &body);
                });
                return;
            }
            Pick::SetDefaultMode(mode) => {
                let port = self.active_port();
                self.default_permission_mode = Some(mode.clone());
                if let Some(rid) = self.composer_host() {
                    if let Some(r) = self.remotes.list.iter_mut().find(|r| r.id == rid) {
                        r.default_mode = Some(mode.clone());
                    }
                }
                let body = json!({ "defaultPermissionMode": mode });
                std::thread::spawn(move || {
                    let _ = api::send_json(port, "POST", "/preferences/update", &body);
                });
                return;
            }
            Pick::Mode(ref m) if m == "bypassPermissions" && self.current_mode() != "bypassPermissions" && !self.bypass_warning_dismissed() => {
                self.pending_bypass = Some(self.composer_target());
                return;
            }
            _ => {}
        }
        self.apply_pick_confirmed(pick, cx);
    }

    pub(crate) fn bypass_warning_dismissed(&self) -> bool {
        self.layout.stored(BYPASS_WARN_KEY).as_deref() == Some("1")
    }

    pub(crate) fn confirm_bypass_warning(&mut self, remember: bool, cx: &mut Context<Self>) {
        let target = self.pending_bypass.take();
        if remember {
            self.layout.store(BYPASS_WARN_KEY, "1");
        }
        if target.is_some() {
            self.apply_pick_confirmed(Pick::Mode("bypassPermissions".into()), cx);
        }
        cx.notify();
    }

    pub(crate) fn render_bypass_warning_modal(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.pending_bypass.as_ref()?;
        Some(
            div()
                .id("bypass-warning-backdrop")
                .absolute()
                .inset_0()
                .bg(hsla(0., 0., 0., 0.55))
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    this.pending_bypass = None;
                    cx.notify();
                }))
                .child(
                    div()
                        .id("bypass-warning-card")
                        .w(px(420.))
                        .p(px(20.))
                        .rounded(px(14.))
                        .bg(theme::surface())
                        .border_1()
                        .border_color(theme::border_light())
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(icon(IconName::TriangleAlert, 16., theme::rose_300()))
                                .child(
                                    div()
                                        .text_size(px(14.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::zinc_100())
                                        .child("Enable Bypass All Permissions?"),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(12.5))
                                .line_height(px(18.))
                                .text_color(theme::zinc_400())
                                .child("Bypass All automatically approves every file edit, shell command, and tool call without asking for confirmation. Only enable this in trusted repositories."),
                        )
                        .child(
                            div()
                                .pt(px(4.))
                                .flex()
                                .items_center()
                                .justify_end()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .id("bypass-cancel")
                                        .h(px(30.))
                                        .px(px(12.))
                                        .rounded(px(8.))
                                        .border_1()
                                        .border_color(theme::border_light())
                                        .flex()
                                        .items_center()
                                        .text_size(px(12.))
                                        .text_color(theme::zinc_300())
                                        .hover(|s| s.bg(theme::surface_lighter()))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.pending_bypass = None;
                                            cx.notify();
                                        }))
                                        .child("Cancel"),
                                )
                                .child(
                                    div()
                                        .id("bypass-confirm")
                                        .h(px(30.))
                                        .px(px(12.))
                                        .rounded(px(8.))
                                        .bg(theme::rgb(0xbe123c))
                                        .hover(|s| s.bg(theme::rgb(0xe11d48)))
                                        .flex()
                                        .items_center()
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(gpui_kit::white())
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.confirm_bypass_warning(true, cx);
                                        }))
                                        .child("Enable Bypass All"),
                                ),
                        ),
                )
                .into_any_element(),
        )
    }

    fn apply_pick_confirmed(&mut self, pick: Pick, cx: &mut Context<Self>) {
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
                Pick::Place { host, cwd } => {
                    self.draft.host_picked = true;
                    self.draft.host = host;
                    self.draft.cwd = Some(cwd);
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
                Pick::SetDefaultModel { .. } | Pick::SetDefaultMode(_) => {}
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
                Pick::Place { host, cwd } => self.switch_empty_session(sid, None, Some(cwd), Some(host), cx),
                Pick::SetDefaultModel { .. } | Pick::SetDefaultMode(_) => {}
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
            Pick::Place { host, cwd } => {
                self.switch_empty_session(sid, None, Some(cwd), Some(host), cx);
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
                    let _ = api::send_json(port, "POST", &format!("/sessions/{sid}/update"), &json!({"permissionMode": m}));
                });
            }
            Pick::Folder(_) | Pick::Host(_) | Pick::Place { .. } | Pick::Provider(_) | Pick::SetDefaultModel { .. } | Pick::SetDefaultMode(_) => {}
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
        if which == Menu::Folder {
            return self.render_folder_menu(corner, cx);
        }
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
                v.extend(
                    self.models_of(&provider)
                        .iter()
                        .map(|m| (m.display_label(&provider), None, m.id == current, Pick::Model(m.id.clone()))),
                );
                if !current.is_empty() {
                    let cur_label = self.model_label(&current);
                    let footer = if default_id.as_deref() == Some(current.as_str()) {
                        format!("New sessions: {cur_label}")
                    } else {
                        format!("Use {cur_label} for new sessions")
                    };
                    v.push((
                        footer,
                        None,
                        false,
                        Pick::SetDefaultModel { provider, model: current },
                    ));
                }
                v
            }
            Menu::Effort => {
                let current = self.current_effort().unwrap_or_default();
                let provider = self.composer_provider();
                let model = self.current_model();
                let mut v = vec![("Default".to_owned(), None, current.is_empty(), Pick::Effort(String::new()))];
                v.extend(
                    self.efforts_of(&provider, model.as_deref())
                        .into_iter()
                        .map(|(id, l)| (l, None, id == current, Pick::Effort(id))),
                );
                v
            }
            Menu::Mode => {
                let current = self.current_mode();
                let def_mode = self.default_mode();
                fn mode_label_of(id: &str) -> &str {
                    MODES.iter().find(|(k, _)| *k == id).map_or(id, |(_, l)| *l)
                }
                let mut v: Vec<(String, Option<String>, bool, Pick)> =
                    MODES.iter().map(|(id, l)| (l.to_string(), None, *id == current, Pick::Mode(id.to_string()))).collect();
                let footer = if current == def_mode {
                    format!("New sessions: {}", mode_label_of(&def_mode))
                } else {
                    format!("Use {} for new sessions", mode_label_of(&current))
                };
                v.push((footer, None, false, Pick::SetDefaultMode(current)));
                v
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
            let is_footer = matches!(pick, Pick::SetDefaultModel { .. } | Pick::SetDefaultMode(_));
            if is_footer {
                list = list.child(div().my(px(4.)).h(px(1.)).w_full().bg(theme::border()));
            }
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
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(if is_footer { 11.5 } else { 12. }))
                                    .text_color(if is_footer { theme::zinc_400() } else { theme::zinc_200() })
                                    .child(label),
                            )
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
