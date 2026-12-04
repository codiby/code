//! The chat header's Resources / Agents chips and the 440px drawers they
//! open beside the thread (`ResourcesPanel.tsx`, `AgentsPanel.tsx`).
//! Resource previews, delete, and the agent chat window are not ported.

use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::{CodibyApp, now_ms};
use crate::theme;
use crate::ui::icon;

use super::{Drawer, Resource, Task};

const VIOLET_300: u32 = 0xc4b4ff;
const VIOLET_400: u32 = 0xa684ff;
const VIOLET_500: u32 = 0x8e51ff;
const CYAN_300: u32 = 0x53eafd;
const CYAN_500: u32 = 0x00b8db;
const SKY_300: u32 = 0x74d4ff;
const AMBER_300: u32 = 0xffd230;
const TEAL_300: u32 = 0x46edd5;
const EMERALD_400: u32 = 0x00d492;
const ROSE_400: u32 = 0xff637e;

fn in_filter(r: &Resource, f: &str) -> bool {
    match f {
        "all" => true,
        "file" => r.kind != "image" && r.kind != "mockup",
        k => r.kind == k,
    }
}

fn time_ago(ts: f64) -> String {
    let s = ((now_ms() - ts) / 1000.).max(0.).floor() as i64;
    if s < 60 {
        return "just now".into();
    }
    let m = s / 60;
    if m < 60 {
        return format!("{m}m ago");
    }
    let h = m / 60;
    if h < 24 {
        return format!("{h}h ago");
    }
    format!("{}d ago", h / 24)
}

fn human_size(b: f64) -> String {
    if b < 1024. {
        format!("{b} B")
    } else if b < 1024. * 1024. {
        format!("{} KB", (b / 1024.).round())
    } else {
        format!("{:.1} MB", b / (1024. * 1024.))
    }
}

fn is_running(t: &Task) -> bool {
    matches!(t.status.as_str(), "running" | "pending" | "paused")
}

fn is_agent_task(t: &Task) -> bool {
    matches!(t.task_type.as_str(), "local_agent" | "remote_agent" | "local_workflow" | "in_process_teammate") || t.subagent_type.is_some()
}

fn task_title(t: &Task) -> String {
    [Some(t.description.clone()).filter(|s| !s.is_empty()), t.workflow_name.clone(), t.subagent_type.clone()]
        .into_iter()
        .flatten()
        .next()
        .unwrap_or_else(|| "Agent".into())
}

fn task_kind(t: &Task) -> String {
    if t.task_type == "local_workflow" {
        return "workflow".into();
    }
    if t.spawn_depth > 1. || (t.subagent_type.is_none() && t.tool_use_id.is_some()) {
        return t.subagent_type.clone().unwrap_or_else(|| "workflow agent".into());
    }
    t.subagent_type.clone().unwrap_or_else(|| "agent".into())
}

fn elapsed_ms(t: &Task, now: f64) -> f64 {
    if is_running(t) {
        return t.duration_ms.max(now - t.started_at);
    }
    if t.duration_ms > 0. {
        return t.duration_ms;
    }
    (t.ended_at.unwrap_or(now) - t.started_at).max(0.)
}

fn fmt_elapsed(ms: f64) -> String {
    let s = (ms / 1000.).max(0.).floor() as u64;
    let (h, m) = (s / 3600, (s % 3600) / 60);
    if h > 0 { format!("{h}h {m:02}m") } else { format!("{m}m {:02}s", s % 60) }
}

fn fmt_tokens(n: f64) -> String {
    if n >= 1_000_000. {
        format!("{:.1}M", n / 1_000_000.)
    } else if n >= 1000. {
        if n >= 100_000. { format!("{:.0}k", n / 1000.) } else { format!("{:.1}k", n / 1000.) }
    } else {
        format!("{n}")
    }
}

/// `groupTasks` flattened: running (newest first) and done (most recent first).
fn split_tasks(tasks: Option<&std::collections::HashMap<String, Task>>) -> (Vec<Task>, Vec<Task>) {
    let mut running = Vec::new();
    let mut done = Vec::new();
    for t in tasks.into_iter().flat_map(|m| m.values()).filter(|t| is_agent_task(t)) {
        if is_running(t) { running.push(t.clone()) } else { done.push(t.clone()) }
    }
    running.sort_by(|a, b| b.started_at.total_cmp(&a.started_at));
    done.sort_by(|a, b| b.ended_at.unwrap_or(b.started_at).total_cmp(&a.ended_at.unwrap_or(a.started_at)));
    (running, done)
}

fn filter_btn(id: SharedString, label: &str, count: usize, active: bool) -> Stateful<Div> {
    div()
        .id(id)
        .px(px(10.))
        .py(px(4.))
        .rounded(px(6.))
        .border_1()
        .flex()
        .items_center()
        .text_size(px(11.5))
        .map(|d| {
            if active {
                d.bg(theme::surface_lighter()).text_color(theme::zinc_200()).border_color(theme::border_light())
            } else {
                d.text_color(theme::zinc_500()).border_color(transparent_black())
            }
        })
        .cursor_pointer()
        .child(label.to_owned())
        .when(count > 0, |d| d.child(div().ml(px(6.)).text_size(px(10.)).text_color(theme::zinc_600()).child(count.to_string())))
}

impl CodibyApp {
    /// The two chips at the right of the chat header.
    pub(crate) fn render_header_chips(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let drawer = self.right.drawer;
        let chip = |id: &'static str, glyph: IconName, tint: u32, label: &'static str, open: bool, ring: u32| {
            div()
                .id(id)
                .h(px(22.))
                .pl(px(6.))
                .pr(px(8.))
                .rounded(px(6.))
                .border_1()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .map(|d| {
                    if open {
                        d.bg(theme::surface_lighter()).border_color(rgb(ring)).text_color(theme::zinc_100())
                    } else {
                        d.border_color(transparent_black()).text_color(theme::zinc_400()).hover(|s| s.bg(theme::surface_light()))
                    }
                })
                .cursor_pointer()
                .child(icon(glyph, 13., rgb(tint)))
                .child(label)
        };
        let res_count = self.right.resources.len();
        let (running, done) = split_tasks(self.right.session.as_ref().and_then(|s| self.right.tasks.get(s)));
        div()
            .flex()
            .items_center()
            .gap(px(2.))
            .child(
                chip("chip-resources", IconName::LayoutGrid, VIOLET_300, "Resources", drawer == Some(Drawer::Resources), VIOLET_500)
                    .when(res_count > 0, |d| {
                        d.child(
                            div()
                                .px(px(6.))
                                .py(px(1.))
                                .rounded_full()
                                .bg(theme::rgba(0x8e51ff2e))
                                .text_size(px(9.5))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(VIOLET_300))
                                .child(res_count.to_string()),
                        )
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.right.drawer = if this.right.drawer == Some(Drawer::Resources) { None } else { Some(Drawer::Resources) };
                        if this.right.drawer.is_some() {
                            if this.active_split_group().is_some() {
                                if let Some(sid) = this.active.clone() {
                                    this.terminals.open.remove(&sid);
                                }
                            }
                            if let Some(id) = this.right.session.clone() {
                                this.load_resources(&id, cx);
                            }
                        }
                        cx.notify();
                    })),
            )
            .child(
                chip("chip-agents", IconName::Bot, CYAN_300, "Agents", drawer == Some(Drawer::Agents), CYAN_500)
                    .map(|d| {
                        if !running.is_empty() {
                            d.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .px(px(6.))
                                    .py(px(1.))
                                    .rounded_full()
                                    .bg(theme::rgba(0x00b8db29))
                                    .text_size(px(9.5))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(CYAN_300))
                                    .child(div().size(px(5.)).rounded_full().bg(rgb(CYAN_300)))
                                    .child(running.len().to_string()),
                            )
                        } else if !done.is_empty() {
                            d.child(
                                div()
                                    .px(px(6.))
                                    .py(px(1.))
                                    .rounded_full()
                                    .bg(hsla(0., 0., 1., 0.08))
                                    .text_size(px(9.5))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::zinc_400())
                                    .child(done.len().to_string()),
                            )
                        } else {
                            d
                        }
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.right.drawer = if this.right.drawer == Some(Drawer::Agents) { None } else { Some(Drawer::Agents) };
                        if this.right.drawer.is_some() && this.active_split_group().is_some() {
                            if let Some(sid) = this.active.clone() {
                                this.terminals.open.remove(&sid);
                            }
                        }
                        cx.notify();
                    })),
            )
    }

    /// Renders Resources or Agents: as a responsive bottom sheet when inside a
    /// Dia split view (`as_sheet == true`), or as the standard 440px side drawer
    /// in normal single-session mode (`as_sheet == false`).
    pub(crate) fn render_drawer(&self, as_sheet: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let panel = match self.right.drawer? {
            Drawer::Resources => self.render_resources(as_sheet, cx).into_any_element(),
            Drawer::Agents => self.render_agents(as_sheet, cx).into_any_element(),
        };
        if !as_sheet {
            return Some(panel);
        }
        let light = theme::is_light();
        let p = self.layout.sheet_anim.clamp(0.05, 1.);
        Some(
            div()
                .id("drawer-bottom-sheet-backdrop")
                .occlude()
                .absolute()
                .inset_0()
                .flex()
                .flex_col()
                .justify_end()
                .child(
                    div()
                        .id("drawer-bottom-sheet-scrim")
                        .flex_1()
                        .min_h(px(48.))
                        .w_full()
                        .bg(hsla(0., 0., 0., (if light { 0.20 } else { 0.44 }) * p))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.right.drawer = None;
                                cx.notify();
                            }),
                        ),
                )
                .child(panel)
                .into_any_element(),
        )
    }

    fn drawer_shell(&self, as_sheet: bool, glyph: IconName, tint: u32, title: &'static str, meta: String, cx: &mut Context<Self>) -> Stateful<Div> {
        let light = theme::is_light();
        let p = self.layout.sheet_anim.clamp(0.05, 1.);
        let base = if as_sheet {
            div()
                .id("drawer-bottom-sheet")
                .w_full()
                .min_w_0()
                .h(relative(0.60 * p))
                .when(p >= 0.99, |d| d.min_h(px(260.)).max_h(px(560.)))
                .flex_none()
                .flex()
                .flex_col()
                .rounded_t(px(16.))
                .overflow_hidden()
                .bg(theme::surface())
                .border_t_1()
                .border_l_1()
                .border_r_1()
                .border_color(theme::border_light())
                .shadow(vec![BoxShadow {
                    color: hsla(0., 0., 0., if light { 0.18 } else { 0.55 }),
                    offset: point(px(0.), px(-8.)),
                    blur_radius: px(24.),
                    spread_radius: px(-4.),
                    inset: false,
                }])
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .h(px(14.))
                        .flex_none()
                        .w_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(div().w(px(36.)).h(px(4.)).rounded_full().bg(theme::border_light())),
                )
        } else {
            div()
                .id("drawer-side-panel")
                .w(px(440.))
                .h_full()
                .flex_none()
                .flex()
                .flex_col()
                .bg(theme::surface())
                .border_l_1()
                .border_color(theme::border())
        };
        base.child(
            div()
                .h(px(if as_sheet { 40. } else { 48. }))
                .flex_none()
                .pl(px(16.))
                .pr(px(12.))
                .flex()
                .items_center()
                .gap(px(10.))
                .border_b_1()
                .border_color(theme::border())
                .child(icon(glyph, if as_sheet { 15. } else { 16. }, rgb(tint)))
                .child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::zinc_100()).child(title))
                .child(div().ml_auto().min_w_0().truncate().text_size(px(11.)).text_color(theme::zinc_600()).child(meta))
                .child(
                    div()
                        .id("drawer-close")
                        .size(px(28.))
                        .flex_none()
                        .rounded(px(6.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .hover(|s| s.bg(theme::surface_lighter()))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.right.drawer = None;
                            cx.notify();
                        }))
                        .child(icon(IconName::X, 15., theme::zinc_500())),
                ),
        )
    }

    fn render_resources(&self, as_sheet: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let items = &self.right.resources;
        let filter = self.right.resource_filter;
        let meta = format!("{} {}", items.len(), if items.len() == 1 { "item" } else { "items" });
        let filters = div()
            .flex()
            .flex_wrap()
            .gap(px(6.))
            .px(px(16.))
            .py(px(if as_sheet { 10. } else { 12. }))
            .border_b_1()
            .border_color(theme::border())
            .children(
                [("all", "All"), ("image", "Images"), ("mockup", "Mockups"), ("file", "Files")].map(|(key, label)| {
                    let n = items.iter().filter(|r| in_filter(r, key)).count();
                    filter_btn(SharedString::from(format!("rf-{key}")), label, n, filter == key).on_click(cx.listener(move |this, _, _, cx| {
                        this.right.resource_filter = key;
                        cx.notify();
                    }))
                }),
            );
        let shown: Vec<&Resource> = items.iter().filter(|r| in_filter(r, filter)).collect();
        let body = if self.right.resources_loading && items.is_empty() {
            div().px(px(4.)).py(px(8.)).text_size(px(12.)).text_color(theme::zinc_600()).child("Loading…").into_any_element()
        } else if shown.is_empty() {
            empty_state(IconName::LayoutGrid, "No resources yet.", "Images you share and mockups the agent generates show up here.", 240., as_sheet)
        } else {
            let sid = self.right.session.clone().unwrap_or_default();
            let mut grid = div().flex().flex_wrap().gap(px(if as_sheet { 12. } else { 14. }));
            for (idx, r) in shown.into_iter().enumerate() {
                let mut card = resource_card(idx, r, as_sheet);
                if r.kind == "mockup" && !sid.is_empty() {
                    let (sid, rid, name) = (sid.clone(), r.id.clone(), r.name.clone());
                    card = card
                        .cursor_pointer()
                        .hover(|s| s.border_color(rgb(VIOLET_400)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_mockup_resource(sid.clone(), rid.clone(), name.clone(), cx);
                        }));
                }
                grid = grid.child(card);
            }
            grid.into_any_element()
        };
        self.drawer_shell(as_sheet, IconName::LayoutGrid, VIOLET_300, "Resources", meta, cx)
            .child(filters)
            .child(div().id("resources-body").flex_1().min_h_0().overflow_y_scroll().p(px(16.)).child(body))
    }

    fn render_agents(&self, as_sheet: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let (running, done) = split_tasks(self.right.session.as_ref().and_then(|s| self.right.tasks.get(s)));
        let filter = self.right.agent_filter;
        let now = now_ms();
        let meta = format!("{} running · {} done", running.len(), done.len());
        let filters = div()
            .flex()
            .flex_wrap()
            .gap(px(6.))
            .px(px(16.))
            .py(px(if as_sheet { 10. } else { 12. }))
            .border_b_1()
            .border_color(theme::border())
            .children(
                [("all", "All", running.len() + done.len()), ("running", "Running", running.len()), ("done", "Completed", done.len())].map(
                    |(key, label, n)| {
                        filter_btn(SharedString::from(format!("af-{key}")), label, n, filter == key).on_click(cx.listener(move |this, _, _, cx| {
                            this.right.agent_filter = key;
                            cx.notify();
                        }))
                    },
                ),
            );
        let shown: Vec<&Task> = running.iter().chain(done.iter()).collect();
        let totals = (
            shown.iter().map(|t| t.total_tokens).sum::<f64>(),
            shown.iter().map(|t| t.tool_uses).sum::<f64>(),
            shown.iter().map(|t| elapsed_ms(t, now)).fold(0., f64::max),
        );
        let mut list = div().id("agents-list").flex_1().min_h_0().overflow_y_scroll().px(px(8.)).pb(px(12.)).flex().flex_col();
        if shown.is_empty() {
            list = list.child(empty_state(
                IconName::Bot,
                "No sub-agents yet.",
                "When the agent delegates work to sub-agents or a workflow, they show up here live.",
                240.,
                as_sheet,
            ));
        } else {
            let label = |text: &'static str| {
                div().mx(px(8.)).mt(px(12.)).mb(px(4.)).text_size(px(10.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::zinc_600()).child(text)
            };
            if filter != "done" && !running.is_empty() {
                list = list.child(label("RUNNING"));
                for t in &running {
                    list = list.child(self.task_row(t, now, cx));
                }
            }
            if filter == "running" && running.is_empty() {
                list = list.child(div().px(px(8.)).py(px(24.)).flex().justify_center().text_size(px(12.)).text_color(theme::zinc_600()).child("Nothing running."));
            }
            if filter != "running" && !done.is_empty() {
                list = list.child(label("COMPLETED"));
                for t in &done {
                    list = list.child(self.task_row(t, now, cx));
                }
            }
        }
        self.drawer_shell(as_sheet, IconName::Bot, CYAN_300, "Agents", meta, cx)
            .child(filters)
            .when(!shown.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_x(px(14.))
                        .gap_y(px(4.))
                        .px(px(16.))
                        .py(px(8.))
                        .border_b_1()
                        .border_color(theme::border())
                        .font_family(theme::FONT_MONO)
                        .text_size(px(10.5))
                        .text_color(theme::zinc_600())
                        .child(stat(fmt_tokens(totals.0), " tokens"))
                        .child(stat(format!("{}", totals.1), " tool uses"))
                        .child(stat(fmt_elapsed(totals.2), " longest")),
                )
            })
            .child(list)
    }

    fn task_row(&self, t: &Task, now: f64, cx: &mut Context<Self>) -> impl IntoElement {
        let running = is_running(t);
        let selected = self.right.selected_task.as_deref() == Some(t.task_id.as_str());
        let line = if running {
            [t.last_tool_name.clone(), t.progress.clone()].into_iter().flatten().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")
        } else {
            format!("{} · {} tokens", task_kind(t), fmt_tokens(t.total_tokens))
        };
        let line = if line.is_empty() { "Starting…".to_string() } else { line };
        let glyph = if running {
            div().size(px(10.)).rounded_full().border(px(1.5)).border_color(rgb(CYAN_300)).into_any_element()
        } else if t.status == "completed" {
            icon(IconName::Check, 12., rgb(EMERALD_400)).into_any_element()
        } else {
            icon(IconName::CircleSlash, 12., if t.status == "failed" { rgb(ROSE_400) } else { theme::zinc_500() }).into_any_element()
        };
        let id = t.task_id.clone();
        div()
            .id(SharedString::from(format!("task-{}", t.task_id)))
            .h(px(28.))
            .px(px(8.))
            .rounded(px(6.))
            .flex()
            .items_center()
            .gap(px(8.))
            .map(|d| if selected { d.bg(theme::surface_lighter()) } else { d.hover(|s| s.bg(theme::surface_light())) })
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.right.selected_task = if this.right.selected_task.as_deref() == Some(id.as_str()) { None } else { Some(id.clone()) };
                cx.notify();
            }))
            .child(div().w(px(12.)).flex_none().flex().justify_center().child(glyph))
            .child(div().max_w(px(150.)).flex_none().truncate().font_family(theme::FONT_MONO).text_size(px(11.5)).text_color(theme::zinc_200()).child(task_title(t)))
            .child(div().flex_1().min_w_0().truncate().font_family(theme::FONT_MONO).text_size(px(11.)).text_color(theme::zinc_600()).child(line))
            .child(div().flex_none().font_family(theme::FONT_MONO).text_size(px(10.5)).text_color(theme::zinc_600()).child(fmt_elapsed(elapsed_ms(t, now))))
            .child(div().w(px(18.)).flex_none())
            .child(div().w(px(16.)).flex_none())
    }
}

fn stat(value: String, suffix: &'static str) -> impl IntoElement {
    div().flex().child(div().text_color(theme::zinc_400()).child(value)).child(suffix)
}

fn empty_state(glyph: IconName, title: &'static str, body: &'static str, max_w: f32, as_sheet: bool) -> AnyElement {
    div()
        .w_full()
        .when(as_sheet, |d| d.py(px(40.)))
        .when(!as_sheet, |d| d.size_full().min_h(px(500.)))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(8.))
        .px(px(24.))
        .text_color(theme::zinc_600())
        .child(div().opacity(0.4).child(icon(glyph, 26., theme::zinc_600())))
        .child(div().text_size(px(12.)).child(title))
        .child(div().max_w(px(max_w)).text_size(px(11.)).line_height(relative(1.375)).text_center().child(body))
        .into_any_element()
}

impl CodibyApp {
    /// Downloads a saved mockup resource's raw HTML from the bridge and opens
    /// it in the embedded browser preview (without URL bar).
    pub(crate) fn open_mockup_resource(&mut self, sid: String, rid: String, name: String, cx: &mut Context<Self>) {
        let port = self.port_for(&sid);
        let display = name.strip_suffix(".html").unwrap_or(&name).to_owned();
        let path = format!("/sessions/{sid}/resources/{rid}/raw");
        self.right.drawer = None;
        cx.spawn(async move |this, cx| {
            let res = cx.background_executor().spawn(async move { crate::api::get_text(port, &path) }).await;
            let _ = this.update(cx, |this, cx| match res {
                Ok(html) => {
                    #[cfg(target_os = "macos")]
                    this.open_mockup(&sid, &display, &html, cx);
                    #[cfg(not(target_os = "macos"))]
                    {
                        let _ = (&sid, &display, &html, cx);
                    }
                }
                Err(e) => eprintln!("codiby: load mockup resource {rid}: {e}"),
            });
        })
        .detach();
        cx.notify();
    }
}

fn resource_card(idx: usize, r: &Resource, as_sheet: bool) -> Stateful<Div> {
    let (glyph, tint, tag) = match r.kind.as_str() {
        "image" => (IconName::Image, Hsla::from(rgb(SKY_300)).opacity(0.7), SKY_300),
        "mockup" => (IconName::LayoutGrid, Hsla::from(rgb(VIOLET_400)).opacity(0.6), VIOLET_300),
        "snippet" => (IconName::CodeXml, Hsla::from(rgb(TEAL_300)).opacity(0.6), AMBER_300),
        _ => (IconName::FileText, Hsla::from(rgb(AMBER_300)).opacity(0.7), AMBER_300),
    };
    let ext = if r.ext.is_empty() { r.kind.clone() } else { r.ext.clone() };
    div()
        .id(("resource-card", idx))
        .w(px(if as_sheet { 172. } else { 196. }))
        .rounded(px(12.))
        .overflow_hidden()
        .bg(theme::surface_light())
        .border_1()
        .border_color(theme::border())
        .child(
            div()
                .relative()
                .h(px(120.))
                .bg(theme::base())
                .flex()
                .items_center()
                .justify_center()
                .child(icon(glyph, 38., tint))
                .child(
                    div()
                        .absolute()
                        .bottom(px(8.))
                        .left(px(8.))
                        .px(px(6.))
                        .py(px(2.))
                        .rounded(px(4.))
                        .bg(hsla(0., 0., 0., 0.55))
                        .text_size(px(9.))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(tag))
                        .child(ext.to_uppercase()),
                ),
        )
        .child(
            div()
                .px(px(10.))
                .py(px(10.))
                .child(div().truncate().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::zinc_200()).child(r.name.clone()))
                .child(
                    div()
                        .mt(px(2.))
                        .text_size(px(10.5))
                        .text_color(theme::zinc_600())
                        .child(format!("{} · {}", human_size(r.size), time_ago(r.created_at))),
                ),
        )
}
