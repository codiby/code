//! Command palette (`CommandPalette.tsx`, commands mode): ⌘K, filter by
//! label or section, arrows to move, Enter to run, Escape to close.

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::CodibyApp;
use crate::menus::{MODES, Pick};
use crate::model::NavView;
use crate::theme;
use crate::ui::icon;

actions!(codiby, [TogglePalette, ToggleSidebar]);


#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PaletteMode {
    Commands,
    Files,
}

#[derive(Clone, Debug, serde::Deserialize)]
pub(crate) struct FileIndexEntry {
    pub name: String,
    pub path: String,
    pub rel: String,
    #[serde(rename = "type", default)]
    pub kind: String,
}

#[derive(Clone, Debug)]
pub(crate) enum Run {
    Nav(NavView),
    NewSession,
    ClearChat,
    Open(String),
    OpenFile(String),
    Interrupt,
    Pick(Pick),
    Terminal(TermCmd),
    /// Pop the active session's browser out (`true`) or dock it.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    Browser(bool),
    ToggleSidebar,
    SelectSpace(Option<String>),
    ClearToday,
    OpenSettings,
}

/// Commands on the active session's terminal.
#[derive(Clone, Debug)]
pub(crate) enum TermCmd {
    PopOut,
    Dock,
    Rename,
    Find,
}

#[derive(Clone, Debug)]
pub(crate) struct Action {
    pub label: String,
    pub section: &'static str,
    pub run: Run,
}

pub(crate) struct Palette {
    pub mode: PaletteMode,
    pub input: Entity<InputState>,
    pub selected: usize,
    pub files: Vec<FileIndexEntry>,
    pub files_loading: bool,
    _sub: Subscription,
}

fn section_glyph(section: &str) -> (IconName, Rgba) {
    match section {
        "Navigation" => (IconName::Compass, theme::rgb(0x7c86ff)),
        "Spaces" => (IconName::Layers, theme::rgb(0xa78bfa)),
        "Sessions" => (IconName::Layers, theme::rgb(0xffb900)),
        "Session" => (IconName::MessageSquare, theme::rgb(0xffb900)),
        "Files" => (IconName::FileText, theme::rgb(0x5aa6f0)),
        "Terminal" => (IconName::SquareTerminal, theme::rgb(0x00d492)),
        "Browser" => (IconName::Globe, theme::rgb(0x00bcff)),
        _ => (IconName::Command, theme::zinc_400()),
    }
}

/// Scores a file entry against a lowercase query (lower is better; `None` = no match).
fn score_file(entry: &FileIndexEntry, q: &str) -> Option<u32> {
    if q.is_empty() {
        return Some(0);
    }
    let name = entry.name.to_lowercase();
    let rel = entry.rel.to_lowercase();
    if name == q {
        return Some(1);
    }
    if name.starts_with(q) {
        return Some(2);
    }
    if name.contains(q) {
        return Some(3);
    }
    if rel.contains(q) {
        return Some(4);
    }
    // Subsequence match on relative path.
    let mut chars = q.chars();
    let mut cur = chars.next()?;
    for c in rel.chars() {
        if c == cur {
            match chars.next() {
                Some(next) => cur = next,
                None => return Some(5),
            }
        }
    }
    None
}

impl CodibyApp {
    pub(crate) fn toggle_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.as_ref().is_some_and(|p| p.mode == PaletteMode::Commands) {
            self.palette = None;
            return;
        }
        self.open_palette_mode(PaletteMode::Commands, window, cx);
    }

    pub(crate) fn toggle_file_switcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.palette.as_ref().is_some_and(|p| p.mode == PaletteMode::Files) {
            self.palette = None;
            return;
        }
        self.open_palette_mode(PaletteMode::Files, window, cx);
    }

    fn open_palette_mode(&mut self, mode: PaletteMode, window: &mut Window, cx: &mut Context<Self>) {
        let placeholder = match mode {
            PaletteMode::Commands => "Type a command…",
            PaletteMode::Files => "Go to file…",
        };
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, window, cx| match ev {
            InputEvent::Change => {
                if let Some(p) = &mut this.palette {
                    p.selected = 0;
                }
                cx.notify();
            }
            InputEvent::PressEnter { .. } => this.run_selected(window, cx),
            _ => {}
        });
        input.update(cx, |s, cx| s.focus(window, cx));
        let files_loading = mode == PaletteMode::Files;
        self.palette = Some(Palette { mode, input, selected: 0, files: Vec::new(), files_loading, _sub: sub });
        if files_loading {
            self.load_palette_files(cx);
        }
    }

    fn load_palette_files(&mut self, cx: &mut Context<Self>) {
        let root = self
            .active_session()
            .map(|s| s.cwd.clone())
            .filter(|c| !c.is_empty())
            .or_else(|| {
                self.spaces
                    .active
                    .as_deref()
                    .and_then(|k| self.project_for_space(k))
                    .and_then(|p| p.folders.first().cloned())
            });
        let Some(root) = root else {
            if let Some(p) = &mut self.palette {
                p.files_loading = false;
            }
            return;
        };
        let port = self.active_port();
        let path = format!("/files/index?root={}", crate::app::urlencode(&root));
        cx.spawn(async move |this, cx| {
            let res = cx.background_executor().spawn(async move { crate::api::get_json(port, &path) }).await;
            let entries: Vec<FileIndexEntry> = res
                .ok()
                .and_then(|v| serde_json::from_value::<Vec<FileIndexEntry>>(v).ok())
                .unwrap_or_default()
                .into_iter()
                .filter(|e| e.kind != "dir")
                .collect();
            let _ = this.update(cx, |this, cx| {
                if let Some(p) = &mut this.palette {
                    p.files = entries;
                    p.files_loading = false;
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Every action, in display order.
    pub(crate) fn palette_actions(&self) -> Vec<Action> {
        let nav = |label: &str, v: NavView| Action { label: label.into(), section: "Navigation", run: Run::Nav(v) };
        let mut out = vec![
            Action { label: "New session".into(), section: "Navigation", run: Run::NewSession },
            nav("Go to Overview", NavView::Overview),
            nav("Go to Inbox", NavView::Inbox),
            nav("Go to Board", NavView::Board),
            nav("Go to Automations", NavView::Automations),
            nav("Go to Archived Sessions", NavView::Archived),
            nav("Go to Agent", NavView::Agent),
            Action {
                label: if self.layout.sidebar_collapsed { "Show Sessions Sidebar" } else { "Hide Sessions Sidebar" }.into(),
                section: "Navigation",
                run: Run::ToggleSidebar,
            },
            Action { label: "Open Settings".into(), section: "Navigation", run: Run::OpenSettings },
        ];
        if self.spaces.active.is_some() {
            out.push(Action { label: "Switch to All Spaces".into(), section: "Spaces", run: Run::SelectSpace(None) });
            if !self.clearable_today_sessions().is_empty() {
                out.push(Action {
                    label: "Clear idle Today sessions in this Space".into(),
                    section: "Spaces",
                    run: Run::ClearToday,
                });
            }
        }
        for sec in self.space_sections() {
            if self.spaces.active.as_deref() != Some(sec.key.as_str()) {
                out.push(Action {
                    label: format!("Switch to Space: {}", sec.name),
                    section: "Spaces",
                    run: Run::SelectSpace(Some(sec.key.clone())),
                });
            }
        }
        if self.active.is_some() {
            out.push(Action { label: "Interrupt".into(), section: "Session", run: Run::Interrupt });
            out.push(Action { label: "Clear Chat".into(), section: "Session", run: Run::ClearChat });
            for (id, label) in MODES {
                out.push(Action {
                    label: format!("Permission mode: {label}"),
                    section: "Session",
                    run: Run::Pick(Pick::Mode(id.to_string())),
                });
            }
        }
        if let Some((_, pid)) = self.active_terminal() {
            let term = |label: &str, c: TermCmd| Action { label: label.into(), section: "Terminal", run: Run::Terminal(c) };
            if self.terminals.detached.contains_key(&pid) {
                out.push(term("Dock terminal", TermCmd::Dock));
            } else {
                out.push(term("Open terminal in new window", TermCmd::PopOut));
                out.push(term("Find in terminal", TermCmd::Find));
            }
            out.push(term("Rename terminal", TermCmd::Rename));
        }
        #[cfg(target_os = "macos")]
        if let Some(sid) = self.active_browser() {
            if self.browser_detached(&sid) {
                out.push(Action { label: "Show browser window".into(), section: "Browser", run: Run::Browser(true) });
                out.push(Action { label: "Dock browser".into(), section: "Browser", run: Run::Browser(false) });
            } else {
                out.push(Action { label: "Pop out browser".into(), section: "Browser", run: Run::Browser(true) });
            }
        }
        let mut sessions: Vec<_> = self.sessions.iter().filter(|s| s.status != "archived").collect();
        sessions.sort_by(|a, b| b.last_sent_at.total_cmp(&a.last_sent_at));
        out.extend(sessions.into_iter().map(|s| Action {
            label: format!("Switch to {}", s.name),
            section: "Sessions",
            run: Run::Open(s.id.clone()),
        }));
        out
    }

    fn palette_items(&self, cx: &App) -> Vec<Action> {
        let Some(p) = self.palette.as_ref() else { return Vec::new() };
        let q = p.input.read(cx).value().trim().to_lowercase();
        if p.mode == PaletteMode::Files {
            let mut scored: Vec<(u32, usize, &FileIndexEntry)> = p
                .files
                .iter()
                .enumerate()
                .filter_map(|(i, e)| Some((score_file(e, &q)?, i, e)))
                .collect();
            scored.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.2.rel.len().cmp(&b.2.rel.len())).then_with(|| a.1.cmp(&b.1)));
            return scored
                .into_iter()
                .take(60)
                .map(|(_, _, e)| Action {
                    label: e.rel.clone(),
                    section: "Files",
                    run: Run::OpenFile(e.path.clone()),
                })
                .collect();
        }
        let all = self.palette_actions();
        if q.is_empty() {
            return all;
        }
        all.into_iter().filter(|a| a.label.to_lowercase().contains(&q) || a.section.to_lowercase().contains(&q)).collect()
    }

    fn run_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sel) = self.palette.as_ref().map(|p| p.selected) else { return };
        if let Some(a) = self.palette_items(cx).into_iter().nth(sel) {
            self.run_action(a.run, window, cx);
        }
    }

    pub(crate) fn run_action(&mut self, run: Run, window: &mut Window, cx: &mut Context<Self>) {
        self.palette = None;
        match run {
            // Nav views show over an open chat, which stays selected.
            Run::Nav(v) => self.nav = v,
            Run::NewSession => {
                self.create_instant_session(cx);
                self.composer.update(cx, |s, cx| s.focus(window, cx));
            }
            Run::ClearChat => {
                self.clear_active_chat(cx);
                return;
            }
            Run::OpenFile(path) => {
                self.right.collapsed = false;
                self.open_file(path, cx);
                cx.notify();
                return;
            }
            Run::OpenSettings => {
                self.open_modal(crate::overlays::Modal::Settings, window, cx);
                return;
            }
            Run::SelectSpace(key) => {
                self.select_space(key, cx);
                return;
            }
            Run::ClearToday => {
                self.clear_today_in_active_space(cx);
                return;
            }
            Run::Open(id) => self.open_session(id, cx),
            Run::Interrupt => {
                if let Some(id) = &self.active {
                    self.client_for(id).interrupt(id);
                }
            }
            Run::Pick(p) => self.apply_pick(p, cx),
            Run::ToggleSidebar => self.toggle_sidebar(cx),
            #[cfg(target_os = "macos")]
            Run::Browser(pop) => {
                if let Some(sid) = self.active_browser() {
                    if pop {
                        self.detach_browser(&sid, cx);
                    } else {
                        self.dock_browser(&sid, cx);
                    }
                    cx.notify();
                    return;
                }
            }
            #[cfg(not(target_os = "macos"))]
            Run::Browser(_) => {}
            Run::Terminal(c) => {
                if let Some((sid, pid)) = self.active_terminal() {
                    match c {
                        TermCmd::PopOut => self.detach_terminal(&sid, &pid, cx),
                        TermCmd::Dock => {
                            self.dock_terminal(&pid, cx);
                            self.focus_terminal(window, cx);
                        }
                        TermCmd::Rename => self.start_rename_terminal(&sid, &pid, window, cx),
                        TermCmd::Find => {
                            if let Some(l) = self.live_terminal(&pid) {
                                l.view.clone().update(cx, |v, cx| v.open_find(window, cx));
                            }
                        }
                    }
                    cx.notify();
                    return;
                }
            }
        }
        self.composer.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    pub(crate) fn render_palette(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let p = self.palette.as_ref()?;
        let items = self.palette_items(cx);
        let selected = p.selected.min(items.len().saturating_sub(1));
        let count = items.len();
        let mut list = div().id("palette-list").max_h(px(300.)).overflow_y_scroll().py(px(4.)).flex().flex_col();
        if items.is_empty() {
            let msg = if p.mode == PaletteMode::Files && p.files_loading {
                "Indexing files…"
            } else if p.mode == PaletteMode::Files {
                "No matching files"
            } else {
                "No matching commands"
            };
            list = list.child(div().py(px(24.)).flex().justify_center().text_size(px(12.)).text_color(theme::zinc_600()).child(msg));
        }
        let mut last = "";
        for (i, a) in items.into_iter().enumerate() {
            if a.section != last {
                last = a.section;
                list = list.child(
                    div()
                        .px(px(14.))
                        .pt(px(8.))
                        .pb(px(4.))
                        .text_size(px(9.5))
                        .font_weight(FontWeight::BOLD)
                        .text_color(theme::zinc_600())
                        .child(a.section.to_uppercase()),
                );
            }
            let (glyph, color) = section_glyph(a.section);
            let active = i == selected;
            let run = a.run.clone();
            list = list.child(
                div()
                    .id(("palette-item", i))
                    .relative()
                    .mx(px(6.))
                    .my(px(1.))
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .text_color(if active { theme::zinc_100() } else { theme::zinc_300() })
                    .when(active, |d| {
                        d.bg(theme::surface_lighter()).child(
                            div().absolute().left_0().top(px(6.)).bottom(px(6.)).w(px(2.5)).rounded_full().bg(theme::rgb(0x7c86ff)),
                        )
                    })
                    .hover(|s| s.bg(theme::surface_lighter()))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| this.run_action(run.clone(), window, cx)))
                    .child(
                        div()
                            .size(px(24.))
                            .flex_none()
                            .rounded(px(6.))
                            .bg(theme::rgb(0x202023))
                            .border_1()
                            .border_color(theme::border())
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(glyph, 14., color)),
                    )
                    .child(div().flex_1().min_w_0().truncate().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).child(a.label)),
            );
        }
        let keycap = |t: &'static str| {
            div()
                .min_w(px(16.))
                .px(px(5.))
                .py(px(2.))
                .rounded(px(5.))
                .bg(theme::surface())
                .border_1()
                .border_color(theme::border_light())
                .text_size(px(10.))
                .font_family(theme::FONT_MONO)
                .text_color(theme::zinc_400())
                .flex()
                .justify_center()
                .child(t)
        };
        let panel = div()
            .id("palette")
            .occlude()
            .w(px(540.))
            .rounded(px(12.))
            .overflow_hidden()
            .bg(theme::rgb(0x1c1c1e))
            .border_1()
            .border_color(theme::border_light())
            .shadow(vec![BoxShadow {
                color: hsla(0., 0., 0., 0.7),
                offset: point(px(0.), px(18.)),
                blur_radius: px(44.),
                spread_radius: px(-14.),
                inset: false,
            }])
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .capture_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                let Some(p) = &mut this.palette else { return };
                match ev.keystroke.key.as_str() {
                    "up" => p.selected = p.selected.saturating_sub(1),
                    "down" => p.selected = (p.selected + 1).min(count.saturating_sub(1)),
                    "escape" => {
                        this.palette = None;
                        this.composer.update(cx, |s, cx| s.focus(window, cx));
                    }
                    _ => return,
                }
                cx.stop_propagation();
                cx.notify();
            }))
            .child(
                div()
                    .px(px(12.))
                    .py(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .border_b_1()
                    .border_color(theme::border())
                    .child(icon(IconName::Search, 15., theme::zinc_500()))
                    .child(div().flex_1().child(Input::new(&p.input).appearance(false).text_size(px(13.5)))),
            )
            .child(list)
            .child(
                div()
                    .px(px(12.))
                    .py(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .border_t_1()
                    .border_color(theme::border())
                    .bg(theme::rgb(0x202023))
                    .text_size(px(10.5))
                    .text_color(theme::zinc_500())
                    .child(div().flex().items_center().gap(px(4.)).child(keycap("↑")).child(keycap("↓")).child("navigate"))
                    .child(div().flex().items_center().gap(px(4.)).child(keycap("↵")).child("run"))
                    .child(div().flex().items_center().gap(px(4.)).child(keycap("esc")).child("close")),
            );
        Some(
            div()
                .id("palette-scrim")
                .absolute()
                .inset_0()
                .bg(hsla(0., 0., 0., 0.4))
                .flex()
                .justify_center()
                // Without this the row stretches the panel to the window's height.
                .items_start()
                .pt(relative(0.15))
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    this.palette = None;
                    cx.notify();
                }))
                .child(panel)
                .into_any_element(),
        )
    }
}
