//! Where a new session runs: the folder menu of the new-session stage (and of
//! the composer's folder chip) and the "Open folder" picker.
//!
//! The host is no longer a chip of its own. The menu lists the recent folders
//! of every host (a remote's carry its name as a tag) under an "Open folder…"
//! row; the picker shows the hosts on top and browses the chosen one through
//! its bridge (`GET /folders`). Picking a folder picks its host with it.

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::json;

use crate::api;
use crate::app::{CodibyApp, urlencode};
use crate::format::short_cwd;
use crate::menus::Pick;
use crate::theme;
use crate::ui::icon;

const MAX_RECENTS: usize = 14;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Dir {
    pub(crate) name: String,
    pub(crate) path: String,
    pub(crate) git_branch: Option<String>,
}

pub(crate) struct Picker {
    /// `None` = this machine.
    pub(crate) host: Option<String>,
    pub(crate) path: String,
    pub(crate) parent: Option<String>,
    pub(crate) home: Option<String>,
    pub(crate) dirs: Vec<Dir>,
    pub(crate) loading: bool,
    pub(crate) error: Option<String>,
    /// Name of the highlighted subfolder; Open uses it, else `path`.
    pub(crate) selected: Option<String>,
    pub(crate) focus: FocusHandle,
    /// Bumped per load, so a slow answer for a folder left behind is dropped.
    load_gen: u64,
    pub(crate) new_folder: Option<(Entity<InputState>, Subscription)>,
    pub(crate) add_host: Option<AddHost>,
}

pub(crate) struct AddHost {
    pub(crate) name: Entity<InputState>,
    pub(crate) alias: Entity<InputState>,
    pub(crate) error: Option<String>,
    pub(crate) busy: bool,
    _subs: Vec<Subscription>,
}

#[derive(Default)]
pub(crate) struct FolderUi {
    /// The menu's filter box, made when the menu opens.
    pub(crate) filter: Option<(Entity<InputState>, Subscription)>,
    pub(crate) picker: Option<Picker>,
}

/// `/Users/me/x` or `/home/me/x` → `~/x` (a remote's home is not ours, so the
/// usual home prefixes are folded whatever the user's name).
pub(crate) fn tilde(path: &str, home: Option<&str>) -> String {
    if let Some(h) = home.filter(|h| !h.is_empty()) {
        if path == h {
            return "~".into();
        }
        if let Some(rest) = path.strip_prefix(h).and_then(|r| r.strip_prefix('/')) {
            return format!("~/{rest}");
        }
    }
    for root in ["/Users/", "/home/"] {
        if let Some(rest) = path.strip_prefix(root) {
            return match rest.split_once('/') {
                Some((_, tail)) => format!("~/{tail}"),
                None => "~".into(),
            };
        }
    }
    if path == "/root" {
        return "~".into();
    }
    path.to_owned()
}

/// Crumbs for `path`: `(label, absolute path)`, starting at `~` when the path
/// is under `home`, else at `/`.
pub(crate) fn crumbs(path: &str, home: Option<&str>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let (mut acc, rest) = match home.filter(|h| !h.is_empty() && (path == *h || path.starts_with(&format!("{h}/")))) {
        Some(h) => {
            out.push(("~".to_owned(), h.to_owned()));
            (h.to_owned(), path[h.len()..].to_owned())
        }
        None => {
            out.push(("/".to_owned(), "/".to_owned()));
            (String::new(), path.to_owned())
        }
    };
    for seg in rest.split('/').filter(|s| !s.is_empty()) {
        acc = format!("{acc}/{seg}");
        out.push((seg.to_owned(), acc.clone()));
    }
    out
}

pub(crate) fn join(dir: &str, name: &str) -> String {
    if dir.ends_with('/') { format!("{dir}{name}") } else { format!("{dir}/{name}") }
}

/// `GET /folders`, or for a bridge that predates it, `/files` + `/user-home`
/// (the old route on purpose: an older remote bridge has no `/folders/home`).
fn browse(port: u16, path: &str) -> Result<(String, Option<String>, Option<String>, Vec<Dir>, Option<String>), String> {
    if port == 0 {
        return Err("That host is unreachable — its tunnel could not be opened".into());
    }
    if let Ok(v) = api::get_json_within(port, &format!("/folders?path={}", urlencode(path)), 8000) {
        let dirs = v["dirs"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|d| {
                        Some(Dir {
                            name: d["name"].as_str()?.to_owned(),
                            path: d["path"].as_str()?.to_owned(),
                            git_branch: d["git_branch"].as_str().map(str::to_owned),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        return Ok((
            v["path"].as_str().unwrap_or(path).to_owned(),
            v["parent"].as_str().map(str::to_owned),
            v["home"].as_str().map(str::to_owned),
            dirs,
            v["error"].as_str().map(str::to_owned),
        ));
    }
    let home = api::get_json_within(port, "/user-home", 5000).ok().and_then(|v| v["home"].as_str().map(str::to_owned));
    let path = if path.is_empty() || path == "~" { home.clone().unwrap_or_else(|| "/".into()) } else { path.to_owned() };
    let v = api::get_json_within(port, &format!("/files?path={}", urlencode(&path)), 8000).map_err(|e| e.to_string())?;
    let mut dirs: Vec<Dir> = v
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|d| d["type"].as_str() == Some("dir"))
                .filter_map(|d| Some(Dir { name: d["name"].as_str()?.to_owned(), path: d["path"].as_str()?.to_owned(), git_branch: None }))
                .collect()
        })
        .unwrap_or_default();
    dirs.sort_by_key(|d| (d.name.starts_with('.'), d.name.to_lowercase()));
    let parent = std::path::Path::new(&path).parent().map(|p| p.to_string_lossy().into_owned()).filter(|p| p != &path);
    Ok((path, parent, home, dirs, None))
}

impl CodibyApp {
    // ── Where things stand ────────────────────────────────────────────────

    /// `(host, cwd)` the new session (or empty session) is set to.
    pub(crate) fn current_place(&self) -> (Option<String>, Option<String>) {
        match self.composer_session() {
            Some(s) => (s.remote_id.clone(), Some(s.cwd.clone()).filter(|c| !c.is_empty())),
            None => (self.draft.host.clone(), self.draft_cwd()),
        }
    }

    pub(crate) fn host_name(&self, host: Option<&str>) -> String {
        match host {
            None => "This Mac".into(),
            Some(rid) => self.remotes.list.iter().find(|r| r.id == rid).map(|r| r.name.clone()).unwrap_or_else(|| "Remote".into()),
        }
    }

    /// Recent folders on every host, newest first: open sessions' folders,
    /// then project folders. `(host, path)`.
    pub(crate) fn recent_places(&self) -> Vec<(Option<String>, String)> {
        let mut by_recent: Vec<_> = self.sessions.iter().filter(|s| !s.cwd.is_empty() && s.status != "archived").collect();
        by_recent.sort_by(|a, b| b.last_sent_at.total_cmp(&a.last_sent_at));
        let mut out: Vec<(Option<String>, String)> = Vec::new();
        let sessions = by_recent.into_iter().map(|s| (s.remote_id.clone(), s.cwd.clone()));
        let projects: Vec<(Option<String>, String)> = self
            .prefs
            .iter()
            .flat_map(|p| {
                p.projects.iter().flat_map(|p| {
                    p.folders.iter().zip(&p.folder_hosts).map(|(f, h)| (self.folder_remote(h), f.clone()))
                })
            })
            // A host no remote claims (`host:…`) can't be opened from here.
            .filter(|(h, _)| h.as_deref().is_none_or(|h| !h.starts_with("host:")))
            .collect();
        for place in sessions.chain(projects) {
            if !out.contains(&place) && !place.1.contains("/.wt/") {
                out.push(place);
            }
        }
        out.truncate(MAX_RECENTS);
        out
    }

    // ── Menu ──────────────────────────────────────────────────────────────

    /// Opens (or closes) the folder menu, with its filter box focused.
    pub(crate) fn toggle_folder_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::menus::Menu;
        self.toggle_menu(Menu::Folder);
        if self.open_menu == Some(Menu::Folder) {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder("Filter recent folders…"));
            let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } => {
                    // Enter takes the first match, or opens the picker when nothing matches.
                    let first = this.filtered_recents(cx).into_iter().next();
                    match first {
                        Some((host, path)) => this.apply_pick(Pick::Place { host, cwd: path }, cx),
                        None => this.open_folder_picker(window, cx),
                    }
                    cx.notify();
                }
                _ => {}
            });
            input.update(cx, |s, cx| s.focus(window, cx));
            self.folder_ui.filter = Some((input, sub));
        } else {
            self.folder_ui.filter = None;
        }
        cx.notify();
    }

    fn filtered_recents(&self, cx: &App) -> Vec<(Option<String>, String)> {
        let q = self.folder_ui.filter.as_ref().map(|(i, _)| i.read(cx).value().trim().to_lowercase()).unwrap_or_default();
        self.recent_places()
            .into_iter()
            .filter(|(h, p)| q.is_empty() || p.to_lowercase().contains(&q) || self.host_name(h.as_deref()).to_lowercase().contains(&q))
            .collect()
    }

    /// The folder menu: filter, "Open folder…", then recent folders of every host.
    pub(crate) fn render_folder_menu(&self, corner: Anchor, cx: &mut Context<Self>) -> AnyElement {
        let (cur_host, cur_cwd) = self.current_place();
        let recents = self.filtered_recents(cx);
        let mut list = div()
            .id("folder-menu")
            .occlude()
            .w(px(380.))
            .p(px(5.))
            .rounded(px(12.))
            .bg(theme::surface_light())
            .border_1()
            .border_color(theme::border_light())
            .shadow(vec![BoxShadow {
                color: hsla(0., 0., 0., 0.5),
                offset: point(px(0.), px(16.)),
                blur_radius: px(40.),
                spread_radius: px(0.),
                inset: false,
            }])
            .flex()
            .flex_col()
            .text_size(px(13.))
            .font_weight(FontWeight::NORMAL)
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.open_menu = None;
                this.folder_ui.filter = None;
                cx.notify();
            }))
            // ⌘O is Open File elsewhere; while this menu is open it opens the picker.
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                let k = &ev.keystroke;
                if k.key == "o" && k.modifiers.secondary(cx) && !k.modifiers.shift && !k.modifiers.alt {
                    this.open_folder_picker(window, cx);
                    cx.stop_propagation();
                } else if k.key == "escape" {
                    this.open_menu = None;
                    this.folder_ui.filter = None;
                    cx.stop_propagation();
                    cx.notify();
                }
            }));
        if let Some((input, _)) = &self.folder_ui.filter {
            list = list.child(
                div()
                    .h(px(34.))
                    .px(px(9.))
                    .mb(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .border_b_1()
                    .border_color(theme::border())
                    .child(icon(IconName::Search, 13., theme::zinc_500()))
                    .child(div().flex_1().min_w_0().child(Input::new(input).appearance(false).text_size(px(12.5)))),
            );
        }
        list = list.child(
            div()
                .id("folder-menu-open")
                .px(px(9.))
                .py(px(6.))
                .rounded(px(8.))
                .flex()
                .items_center()
                .gap(px(10.))
                .bg(theme::surface_lighter())
                .hover(|s| s.bg(theme::surface_lighter()))
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|this, _, window, cx| this.open_folder_picker(window, cx)))
                .child(
                    div()
                        .size(px(26.))
                        .flex_none()
                        .rounded(px(7.))
                        .bg(theme::alpha(theme::card_violet(), 0.14))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(IconName::FolderOpen, 14., theme::rgb(0xa684ff))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(div().font_weight(FontWeight::MEDIUM).text_color(theme::zinc_100()).child("Open folder…"))
                        .child(div().truncate().text_size(px(11.5)).text_color(theme::zinc_500()).child(if cfg!(target_os = "macos") {
                            "Browse this Mac or a remote host"
                        } else {
                            "Browse this computer or a remote host"
                        })),
                )
                .child(div().flex_none().font_family(theme::FONT_MONO).text_size(px(10.5)).text_color(theme::zinc_500()).child(crate::overlays::settings::chord_label("mod+o"))),
        );
        list = list.child(div().my(px(5.)).mx(px(4.)).h(px(1.)).bg(theme::border()));
        list = list.child(
            div()
                .px(px(9.))
                .pt(px(4.))
                .pb(px(3.))
                .text_size(px(10.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::zinc_600())
                .child("RECENT"),
        );
        let mut rows = div().id("folder-menu-recents").max_h(px(360.)).overflow_y_scroll().flex().flex_col();
        if recents.is_empty() {
            rows = rows.child(div().px(px(9.)).py(px(8.)).text_size(px(12.)).text_color(theme::zinc_600()).child("No matching folders"));
        }
        for (i, (host, path)) in recents.into_iter().enumerate() {
            let selected = host == cur_host && Some(&path) == cur_cwd.as_ref();
            let tag = host.as_deref().map(|h| self.host_name(Some(h)).to_uppercase());
            let pick = Pick::Place { host: host.clone(), cwd: path.clone() };
            rows = rows.child(
                div()
                    .id(("folder-recent", i))
                    .px(px(9.))
                    .py(px(5.))
                    .rounded(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .hover(|s| s.bg(theme::surface_lighter()))
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.apply_pick(pick.clone(), cx);
                        this.folder_ui.filter = None;
                        cx.notify();
                    }))
                    .child(
                        div()
                            .size(px(26.))
                            .flex_none()
                            .rounded(px(7.))
                            .bg(theme::surface())
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(IconName::FolderClosed, 13., theme::zinc_400())),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().truncate().font_weight(FontWeight::MEDIUM).text_color(theme::zinc_200()).child(short_cwd(&path)))
                            .child(
                                div()
                                    .truncate()
                                    .font_family(theme::FONT_MONO)
                                    .text_size(px(11.5))
                                    .text_color(theme::zinc_500())
                                    .child(tilde(&path, None)),
                            ),
                    )
                    .children(tag.map(host_tag))
                    .when(selected, |d| d.child(icon(IconName::Check, 13., theme::zinc_300()))),
            );
        }
        list = list.child(rows);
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

    // ── Picker ────────────────────────────────────────────────────────────

    pub(crate) fn open_folder_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_menu = None;
        self.folder_ui.filter = None;
        let (host, cwd) = self.current_place();
        let host = host.filter(|h| self.remotes.list.iter().any(|r| &r.id == h));
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        self.folder_ui.picker = Some(Picker {
            host: host.clone(),
            path: cwd.clone().unwrap_or_default(),
            parent: None,
            home: None,
            dirs: Vec::new(),
            loading: true,
            error: None,
            selected: None,
            focus,
            load_gen: 0,
            new_folder: None,
            add_host: None,
        });
        self.picker_load(cwd.unwrap_or_default(), None, cx);
    }

    fn close_folder_picker(&mut self, cx: &mut Context<Self>) {
        self.folder_ui.picker = None;
        cx.notify();
    }

    /// Lists `path` on the picker's host; `select` highlights a child once loaded.
    fn picker_load(&mut self, path: String, select: Option<String>, cx: &mut Context<Self>) {
        let port = match self.folder_ui.picker.as_ref() {
            Some(p) => self.host_port(p.host.as_deref()),
            None => return,
        };
        let Some(p) = self.folder_ui.picker.as_mut() else { return };
        p.load_gen += 1;
        p.loading = true;
        p.error = None;
        p.selected = None;
        p.new_folder = None;
        let load_gen = p.load_gen;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let res = cx.background_executor().spawn(async move { browse(port, &path) }).await;
            let _ = this.update(cx, |this, cx| {
                let Some(p) = this.folder_ui.picker.as_mut() else { return };
                if p.load_gen != load_gen {
                    return;
                }
                p.loading = false;
                match res {
                    Ok((path, parent, home, dirs, error)) => {
                        p.path = path;
                        p.parent = parent;
                        if home.is_some() {
                            p.home = home;
                        }
                        p.selected = select.filter(|s| dirs.iter().any(|d| &d.name == s));
                        p.dirs = dirs;
                        p.error = error;
                    }
                    Err(e) => {
                        p.dirs.clear();
                        p.error = Some(e);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn picker_switch_host(&mut self, host: Option<String>, cx: &mut Context<Self>) {
        let Some(p) = self.folder_ui.picker.as_mut() else { return };
        if p.host == host {
            return;
        }
        p.host = host;
        p.home = None;
        p.path = String::new();
        self.picker_load(String::new(), None, cx);
    }

    /// The folder Open would use: the highlighted child, else the folder shown.
    fn picker_target(&self) -> Option<(Option<String>, String)> {
        let p = self.folder_ui.picker.as_ref()?;
        if p.path.is_empty() {
            return None;
        }
        Some((p.host.clone(), p.selected.as_ref().map(|s| join(&p.path, s)).unwrap_or_else(|| p.path.clone())))
    }

    fn picker_open(&mut self, cx: &mut Context<Self>) {
        let Some((host, cwd)) = self.picker_target() else { return };
        self.folder_ui.picker = None;
        self.apply_pick(Pick::Place { host, cwd }, cx);
        cx.notify();
    }

    fn picker_start_new_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("New folder name"));
        let sub = cx.subscribe_in(&input, window, |this, input, ev: &InputEvent, _window, cx| match ev {
            InputEvent::PressEnter { .. } => {
                let name = input.read(cx).value().trim().to_owned();
                this.picker_create_folder(name, cx);
            }
            InputEvent::Blur => {
                if let Some(p) = this.folder_ui.picker.as_mut() {
                    p.new_folder = None;
                }
                cx.notify();
            }
            _ => {}
        });
        input.update(cx, |s, cx| s.focus(window, cx));
        if let Some(p) = self.folder_ui.picker.as_mut() {
            p.new_folder = Some((input, sub));
        }
        cx.notify();
    }

    fn picker_create_folder(&mut self, name: String, cx: &mut Context<Self>) {
        let port = match self.folder_ui.picker.as_ref() {
            Some(p) => self.host_port(p.host.as_deref()),
            None => return,
        };
        let Some(p) = self.folder_ui.picker.as_mut() else { return };
        p.new_folder = None;
        if name.is_empty() || name.contains('/') {
            cx.notify();
            return;
        }
        let dir = p.path.clone();
        let full = join(&dir, &name);
        cx.spawn(async move |this, cx| {
            let body = json!({"path": full, "kind": "dir"});
            let res = cx.background_executor().spawn(async move { api::send_json(port, "POST", "/files", &body) }).await;
            let _ = this.update(cx, |this, cx| match res {
                Ok(v) if v.get("error").is_none() => this.picker_load(dir, Some(name), cx),
                Ok(v) => {
                    if let Some(p) = this.folder_ui.picker.as_mut() {
                        p.error = Some(v["error"].as_str().unwrap_or("Could not create the folder").to_owned());
                    }
                    cx.notify();
                }
                Err(e) => {
                    if let Some(p) = this.folder_ui.picker.as_mut() {
                        p.error = Some(format!("Could not create the folder: {e}"));
                    }
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn picker_start_add_host(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Name, e.g. ryzen9"));
        let alias = cx.new(|cx| InputState::new(window, cx).placeholder("SSH host, e.g. ryzen9.local"));
        let subs = vec![
            cx.subscribe_in(&name, window, |this, _, ev: &InputEvent, _w, cx| {
                if let InputEvent::PressEnter { .. } = ev {
                    this.picker_add_host(cx);
                }
            }),
            cx.subscribe_in(&alias, window, |this, _, ev: &InputEvent, _w, cx| {
                if let InputEvent::PressEnter { .. } = ev {
                    this.picker_add_host(cx);
                }
            }),
        ];
        name.update(cx, |s, cx| s.focus(window, cx));
        if let Some(p) = self.folder_ui.picker.as_mut() {
            p.add_host = Some(AddHost { name, alias, error: None, busy: false, _subs: subs });
        }
        cx.notify();
    }

    /// `POST /remotes` on this machine's bridge; the remote list it broadcasts
    /// brings the new host into the row.
    fn picker_add_host(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.folder_ui.picker.as_mut().and_then(|p| p.add_host.as_mut()) else { return };
        let name = form.name.read(cx).value().trim().to_owned();
        let alias = form.alias.read(cx).value().trim().to_owned();
        if name.is_empty() || alias.is_empty() {
            form.error = Some("Both a name and an SSH host are needed.".into());
            cx.notify();
            return;
        }
        form.busy = true;
        form.error = None;
        let port = api::server_port();
        cx.notify();
        cx.spawn(async move |this, cx| {
            let body = json!({"name": name, "alias": alias});
            let res = cx.background_executor().spawn(async move { api::send_json(port, "POST", "/remotes", &body) }).await;
            let _ = this.update(cx, |this, cx| {
                let Some(p) = this.folder_ui.picker.as_mut() else { return };
                match res {
                    Ok(v) if v.get("error").is_none() => p.add_host = None,
                    Ok(v) => {
                        if let Some(f) = p.add_host.as_mut() {
                            f.busy = false;
                            f.error = Some(v["error"].as_str().unwrap_or("Could not add the host").to_owned());
                        }
                    }
                    Err(e) => {
                        if let Some(f) = p.add_host.as_mut() {
                            f.busy = false;
                            f.error = Some(format!("Could not add the host: {e}"));
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The picker over the whole window, or nothing.
    pub(crate) fn render_folder_picker(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.folder_ui.picker.as_ref()?;
        let host_name = self.host_name(p.host.as_deref());

        // Hosts row.
        let mut hosts = div().px(px(16.)).pb(px(12.)).flex().flex_wrap().gap(px(6.)).border_b_1().border_color(theme::border());
        let mut entries: Vec<(Option<String>, String, String, bool)> = vec![(None, "This Mac".into(), "macOS".into(), true)];
        for r in &self.remotes.list {
            let online = r.tunnel == "online";
            let os = match r.tunnel.as_str() {
                "online" => "remote".to_owned(),
                "offline" => "offline".to_owned(),
                _ => "connecting".to_owned(),
            };
            entries.push((Some(r.id.clone()), r.name.clone(), os, online));
        }
        for (i, (id, name, os, online)) in entries.into_iter().enumerate() {
            let on = id == p.host;
            let target = id.clone();
            hosts = hosts.child(
                div()
                    .id(("picker-host", i))
                    .h(px(32.))
                    .pl(px(10.))
                    .pr(px(12.))
                    .rounded(px(9.))
                    .border_1()
                    .border_color(if on { theme::alpha(theme::card_violet(), 0.5) } else { theme::border() })
                    .bg(if on { theme::alpha(theme::card_violet(), 0.1) } else { theme::surface() })
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(12.5))
                    .text_color(if on { theme::zinc_100() } else { theme::zinc_400() })
                    .when(!online, |d| d.opacity(0.5))
                    .when(online && !on, |d| {
                        d.cursor_pointer().hover(|s| s.border_color(theme::border_light()).text_color(theme::zinc_200())).on_click(
                            cx.listener(move |this, _, _, cx| this.picker_switch_host(target.clone(), cx)),
                        )
                    })
                    .child(div().size(px(7.)).rounded_full().bg(if online { theme::emerald_400() } else { theme::zinc_600() }))
                    .child(name)
                    .child(div().font_family(theme::FONT_MONO).text_size(px(10.5)).text_color(theme::zinc_600()).child(os)),
            );
        }
        hosts = hosts.child(
            div()
                .id("picker-add-host")
                .h(px(32.))
                .px(px(12.))
                .rounded(px(9.))
                .border_1()
                .border_dashed()
                .border_color(theme::border_light())
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(12.5))
                .text_color(theme::zinc_500())
                .cursor_pointer()
                .hover(|s| s.text_color(theme::zinc_300()))
                .on_click(cx.listener(|this, _, window, cx| this.picker_start_add_host(window, cx)))
                .child(icon(IconName::Plus, 12., theme::zinc_500()))
                .child("Add host"),
        );
        let add_host = p.add_host.as_ref().map(|f| {
            div()
                .px(px(16.))
                .py(px(10.))
                .border_b_1()
                .border_color(theme::border())
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .flex()
                        .gap(px(8.))
                        .items_center()
                        .child(field(Input::new(&f.name).appearance(false).text_size(px(12.5))))
                        .child(field(Input::new(&f.alias).appearance(false).text_size(px(12.5))))
                        .child(
                            div()
                                .id("picker-add-host-go")
                                .h(px(30.))
                                .px(px(12.))
                                .rounded(px(8.))
                                .flex()
                                .items_center()
                                .bg(theme::card_violet())
                                .text_color(gpui_kit::rgb(0xffffff))
                                .text_size(px(12.5))
                                .when(f.busy, |d| d.opacity(0.6))
                                .when(!f.busy, |d| d.cursor_pointer().on_click(cx.listener(|this, _, _, cx| this.picker_add_host(cx))))
                                .child(if f.busy { "Adding…" } else { "Add" }),
                        ),
                )
                .children(f.error.clone().map(|e| div().text_size(px(12.)).text_color(theme::red_400()).child(e)))
        });

        // Path bar.
        let up_target = p.parent.clone();
        let mut crumb_row = div()
            .flex_1()
            .min_w_0()
            .h(px(30.))
            .px(px(6.))
            .rounded(px(8.))
            .bg(theme::surface())
            .border_1()
            .border_color(theme::border())
            .flex()
            .items_center()
            .gap(px(1.))
            .overflow_hidden()
            .font_family(theme::FONT_MONO)
            .text_size(px(12.));
        let cr = crumbs(&p.path, p.home.as_deref());
        let last = cr.len().saturating_sub(1);
        let from_root = cr.first().is_some_and(|(l, _)| l == "/");
        for (i, (label, path)) in cr.into_iter().enumerate() {
            // `/` is its own separator: no extra one after the root crumb.
            if i > 0 && !(i == 1 && from_root) {
                crumb_row = crumb_row.child(div().text_color(theme::zinc_700()).child("/"));
            }
            crumb_row = crumb_row.child(
                div()
                    .id(("picker-crumb", i))
                    .px(px(4.))
                    .py(px(2.))
                    .rounded(px(4.))
                    .whitespace_nowrap()
                    .text_color(if i == last { theme::zinc_100() } else { theme::zinc_400() })
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::surface_lighter()).text_color(theme::zinc_200()))
                    .on_click(cx.listener(move |this, _, _, cx| this.picker_load(path.clone(), None, cx)))
                    .child(label),
            );
        }
        let path_bar = div()
            .px(px(16.))
            .py(px(10.))
            .flex()
            .items_center()
            .gap(px(8.))
            .child(
                square_button("picker-up", IconName::ChevronUp)
                    .when(up_target.is_none(), |d| d.opacity(0.4))
                    .when_some(up_target, |d, up| {
                        let here = p.path.clone();
                        d.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                            // Coming back up highlights the folder we left.
                            let child = std::path::Path::new(&here).file_name().map(|n| n.to_string_lossy().into_owned());
                            this.picker_load(up.clone(), child, cx);
                        }))
                    }),
            )
            .child(crumb_row)
            .child(
                square_button("picker-new-folder", IconName::FolderPlus)
                    .cursor_pointer()
                    .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new("New folder").build(window, cx))
                    .on_click(cx.listener(|this, _, window, cx| this.picker_start_new_folder(window, cx))),
            );

        // Side: places and this host's recents.
        let home = p.home.clone();
        let mut side = div()
            .id("picker-side")
            .w(px(170.))
            .flex_none()
            .h_full()
            .overflow_y_scroll()
            .border_r_1()
            .border_color(theme::border())
            .px(px(6.))
            .py(px(8.))
            .flex()
            .flex_col()
            .child(section_label("PLACES"));
        if let Some(h) = home.clone() {
            side = side.child(side_link("picker-place-home", "Home".into(), h.clone(), cx));
            let src = join(&h, "src");
            if self.recent_places().iter().any(|(hh, path)| hh == &p.host && path.starts_with(&src)) {
                side = side.child(side_link("picker-place-src", "src".into(), src, cx));
            }
        }
        let here_recents: Vec<String> =
            self.recent_places().into_iter().filter(|(h, _)| h == &p.host).map(|(_, path)| path).take(6).collect();
        if !here_recents.is_empty() {
            side = side.child(div().mt(px(8.)).child(section_label(&format!("RECENT ON {}", host_name.to_uppercase()))));
            for (i, path) in here_recents.into_iter().enumerate() {
                side = side.child(side_link(("picker-recent", i), short_cwd(&path), path, cx));
            }
        }

        // List.
        let mut list = div().id("picker-list").flex_1().min_w_0().h_full().overflow_y_scroll().p(px(6.)).flex().flex_col();
        if let Some((input, _)) = &p.new_folder {
            list = list.child(
                div()
                    .h(px(32.))
                    .px(px(10.))
                    .rounded(px(7.))
                    .bg(theme::surface_lighter())
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(icon(IconName::FolderPlus, 14., theme::explorer_folder()))
                    .child(div().flex_1().min_w_0().child(Input::new(input).appearance(false).text_size(px(13.)))),
            );
        }
        if p.loading && p.dirs.is_empty() {
            list = list.child(empty_note("Loading…".into()));
        } else if let Some(err) = &p.error {
            list = list.child(empty_note(err.clone()));
        } else if p.dirs.is_empty() {
            list = list.child(empty_note(format!("No subfolders here. Press Open to use {}.", tilde(&p.path, p.home.as_deref()))));
        }
        for (i, d) in p.dirs.iter().enumerate() {
            let sel = p.selected.as_deref() == Some(d.name.as_str());
            let (name, path) = (d.name.clone(), d.path.clone());
            list = list.child(
                div()
                    .id(("picker-dir", i))
                    .h(px(32.))
                    .flex_none()
                    .px(px(10.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .text_size(px(13.))
                    .text_color(if sel { theme::zinc_100() } else { theme::zinc_300() })
                    .when(sel, |d| d.bg(theme::alpha(theme::card_violet(), 0.14)))
                    .when(!sel, |d| d.hover(|s| s.bg(theme::surface_lighter())))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                        if ev.click_count() >= 2 {
                            this.picker_load(path.clone(), None, cx);
                        } else if let Some(p) = this.folder_ui.picker.as_mut() {
                            p.selected = Some(name.clone());
                            cx.notify();
                        }
                    }))
                    .child(icon(IconName::FolderClosed, 14., theme::explorer_folder()))
                    .child(div().flex_1().min_w_0().truncate().child(d.name.clone()))
                    .children(d.git_branch.clone().map(|b| {
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .font_family(theme::FONT_MONO)
                            .text_size(px(10.5))
                            .text_color(theme::zinc_500())
                            .child(icon(IconName::GitBranch, 11., theme::zinc_500()))
                            .child(b)
                    }))
                    .child(icon(IconName::ChevronRight, 13., theme::zinc_600())),
            );
        }

        // Footer.
        let target = self.picker_target();
        let where_ = target.as_ref().map(|(_, path)| {
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_family(theme::FONT_MONO)
                .text_size(px(12.))
                .text_color(theme::zinc_500())
                .child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .child(div().text_color(theme::zinc_200()).font_weight(FontWeight::MEDIUM).child(short_cwd(path)))
                        .child(format!("· {} · {}", tilde(path, p.home.as_deref()), host_name)),
                )
        });
        let can_open = target.is_some() && !p.loading;
        let footer = div()
            .px(px(16.))
            .py(px(12.))
            .flex()
            .items_center()
            .gap(px(10.))
            .border_t_1()
            .border_color(theme::border())
            .child(where_.unwrap_or_else(|| div().flex_1()))
            .child(
                div()
                    .id("picker-cancel")
                    .h(px(30.))
                    .px(px(14.))
                    .rounded(px(8.))
                    .flex()
                    .items_center()
                    .text_size(px(12.5))
                    .text_color(theme::zinc_300())
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::surface_lighter()))
                    .on_click(cx.listener(|this, _, _, cx| this.close_folder_picker(cx)))
                    .child("Cancel"),
            )
            .child(
                div()
                    .id("picker-open")
                    .h(px(30.))
                    .px(px(14.))
                    .rounded(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .bg(theme::card_violet())
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(gpui_kit::rgb(0xffffff))
                    .when(!can_open, |d| d.opacity(0.5))
                    .when(can_open, |d| d.cursor_pointer().on_click(cx.listener(|this, _, _, cx| this.picker_open(cx))))
                    .child("Open")
                    .child(
                        div()
                            .px(px(4.))
                            .rounded(px(4.))
                            .border_1()
                            .border_color(theme::rgba(0xffffff4d))
                            .font_family(theme::FONT_MONO)
                            .text_size(px(10.))
                            .text_color(theme::rgba(0xffffffcc))
                            .child("↵"),
                    ),
            );

        let modal = div()
            .id("folder-picker")
            .occlude()
            .track_focus(&p.focus)
            .w(px(620.))
            .h(px(520.))
            .rounded(px(14.))
            .bg(theme::surface_light())
            .border_1()
            .border_color(theme::border_light())
            .shadow(vec![BoxShadow {
                color: hsla(0., 0., 0., 0.6),
                offset: point(px(0.), px(30.)),
                blur_radius: px(80.),
                spread_radius: px(0.),
                inset: false,
            }])
            .overflow_hidden()
            .flex()
            .flex_col()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                let editing = this
                    .folder_ui
                    .picker
                    .as_ref()
                    .is_some_and(|p| p.new_folder.is_some() || p.add_host.is_some());
                match ev.keystroke.key.as_str() {
                    "escape" => {
                        if let Some(p) = this.folder_ui.picker.as_mut().filter(|_| editing) {
                            p.new_folder = None;
                            p.add_host = None;
                            cx.notify();
                        } else {
                            this.close_folder_picker(cx);
                        }
                        cx.stop_propagation();
                    }
                    "enter" if !editing => {
                        this.picker_open(cx);
                        cx.stop_propagation();
                    }
                    _ => {}
                }
            }))
            .child(
                div()
                    .px(px(16.))
                    .pt(px(14.))
                    .pb(px(10.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::zinc_100()).child("Open folder"))
                    .child(
                        div()
                            .id("picker-close")
                            .size(px(24.))
                            .rounded(px(6.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(theme::surface_lighter()))
                            .on_click(cx.listener(|this, _, _, cx| this.close_folder_picker(cx)))
                            .child(icon(IconName::Close, 13., theme::zinc_500())),
                    ),
            )
            .child(hosts)
            .children(add_host)
            .child(path_bar)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .border_t_1()
                    .border_color(theme::border())
                    .child(side)
                    .child(list),
            )
            .child(footer);

        Some(
            div()
                .id("folder-picker-scrim")
                .absolute()
                .inset_0()
                .bg(hsla(0., 0., 0., 0.5))
                .flex()
                .items_center()
                .justify_center()
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.close_folder_picker(cx)))
                .child(modal)
                .into_any_element(),
        )
    }
}

fn host_tag(label: String) -> Div {
    div()
        .flex_none()
        .px(px(6.))
        .py(px(1.))
        .rounded(px(5.))
        .bg(theme::alpha(theme::sky_400(), 0.1))
        .font_family(theme::FONT_MONO)
        .text_size(px(10.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::sky_400())
        .child(label)
}

/// The host tag next to the stage's folder name.
pub(crate) fn header_host_tag(label: String) -> Div {
    host_tag(label).text_size(px(10.5)).ml(px(2.))
}

fn field(input: Input) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .h(px(30.))
        .px(px(8.))
        .rounded(px(8.))
        .bg(theme::surface())
        .border_1()
        .border_color(theme::border())
        .flex()
        .items_center()
        .child(input)
}

fn square_button(id: &'static str, glyph: IconName) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(30.))
        .flex_none()
        .rounded(px(8.))
        .border_1()
        .border_color(theme::border())
        .bg(theme::surface())
        .flex()
        .items_center()
        .justify_center()
        .hover(|s| s.border_color(theme::border_light()))
        .child(icon(glyph, 14., theme::zinc_400()))
}

fn section_label(text: &str) -> Div {
    div()
        .px(px(8.))
        .py(px(4.))
        .text_size(px(10.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::zinc_600())
        .child(text.to_owned())
}

fn side_link(id: impl Into<ElementId>, label: String, path: String, cx: &mut Context<CodibyApp>) -> Stateful<Div> {
    div()
        .id(id)
        .px(px(8.))
        .py(px(5.))
        .rounded(px(7.))
        .flex()
        .items_center()
        .gap(px(8.))
        .text_size(px(12.5))
        .text_color(theme::zinc_400())
        .cursor_pointer()
        .hover(|s| s.bg(theme::surface_lighter()).text_color(theme::zinc_200()))
        .on_click(cx.listener(move |this, _, _, cx| this.picker_load(path.clone(), None, cx)))
        .child(icon(IconName::FolderClosed, 13., theme::explorer_folder()))
        .child(div().min_w_0().truncate().child(label))
}

fn empty_note(text: String) -> Div {
    div().p(px(30.)).text_size(px(12.5)).text_color(theme::zinc_600()).flex().justify_center().child(text)
}

#[cfg(test)]
mod tests {
    use super::{crumbs, join, tilde};

    #[test]
    fn tilde_folds_any_home() {
        assert_eq!(tilde("/Users/jovaz/src/code", None), "~/src/code");
        assert_eq!(tilde("/home/jovaz", None), "~");
        assert_eq!(tilde("/opt/x", None), "/opt/x");
        assert_eq!(tilde("/srv/me/x", Some("/srv/me")), "~/x");
    }

    #[test]
    fn crumbs_start_at_home_or_root() {
        let c = crumbs("/home/j/src/up", Some("/home/j"));
        assert_eq!(c.iter().map(|(l, _)| l.as_str()).collect::<Vec<_>>(), ["~", "src", "up"]);
        assert_eq!(c[2].1, "/home/j/src/up");
        let c = crumbs("/opt/x", Some("/home/j"));
        assert_eq!(c.iter().map(|(l, _)| l.as_str()).collect::<Vec<_>>(), ["/", "opt", "x"]);
        assert_eq!(c[1].1, "/opt");
    }

    #[test]
    fn join_handles_trailing_slash() {
        assert_eq!(join("/", "opt"), "/opt");
        assert_eq!(join("/a", "b"), "/a/b");
    }
}
