//! Memory modal (`MemoryModal.tsx`): the global instruction files
//! (CLAUDE.md / AGENTS.md) and per-project memories of this computer, from
//! `/memory`, with a Markdown preview, an editor, save / discard / delete,
//! and the "share across agents" switch.

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::component::input::{InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::text::TextView;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};

use super::{ago_long, button, chip, close_button, eyebrow, mini_switch, modal_frame, qs, search_box, tag, tag_colors, tokens};
use crate::api;
use crate::app::{CodibyApp, now_ms};
use crate::theme;
use crate::ui::icon;

pub(crate) const USER: &str = "__user";
pub(crate) const MEMORY_INDEX: &str = "MEMORY.md";
const TYPES: [&str; 5] = ["all", "user", "feedback", "project", "reference"];

pub(crate) fn provider_file(p: &str) -> &'static str {
    match p {
        "claude" => "~/.claude/CLAUDE.md",
        "codex" => "~/.codex/AGENTS.md",
        "opencode" => "~/.config/opencode/AGENTS.md",
        _ => "",
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct UserFile {
    pub provider: String,
    pub path: String,
    pub exists: bool,
    pub size: f64,
    pub mtime: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MemFile {
    pub name: String,
    pub size: f64,
    pub mtime: f64,
    pub kind: Option<String>,
    pub description: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Project {
    pub slug: String,
    pub key: String,
    pub name: String,
    pub path: Option<String>,
    pub dir: String,
    pub files: Vec<MemFile>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct HostMemory {
    pub hostname: String,
    pub share: bool,
    pub user: Vec<UserFile>,
    pub projects: Vec<Project>,
}

fn st(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or("").to_owned()
}

fn opt(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_owned)
}

impl HostMemory {
    pub(crate) fn parse(v: &Value) -> Self {
        let arr = |k: &str| v.get(k).and_then(Value::as_array).cloned().unwrap_or_default();
        HostMemory {
            hostname: st(v, "hostname"),
            share: v["shareAcrossProviders"] == true,
            user: arr("user")
                .iter()
                .map(|u| UserFile {
                    provider: st(u, "provider"),
                    path: st(u, "path"),
                    exists: u["exists"] == true,
                    size: u["size"].as_f64().unwrap_or(0.0),
                    mtime: u["mtime"].as_f64().unwrap_or(0.0),
                })
                .collect(),
            projects: arr("projects")
                .iter()
                .map(|p| Project {
                    slug: st(p, "slug"),
                    key: st(p, "key"),
                    name: st(p, "name"),
                    path: opt(p, "path"),
                    dir: st(p, "dir"),
                    files: p["files"]
                        .as_array()
                        .map(|a| {
                            a.iter()
                                .map(|f| MemFile {
                                    name: st(f, "name"),
                                    size: f["size"].as_f64().unwrap_or(0.0),
                                    mtime: f["mtime"].as_f64().unwrap_or(0.0),
                                    kind: opt(f, "type"),
                                    description: opt(f, "description"),
                                })
                                .collect()
                        })
                        .unwrap_or_default(),
                })
                .collect(),
        }
    }

    pub(crate) fn file_count(&self) -> usize {
        self.user.iter().filter(|u| u.exists).count()
            + self.projects.iter().map(|p| p.files.iter().filter(|f| f.name != MEMORY_INDEX).count()).sum::<usize>()
    }
}

/// One selectable file in the middle column.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Entry {
    User { provider: String, exists: bool },
    Project { name: String, kind: Option<String>, description: Option<String> },
}

impl Entry {
    pub(crate) fn key(&self) -> String {
        match self {
            Entry::User { provider, .. } => provider.clone(),
            Entry::Project { name, .. } => name.clone(),
        }
    }
}

pub(crate) fn entries(mem: &HostMemory, project_key: &str, type_filter: &str) -> Vec<Entry> {
    if project_key == USER {
        return mem.user.iter().filter(|u| u.exists).map(|u| Entry::User { provider: u.provider.clone(), exists: u.exists }).collect();
    }
    let Some(p) = mem.projects.iter().find(|p| p.key == project_key) else { return Vec::new() };
    p.files
        .iter()
        .filter(|f| f.name != MEMORY_INDEX)
        .filter(|f| type_filter == "all" || f.kind.as_deref() == Some(type_filter))
        .map(|f| Entry::Project { name: f.name.clone(), kind: f.kind.clone(), description: f.description.clone() })
        .collect()
}

/// Frontmatter describes the memory; the preview shows the prose only.
pub(crate) fn strip_frontmatter(content: &str) -> &str {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| regex::Regex::new(r"^\x{FEFF}?---[ \t]*\r?\n[\s\S]*?\r?\n---[ \t]*(?:\r?\n|$)").unwrap());
    match re.find(content) {
        Some(m) => &content[m.end()..],
        None => content,
    }
}

pub(crate) struct Inputs {
    pub search: Entity<InputState>,
    pub editor: Entity<TextareaState>,
    _subs: Vec<Subscription>,
}

pub(crate) struct MemoryState {
    pub memory: Option<HostMemory>,
    pub loading: bool,
    pub load_error: Option<String>,
    pub project_key: String,
    pub entry_id: Option<String>,
    pub type_filter: &'static str,
    pub baseline: String,
    pub file_loading: bool,
    pub saving: bool,
    pub error: Option<String>,
    pub confirm_delete: bool,
    pub confirm_discard: bool,
    pub editing: bool,
    pub inputs: Option<Inputs>,
}

impl Default for MemoryState {
    fn default() -> Self {
        Self {
            memory: None,
            loading: false,
            load_error: None,
            project_key: USER.into(),
            entry_id: None,
            type_filter: "all",
            baseline: String::new(),
            file_loading: false,
            saving: false,
            error: None,
            confirm_delete: false,
            confirm_discard: false,
            editing: false,
            inputs: None,
        }
    }
}

impl CodibyApp {
    pub(crate) fn memory_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let m = &mut self.overlays.memory;
        m.error = None;
        m.confirm_discard = false;
        m.confirm_delete = false;
        if m.inputs.is_none() {
            let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search projects…"));
            let editor = cx.new(|cx| TextareaState::new(window, cx));
            let subs = vec![
                cx.subscribe_in(&search, window, |_, _, ev: &InputEvent, _, cx| {
                    if matches!(ev, InputEvent::Change) {
                        cx.notify();
                    }
                }),
                cx.subscribe_in(&editor, window, |this, _, ev: &InputEvent, _, cx| {
                    if matches!(ev, InputEvent::Change) {
                        this.overlays.memory.confirm_discard = false;
                        cx.notify();
                    }
                }),
            ];
            m.inputs = Some(Inputs { search, editor, _subs: subs });
        }
        self.memory_load(window, cx);
    }

    fn memory_load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.overlays.memory.loading = true;
        let port = api::server_port();
        cx.spawn_in(window, async move |this, cx| {
            let res = cx.background_executor().spawn(async move { api::get_json(port, "/memory") }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                let m = &mut this.overlays.memory;
                m.loading = false;
                match res {
                    Ok(v) => {
                        let mem = HostMemory::parse(&v);
                        if m.project_key != USER && !mem.projects.iter().any(|p| p.key == m.project_key) {
                            m.project_key = USER.into();
                            m.entry_id = None;
                        }
                        m.memory = Some(mem);
                        m.load_error = None;
                    }
                    Err(e) => m.load_error = Some(e.to_string()),
                }
                this.memory_ensure_entry(window, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn memory_entries(&self) -> Vec<Entry> {
        let m = &self.overlays.memory;
        m.memory.as_ref().map(|mem| entries(mem, &m.project_key, m.type_filter)).unwrap_or_default()
    }

    fn memory_project(&self) -> Option<&Project> {
        let m = &self.overlays.memory;
        if m.project_key == USER {
            return None;
        }
        m.memory.as_ref()?.projects.iter().find(|p| p.key == m.project_key)
    }

    fn memory_current(&self) -> Option<Entry> {
        let id = self.overlays.memory.entry_id.as_deref()?;
        if id == MEMORY_INDEX && self.memory_project().is_some() {
            return Some(Entry::Project { name: MEMORY_INDEX.into(), kind: None, description: None });
        }
        self.memory_entries().into_iter().find(|e| e.key() == id)
    }

    /// Picking a host or project opens its first file rather than an empty pane.
    fn memory_ensure_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.overlays.memory.entry_id.is_none() {
            if let Some(first) = self.memory_entries().first() {
                self.overlays.memory.entry_id = Some(first.key());
                self.memory_read(window, cx);
            }
        }
    }

    fn memory_target(&self, e: &Entry) -> Option<String> {
        match e {
            Entry::User { provider, .. } => Some(format!("scope=user&provider={}", qs(provider))),
            Entry::Project { name, .. } => {
                let p = self.memory_project()?;
                Some(format!("scope=project&slug={}&name={}", qs(&p.slug), qs(name)))
            }
        }
    }

    fn memory_set_content(&mut self, content: String, window: &mut Window, cx: &mut Context<Self>) {
        self.overlays.memory.baseline = content.clone();
        if let Some(i) = &self.overlays.memory.inputs {
            i.editor.update(cx, |s, cx| s.set_value(content, window, cx));
        }
    }

    fn memory_read(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let m = &mut self.overlays.memory;
        m.confirm_delete = false;
        m.confirm_discard = false;
        m.editing = false;
        let current = self.memory_current();
        let target = current.as_ref().and_then(|c| self.memory_target(c));
        let missing = matches!(current, Some(Entry::User { exists: false, .. }));
        let (Some(target), false) = (target, missing) else {
            self.memory_set_content(String::new(), window, cx);
            return;
        };
        self.overlays.memory.file_loading = true;
        let key = (self.overlays.memory.project_key.clone(), self.overlays.memory.entry_id.clone());
        let port = api::server_port();
        cx.spawn_in(window, async move |this, cx| {
            let path = format!("/memory/file?{target}");
            let res = cx.background_executor().spawn(async move { api::get_json(port, &path) }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                // A newer pick wins over a slow read.
                if (this.overlays.memory.project_key.clone(), this.overlays.memory.entry_id.clone()) != key {
                    return;
                }
                this.overlays.memory.file_loading = false;
                match res {
                    Ok(v) => {
                        this.memory_set_content(st(&v, "content"), window, cx);
                        this.overlays.memory.error = None;
                    }
                    Err(e) => this.overlays.memory.error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn memory_content(&self, cx: &App) -> String {
        self.overlays.memory.inputs.as_ref().map(|i| i.editor.read(cx).value().to_string()).unwrap_or_default()
    }

    pub(crate) fn memory_dirty(&self, cx: &App) -> bool {
        self.overlays.memory.inputs.is_some() && self.memory_content(cx) != self.overlays.memory.baseline
    }

    /// A pick that would drop unsaved edits needs a second click.
    fn memory_guard(&mut self, cx: &App) -> bool {
        if self.memory_dirty(cx) && !self.overlays.memory.confirm_discard {
            self.overlays.memory.confirm_discard = true;
            return false;
        }
        true
    }

    pub(crate) fn memory_can_close(&mut self, cx: &mut Context<Self>) -> bool {
        self.memory_guard(cx)
    }

    fn memory_pick_project(&mut self, key: String, window: &mut Window, cx: &mut Context<Self>) {
        if key == self.overlays.memory.project_key || !self.memory_guard(cx) {
            cx.notify();
            return;
        }
        self.overlays.memory.project_key = key;
        self.overlays.memory.entry_id = None;
        self.memory_set_content(String::new(), window, cx);
        self.memory_ensure_entry(window, cx);
        cx.notify();
    }

    fn memory_pick_entry(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if Some(&id) == self.overlays.memory.entry_id.as_ref() || !self.memory_guard(cx) {
            cx.notify();
            return;
        }
        self.overlays.memory.entry_id = Some(id);
        self.memory_read(window, cx);
        cx.notify();
    }

    pub(crate) fn memory_save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.memory_dirty(cx) || self.overlays.memory.saving {
            return;
        }
        let Some(target) = self.memory_current().and_then(|c| self.memory_target(&c)) else { return };
        let content = self.memory_content(cx);
        self.overlays.memory.saving = true;
        let port = api::server_port();
        cx.spawn_in(window, async move |this, cx| {
            let body = json!({ "content": content });
            let path = format!("/memory/file/write?{target}");
            let res = cx.background_executor().spawn(async move { api::send_json(port, "POST", &path, &body) }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.overlays.memory.saving = false;
                match res {
                    Ok(_) => {
                        this.overlays.memory.baseline = content;
                        this.overlays.memory.confirm_discard = false;
                        this.memory_load(window, cx);
                    }
                    Err(e) => this.overlays.memory.error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// First click arms the button, the second deletes the file.
    fn memory_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.overlays.memory.confirm_delete {
            self.overlays.memory.confirm_delete = true;
            cx.notify();
            return;
        }
        let Some(target) = self.memory_current().and_then(|c| self.memory_target(&c)) else { return };
        let port = api::server_port();
        cx.spawn_in(window, async move |this, cx| {
            let path = format!("/memory/file/delete?{target}");
            let res = cx.background_executor().spawn(async move { api::send_json(port, "POST", &path, &json!({})) }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                match res {
                    Ok(_) => {
                        this.overlays.memory.entry_id = None;
                        this.memory_set_content(String::new(), window, cx);
                        this.memory_load(window, cx);
                    }
                    Err(e) => this.overlays.memory.error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn memory_toggle_sharing(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(share) = self.overlays.memory.memory.as_ref().map(|m| m.share) else { return };
        let port = api::server_port();
        cx.spawn_in(window, async move |this, cx| {
            let body = json!({ "shareAcrossProviders": !share });
            let res = cx.background_executor().spawn(async move { api::send_json(port, "POST", "/memory/settings/update", &body) }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                match res {
                    Ok(_) => this.memory_load(window, cx),
                    Err(e) => this.overlays.memory.error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn render_memory(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dirty = self.memory_dirty(cx);
        let content = self.memory_content(cx);
        let entries = self.memory_entries();
        let current = self.memory_current();
        let project = self.memory_project().cloned();
        let m = &self.overlays.memory;
        let Some(inputs) = &m.inputs else { return modal_frame() };
        let mem = m.memory.as_ref();
        let total = mem.map(HostMemory::file_count).unwrap_or(0);

        // Header.
        let header = div()
            .h(px(52.))
            .flex_none()
            .px(px(16.))
            .flex()
            .items_center()
            .gap(px(10.))
            .border_b_1()
            .border_color(theme::border())
            .child(icon(IconName::Brain, 18., tokens::violet_300()))
            .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::zinc_100()).child("Agent memory"))
            .child(div().text_size(px(11.)).text_color(theme::zinc_600()).child(format!("{total} files · 1 host")))
            .child(
                div()
                    .ml_auto()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .when_some(mem.map(|m| m.share), |d, share| {
                        d.child(
                            div()
                                .id("memory-share")
                                .h(px(28.))
                                .px(px(10.))
                                .rounded(px(6.))
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .text_size(px(11.5))
                                .text_color(theme::zinc_400())
                                .hover(|s| s.bg(theme::surface_lighter()).text_color(theme::zinc_200()))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, window, cx| this.memory_toggle_sharing(window, cx)))
                                .child(mini_switch(share))
                                .child("Share across agents"),
                        )
                    })
                    .child(
                        // One host only until remote workstations are wired in.
                        div()
                            .h(px(28.))
                            .px(px(10.))
                            .rounded(px(6.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .border_1()
                            .border_color(theme::border_light())
                            .bg(theme::surface_light())
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::zinc_200())
                            .opacity(0.4)
                            .child(Icon::new(IconName::RefreshCw).size(px(13.)))
                            .child("Sync between hosts"),
                    )
                    .child(close_button("memory-close").on_click(cx.listener(|this, _, window, cx| {
                        if this.memory_can_close(cx) {
                            this.close_modal(window, cx);
                        }
                        cx.notify();
                    }))),
            );

        // Hosts + projects.
        let q = inputs.search.read(cx).value().trim().to_lowercase();
        let host_sub = match (m.loading, mem, &m.load_error) {
            (_, Some(mem), _) => mem.hostname.clone(),
            (_, None, Some(_)) => "error".into(),
            _ => "…".into(),
        };
        let mut projects_col = div().id("memory-projects").flex_1().min_h_0().overflow_y_scroll().px(px(6.)).pb(px(8.)).flex().flex_col();
        if m.loading && mem.is_none() {
            projects_col = projects_col.child(div().px(px(8.)).py(px(12.)).text_size(px(12.)).text_color(theme::zinc_600()).child("Loading…"));
        }
        if let Some(e) = &m.load_error {
            projects_col = projects_col.child(div().px(px(8.)).py(px(12.)).text_size(px(12.)).text_color(theme::alpha(theme::red_400(), 0.8)).child(e.clone()));
        }
        if let Some(mem) = mem {
            let sel = |active: bool, d: Stateful<Div>| {
                d.w_full()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .border_1()
                    .cursor_pointer()
                    .map(|d| {
                        if active {
                            d.bg(theme::alpha(tokens::violet_400(), 0.1)).border_color(theme::alpha(tokens::violet_400(), 0.25))
                        } else {
                            d.border_color(transparent_black()).hover(|s| s.bg(theme::surface_light()))
                        }
                    })
            };
            projects_col = projects_col
                .child(
                    sel(m.project_key == USER, div().id("memory-user"))
                        .on_click(cx.listener(|this, _, window, cx| this.memory_pick_project(USER.into(), window, cx)))
                        .child(icon(IconName::UserRound, 14., tokens::violet_300()))
                        .child(
                            div()
                                .min_w_0()
                                .child(div().truncate().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::zinc_200()).child("User (global)"))
                                .child(div().truncate().text_size(px(10.5)).font_family(theme::FONT_MONO).text_color(theme::zinc_600()).child("CLAUDE.md · AGENTS.md")),
                        ),
                )
                .child(div().h(px(1.)).bg(theme::border()).my(px(6.)).mx(px(4.)))
                .child(eyebrow("Projects").px(px(8.)).pb(px(4.)));
            let list: Vec<&Project> = mem
                .projects
                .iter()
                .filter(|p| q.is_empty() || p.name.to_lowercase().contains(&q) || p.path.as_deref().unwrap_or("").to_lowercase().contains(&q))
                .collect();
            if list.is_empty() {
                projects_col = projects_col.child(div().px(px(8.)).py(px(8.)).text_size(px(12.)).text_color(theme::zinc_600()).child("No project memory."));
            }
            for (i, p) in list.into_iter().enumerate() {
                let key = p.key.clone();
                let n = p.files.iter().filter(|f| f.name != MEMORY_INDEX).count();
                projects_col = projects_col.child(
                    sel(m.project_key == p.key, div().id(("memory-proj", i)))
                        .on_click(cx.listener(move |this, _, window, cx| this.memory_pick_project(key.clone(), window, cx)))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(div().truncate().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::zinc_200()).child(p.name.clone()))
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(10.5))
                                        .font_family(theme::FONT_MONO)
                                        .text_color(theme::zinc_600())
                                        .child(p.path.clone().unwrap_or_else(|| "folder no longer exists".into())),
                                ),
                        )
                        .child(div().flex_none().text_size(px(10.)).text_color(theme::zinc_600()).child(n.to_string())),
                );
            }
        }
        let hosts_col = div()
            .w(px(250.))
            .flex_none()
            .border_r_1()
            .border_color(theme::border())
            .flex()
            .flex_col()
            .child(
                div().p(px(12.)).border_b_1().border_color(theme::border()).flex().flex_col().gap(px(8.)).child(eyebrow("Host")).child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .px(px(8.))
                        .py(px(6.))
                        .rounded(px(6.))
                        .border_1()
                        .bg(theme::surface_light())
                        .border_color(theme::border_light())
                        .child(div().size(px(7.)).flex_none().rounded_full().bg(tokens::green_400_dot()))
                        .child(div().truncate().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::zinc_200()).child("This computer"))
                        .child(div().ml_auto().max_w(relative(0.45)).truncate().text_size(px(10.5)).text_color(theme::zinc_600()).child(host_sub)),
                ),
            )
            .child(div().mx(px(12.)).mt(px(12.)).mb(px(6.)).child(search_box(&inputs.search)))
            .child(projects_col);

        // Files.
        let mut filters = div().flex().flex_wrap().gap(px(4.));
        if m.project_key != USER {
            for t in TYPES {
                filters = filters.child(chip(SharedString::from(format!("memory-type-{t}")), t, m.type_filter == t, true).on_click(cx.listener(move |this, _, window, cx| {
                    this.overlays.memory.type_filter = t;
                    if this.memory_current().is_none() {
                        this.overlays.memory.entry_id = None;
                        this.memory_ensure_entry(window, cx);
                    }
                    cx.notify();
                })));
            }
        }
        let mut files = div().id("memory-files").flex_1().min_h_0().overflow_y_scroll().p(px(6.)).flex().flex_col();
        if mem.is_some() && entries.is_empty() {
            files = files.child(
                div()
                    .px(px(8.))
                    .py(px(12.))
                    .text_size(px(12.))
                    .text_color(theme::zinc_600())
                    .child(if m.project_key == USER { "No global instruction files on this host." } else { "Nothing here." }),
            );
        }
        for (i, e) in entries.iter().enumerate() {
            let id = e.key();
            let active = m.entry_id.as_deref() == Some(id.as_str());
            let row = div()
                .id(("memory-entry", i))
                .w_full()
                .px(px(10.))
                .py(px(8.))
                .mb(px(2.))
                .rounded(px(6.))
                .border_1()
                .cursor_pointer()
                .map(|d| if active { d.bg(theme::surface_light()).border_color(theme::border_light()) } else { d.border_color(transparent_black()).hover(|s| s.bg(theme::surface_light())) })
                .on_click(cx.listener(move |this, _, window, cx| this.memory_pick_entry(id.clone(), window, cx)));
            files = files.child(match e {
                Entry::User { provider, exists } => {
                    let (fg, bg) = tag_colors(provider);
                    row.child(
                        div().flex().items_center().gap(px(6.)).min_w_0().child(tag(provider, fg, bg)).child(
                            div()
                                .truncate()
                                .text_size(px(12.))
                                .font_family(theme::FONT_MONO)
                                .text_color(if *exists { theme::zinc_200() } else { theme::zinc_600() })
                                .child(provider_file(provider)),
                        ),
                    )
                }
                Entry::Project { name, kind, description } => row
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .min_w_0()
                            .when_some(kind.clone(), |d, k| {
                                let (fg, bg) = tag_colors(&k);
                                d.child(tag(&k, fg, bg))
                            })
                            .child(div().truncate().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::zinc_200()).child(name.trim_end_matches(".md").to_owned())),
                    )
                    .when_some(description.clone(), |d, desc| {
                        d.child(div().mt(px(4.)).text_size(px(11.)).line_height(relative(1.375)).text_color(theme::zinc_500()).line_clamp(2).child(desc))
                    }),
            });
        }
        let index_active = m.entry_id.as_deref() == Some(MEMORY_INDEX);
        let files_col = div()
            .w(px(300.))
            .flex_none()
            .border_r_1()
            .border_color(theme::border())
            .flex()
            .flex_col()
            .child(
                div()
                    .p(px(12.))
                    .border_b_1()
                    .border_color(theme::border())
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(eyebrow(if m.project_key == USER { "Instruction files" } else { "Memories" }))
                            .child(div().text_size(px(10.5)).text_color(theme::zinc_600()).child(entries.len().to_string())),
                    )
                    .when(m.project_key != USER, |d| d.child(filters)),
            )
            .when(project.is_some(), |d| {
                d.child(
                    div()
                        .id("memory-index")
                        .m(px(6.))
                        .px(px(10.))
                        .py(px(8.))
                        .rounded(px(6.))
                        .border_1()
                        .border_dashed()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .cursor_pointer()
                        .map(|d| {
                            if index_active {
                                d.border_color(tokens::violet_300()).text_color(tokens::violet_300())
                            } else {
                                d.border_color(theme::border_light()).text_color(theme::zinc_400()).hover(|s| s.text_color(tokens::violet_300()).border_color(tokens::violet_300()))
                            }
                        })
                        .on_click(cx.listener(|this, _, window, cx| this.memory_pick_entry(MEMORY_INDEX.into(), window, cx)))
                        .child(Icon::new(IconName::List).size(px(14.)))
                        .child(div().font_family(theme::FONT_MONO).text_size(px(11.5)).child(MEMORY_INDEX))
                        .child(div().ml_auto().text_size(px(10.5)).text_color(theme::zinc_600()).child("index")),
                )
            })
            .child(files);

        let detail = match current {
            None => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(12.))
                .text_color(theme::zinc_600())
                .child(if mem.is_some() { "Select a file to view it." } else { "" }),
            Some(cur) => self.render_memory_detail(&cur, project.as_ref(), &content, dirty, cx),
        };

        modal_frame().child(header).child(div().flex_1().min_h_0().flex().overflow_hidden().child(hosts_col).child(files_col).child(detail))
    }

    fn render_memory_detail(&self, cur: &Entry, project: Option<&Project>, content: &str, dirty: bool, cx: &mut Context<Self>) -> Div {
        let m = &self.overlays.memory;
        let Some(inputs) = &m.inputs else { return div() };
        let mem = m.memory.as_ref();
        let user_file = |p: &str| mem.and_then(|m| m.user.iter().find(|u| u.provider == p)).cloned();
        let (title, badge, exists) = match cur {
            Entry::User { provider, exists } => (provider_file(provider).to_owned(), Some(provider.clone()), *exists),
            Entry::Project { name, kind, .. } => (name.clone(), kind.clone(), true),
        };
        let is_index = matches!(cur, Entry::Project { name, .. } if name == MEMORY_INDEX);
        let path = match cur {
            Entry::User { provider, .. } => user_file(provider).map(|u| u.path).unwrap_or_default(),
            Entry::Project { name, .. } => project.map(|p| format!("{}/{}", p.dir, name)).unwrap_or_default(),
        };
        let now = now_ms();
        let footer_note = match cur {
            Entry::Project { name, .. } => project
                .and_then(|p| p.files.iter().find(|f| &f.name == name))
                .map(|f| format!("Edited {} · {} bytes", ago_long(f.mtime, now), f.size as i64))
                .unwrap_or_default(),
            Entry::User { provider, .. } => match user_file(provider) {
                Some(u) if u.exists => format!("Edited {} · {} bytes", ago_long(u.mtime, now), u.size as i64),
                _ => "Saving creates the file".into(),
            },
        };
        let description = match cur {
            Entry::Project { description, .. } => description.clone(),
            _ => None,
        };
        let confirm = m.confirm_delete;

        let head = div()
            .px(px(18.))
            .pt(px(14.))
            .pb(px(12.))
            .border_b_1()
            .border_color(theme::border())
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .min_w_0()
                    .when_some(badge, |d, b| {
                        let (fg, bg) = tag_colors(&b);
                        d.child(tag(&b, fg, bg))
                    })
                    .child(div().truncate().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).font_family(theme::FONT_MONO).text_color(theme::zinc_100()).child(title))
                    .when(matches!(cur, Entry::User { .. }), |d| d.child(pill("applies to every project")))
                    .when(is_index, |d| d.child(pill("index")))
                    .when(exists, |d| {
                        d.child(
                            div()
                                .id("memory-delete")
                                .ml_auto()
                                .flex_none()
                                .h(px(28.))
                                .rounded(px(6.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap(px(6.))
                                .text_size(px(11.5))
                                .cursor_pointer()
                                .map(|d| {
                                    if confirm {
                                        d.px(px(10.)).text_color(theme::red_300()).bg(theme::alpha(theme::red_400(), 0.15))
                                    } else {
                                        d.w(px(28.)).text_color(theme::zinc_500()).hover(|s| s.text_color(theme::red_400()).bg(theme::alpha(theme::red_400(), 0.1)))
                                    }
                                })
                                .on_click(cx.listener(|this, _, window, cx| this.memory_delete(window, cx)))
                                .child(Icon::new(IconName::Trash).size(px(14.)))
                                .when(confirm, |d| d.child("Click again to delete")),
                        )
                    }),
            )
            .when_some(description, |d, desc| d.child(div().text_size(px(12.)).text_color(theme::zinc_400()).child(desc)))
            .child(div().truncate().text_size(px(10.5)).font_family(theme::FONT_MONO).text_color(theme::zinc_600()).child(path));

        let mut modes = div().flex().items_center().gap(px(4.)).mx(px(18.)).mt(px(12.));
        for (edit, label) in [(false, "Preview"), (true, "Edit")] {
            let active = m.editing == edit;
            modes = modes.child(
                div()
                    .id(SharedString::from(format!("memory-mode-{label}")))
                    .px(px(12.))
                    .py(px(4.))
                    .rounded(px(6.))
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .cursor_pointer()
                    .map(|d| if active { d.bg(theme::alpha(tokens::violet_400(), 0.15)).text_color(tokens::violet_300()) } else { d.text_color(theme::zinc_500()).hover(|s| s.text_color(theme::zinc_300())) })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.overlays.memory.editing = edit;
                        if edit {
                            if let Some(i) = &this.overlays.memory.inputs {
                                i.editor.update(cx, |s, cx| s.focus(window, cx));
                            }
                        }
                        cx.notify();
                    }))
                    .child(label),
            );
        }

        let body: AnyElement = if m.file_loading {
            div().flex_1().text_size(px(12.)).text_color(theme::zinc_500()).child("Loading memory…").into_any_element()
        } else if m.editing {
            div()
                .flex_1()
                .min_w_0()
                .bg(theme::base())
                .border_1()
                .border_color(theme::border())
                .rounded(px(8.))
                .px(px(16.))
                .py(px(14.))
                .child(Textarea::new(&inputs.editor).appearance(false).p_0().h_full().font_family(theme::FONT_MONO).text_size(px(12.5)).line_height(relative(1.625)).text_color(theme::zinc_300()))
                .into_any_element()
        } else {
            let prose = strip_frontmatter(content);
            let id = format!("memory-md-{}-{}", m.project_key, m.entry_id.clone().unwrap_or_default());
            div()
                .id("memory-preview")
                .flex_1()
                .min_w_0()
                .overflow_y_scroll()
                .bg(theme::base())
                .border_1()
                .border_color(theme::border())
                .rounded(px(8.))
                .px(px(16.))
                .py(px(14.))
                .text_size(px(13.))
                .line_height(relative(1.625))
                .text_color(theme::zinc_300())
                .child(if prose.trim().is_empty() {
                    div().text_color(theme::zinc_500()).child("No content to preview.").into_any_element()
                } else {
                    TextView::markdown(ElementId::Name(id.into()), prose.to_owned()).style(crate::chat::markdown_style()).selectable(true).into_any_element()
                })
                .into_any_element()
        };

        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .child(head)
            .when_some(m.error.clone(), |d, e| d.child(div().mx(px(18.)).mt(px(12.)).text_size(px(12.)).text_color(theme::alpha(theme::red_400(), 0.9)).child(e)))
            .child(modes)
            .child(div().flex_1().flex().gap(px(12.)).mx(px(18.)).my(px(14.)).min_h_0().child(body))
            .child(
                div()
                    .px(px(18.))
                    .py(px(10.))
                    .border_t_1()
                    .border_color(theme::border())
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().text_size(px(11.)).text_color(theme::zinc_600()).child(footer_note))
                    .when(m.confirm_discard, |d| d.child(div().text_size(px(11.)).text_color(theme::amber_400()).child("Unsaved changes — repeat to discard them")))
                    .child(div().ml_auto())
                    .child(button("memory-discard", "Discard", false, dirty).on_click(cx.listener(|this, _, window, cx| {
                        let base = this.overlays.memory.baseline.clone();
                        this.memory_set_content(base, window, cx);
                        this.overlays.memory.confirm_discard = false;
                        cx.notify();
                    })))
                    .child(button("memory-save", if m.saving { "Saving…" } else { "Save" }, true, dirty && !m.saving).on_click(cx.listener(|this, _, window, cx| this.memory_save(window, cx)))),
            )
    }
}

fn pill(text: &str) -> Div {
    div().flex_none().px(px(6.)).py(px(1.)).rounded_full().bg(theme::surface_lighter()).text_size(px(10.)).text_color(theme::zinc_400()).child(text.to_owned())
}

#[cfg(test)]
mod tests {
    use super::{Entry, HostMemory, USER, entries, strip_frontmatter};

    fn sample() -> HostMemory {
        let v: serde_json::Value = serde_json::from_str(
            r#"{
            "hostname": "mac", "shareAcrossProviders": true,
            "user": [
                {"provider": "claude", "path": "/h/.claude/CLAUDE.md", "exists": true, "size": 10, "mtime": 1},
                {"provider": "opencode", "path": "/h/.config/opencode/AGENTS.md", "exists": false, "size": 0, "mtime": null}
            ],
            "projects": [{"slug": "-p", "key": "p", "name": "p", "path": "/p", "dir": "/m", "files": [
                {"name": "MEMORY.md", "size": 1, "mtime": 1, "type": null, "description": null},
                {"name": "a.md", "size": 1, "mtime": 1, "type": "feedback", "description": "A"},
                {"name": "b.md", "size": 1, "mtime": 1, "type": "project", "description": null}
            ]}]
        }"#,
        )
        .unwrap();
        HostMemory::parse(&v)
    }

    #[test]
    fn entries_per_scope() {
        let m = sample();
        assert_eq!(m.file_count(), 3);
        assert_eq!(entries(&m, USER, "all"), vec![Entry::User { provider: "claude".into(), exists: true }]);
        assert_eq!(entries(&m, "p", "all").len(), 2);
        assert_eq!(entries(&m, "p", "feedback").iter().map(Entry::key).collect::<Vec<_>>(), vec!["a.md"]);
        assert!(entries(&m, "missing", "all").is_empty());
    }

    #[test]
    fn frontmatter_is_stripped() {
        assert_eq!(strip_frontmatter("---\nname: x\n---\n# Hi\n"), "# Hi\n");
        assert_eq!(strip_frontmatter("# Plain"), "# Plain");
    }
}

#[cfg(feature = "snapshot")]
impl CodibyApp {
    pub(crate) fn snapshot_memory_project(&mut self, key: String, window: &mut Window, cx: &mut Context<Self>) {
        self.memory_pick_project(key, window, cx);
    }
}
