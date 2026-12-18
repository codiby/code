//! Automations (`AutomationsView.tsx`): cron / webhook / one-shot prompts the
//! bridge runs on its own. Definitions from `GET /automations`, the row
//! sparkline from `GET /automations/:id/runs?limit=20`, polled every 15 s
//! while the view is open; the drawer reads the last 50 runs.
//!
//! Not ported: the create / edit form, delete, cancelling a run.

use std::cell::Cell;
use std::collections::HashMap;

use chrono::{Datelike, Local, TimeZone, Timelike};
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::api;
use crate::app::{CodibyApp, now_ms};
use crate::model::NavView;
use crate::theme::{self, alpha};
use crate::ui::icon;

const SPARK_WINDOW: usize = 20;
const HISTORY_PAGE: usize = 50;
const POLL_SECS: u64 = 15;

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Managed {
    #[serde(default)]
    pub by: String,
    #[serde(default)]
    pub edit_hint: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Automation {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub trigger_type: String,
    #[serde(default)]
    pub cron_expression: Option<String>,
    #[serde(default)]
    pub timezone: String,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub prompt: String,
    #[serde(default)]
    pub cwd: String,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub permission_mode: String,
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default)]
    pub max_runtime_ms: Option<f64>,
    #[serde(default)]
    pub next_run_at: Option<f64>,
    #[serde(default)]
    pub target_session_id: Option<String>,
    #[serde(default)]
    pub target_session_name: Option<String>,
    #[serde(default)]
    pub run_at: Option<f64>,
    #[serde(default)]
    pub managed: Option<Managed>,
}

impl Automation {
    /// `isFinishedOnce`.
    fn finished_once(&self, now: f64) -> bool {
        self.trigger_type == "once" && !self.enabled && self.run_at.is_some_and(|t| t > 0. && t <= now)
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Run {
    pub id: String,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub trigger: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub started_at: Option<f64>,
    #[serde(default)]
    pub duration_ms: Option<f64>,
    #[serde(default)]
    pub result_text: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub cost_usd: Option<f64>,
    #[serde(default)]
    pub input_tokens: Option<f64>,
    #[serde(default)]
    pub output_tokens: Option<f64>,
    #[serde(default)]
    pub stop_reason: Option<String>,
    #[serde(default)]
    pub created_at: f64,
}

#[derive(Default)]
pub(crate) struct AutomationsState {
    items: Vec<Automation>,
    sparks: HashMap<String, Vec<Run>>,
    loading: bool,
    error: Option<String>,
    notice: Option<String>,
    selected: Option<String>,
    /// Drawer: history of the selected automation and its filter.
    history: Vec<Run>,
    history_for: Option<String>,
    filter: &'static str,
    prompt_open: bool,
    open_run: Option<String>,
    busy: HashMap<String, bool>,
    started: Cell<bool>,
}

impl AutomationsState {
    /// Opens the drawer on the first automation once loaded (snapshots).
    pub(crate) fn select_first(&mut self) {
        self.selected = Some(String::new());
    }
}

fn runs_path(id: &str, limit: usize, status: Option<&str>) -> String {
    let mut p = format!("/automations/{id}/runs?limit={limit}");
    if let Some(s) = status {
        p.push_str(&format!("&status={s}"));
    }
    p
}

fn fetch_all(port: u16) -> anyhow::Result<(Vec<Automation>, HashMap<String, Vec<Run>>)> {
    let v = api::get_json(port, "/automations")?;
    let items: Vec<Automation> = serde_json::from_value(v.get("automations").cloned().unwrap_or(Value::Array(vec![])))?;
    let mut sparks = HashMap::new();
    for a in &items {
        let runs = api::get_json(port, &runs_path(&a.id, SPARK_WINDOW, None))
            .ok()
            .and_then(|v| serde_json::from_value::<Vec<Run>>(v.get("runs")?.clone()).ok())
            .unwrap_or_default();
        sparks.insert(a.id.clone(), runs);
    }
    Ok((items, sparks))
}

fn fetch_history(port: u16, id: &str, filter: &str) -> Vec<Run> {
    let status = (filter != "all" && !filter.is_empty()).then_some(filter);
    api::get_json(port, &runs_path(id, HISTORY_PAGE, status))
        .ok()
        .and_then(|v| serde_json::from_value::<Vec<Run>>(v.get("runs")?.clone()).ok())
        .unwrap_or_default()
}

// ── Formatting, from `lib/automations.ts` ─────────────────────────────────

const DAY_NAMES: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

fn is_num(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn every(s: &str) -> Option<&str> {
    s.strip_prefix("*/").filter(|n| is_num(n))
}

/// `humanizeCron`.
pub(crate) fn humanize_cron(expr: &str) -> String {
    let p: Vec<&str> = expr.split_whitespace().collect();
    if p.len() != 5 {
        return expr.to_owned();
    }
    let (min, hour, dom, month, dow) = (p[0], p[1], p[2], p[3], p[4]);
    let stars = |xs: &[&str]| xs.iter().all(|x| *x == "*");
    if let Some(n) = every(min) {
        if stars(&[hour, dom, month, dow]) {
            return format!("Every {n} minutes");
        }
    }
    if let Some(n) = every(hour) {
        if is_num(min) && stars(&[dom, month, dow]) {
            return format!("Every {n} hours, at minute {min}");
        }
    }
    if stars(&[min, hour, dom, month, dow]) {
        return "Every minute".into();
    }
    if !is_num(min) {
        return expr.to_owned();
    }
    let minute: u32 = min.parse().unwrap_or(0);
    if stars(&[hour, dom, month, dow]) {
        return if minute == 0 { "Every hour, on the hour".into() } else { format!("Every hour, at minute {minute}") };
    }
    if !is_num(hour) || month != "*" {
        return expr.to_owned();
    }
    let at = format!("{:02}:{minute:02}", hour.parse::<u32>().unwrap_or(0));
    if dom == "*" && dow == "*" {
        return format!("Every day at {at}");
    }
    if dom == "*" && dow.len() == 1 && ('0'..='6').contains(&dow.chars().next().unwrap()) {
        return format!("Every {} at {at}", DAY_NAMES[dow.parse::<usize>().unwrap()]);
    }
    if is_num(dom) && dow == "*" {
        return format!("Day {dom} of every month at {at}");
    }
    expr.to_owned()
}

fn rel_past(ts: f64, now: f64) -> String {
    if ts <= 0. {
        return String::new();
    }
    let mins = ((now - ts) / 60_000.).round();
    if mins < 1. {
        return "now".into();
    }
    if mins < 60. {
        return format!("{mins}m ago");
    }
    let hours = (mins / 60.).round();
    if hours < 24. {
        return format!("{hours}h ago");
    }
    format!("{}d ago", (hours / 24.).round())
}

fn rel_future(ts: Option<f64>, now: f64) -> String {
    let Some(ts) = ts.filter(|t| *t > 0.) else { return "—".into() };
    let mins = ((ts - now) / 60_000.).round() as i64;
    if mins <= 0 {
        return "right now".into();
    }
    if mins < 60 {
        return format!("in {mins}m");
    }
    let hours = mins / 60;
    if hours < 24 {
        let rest = mins % 60;
        return if rest > 0 { format!("in {hours}h {rest}m") } else { format!("in {hours}h") };
    }
    format!("in {}d", (hours as f64 / 24.).round())
}

/// `shortStamp`, in the local zone.
fn short_stamp(ts: Option<f64>, now: f64) -> String {
    let Some(ts) = ts.filter(|t| *t > 0.) else { return "—".into() };
    let (Some(d), Some(n)) = (Local.timestamp_millis_opt(ts as i64).single(), Local.timestamp_millis_opt(now as i64).single()) else {
        return "—".into();
    };
    let time = format!("{:02}:{:02}", d.hour(), d.minute());
    let days = (d.date_naive() - n.date_naive()).num_days();
    match days {
        0 => format!("today {time}"),
        1 => format!("tomorrow {time}"),
        -1 => format!("yesterday {time}"),
        2..=6 => format!("{} {time}", &DAY_NAMES[d.weekday().num_days_from_sunday() as usize][..3]),
        _ => format!("{} {} {time}", MONTHS[d.month0() as usize], d.day()),
    }
}

fn fmt_duration(ms: Option<f64>) -> String {
    let Some(ms) = ms else { return "—".into() };
    let secs = (ms / 1000.).round() as i64;
    if secs < 60 {
        return format!("{secs}s");
    }
    format!("{}m {:02}s", secs / 60, secs % 60)
}

fn fmt_cost(usd: Option<f64>) -> String {
    match usd {
        None => "—".into(),
        Some(u) if u < 1. => format!("${u:.3}"),
        Some(u) => format!("${u:.2}"),
    }
}

fn fmt_tokens(n: Option<f64>) -> String {
    match n {
        None => "—".into(),
        Some(n) if n >= 1000. => format!("{:.1}k", n / 1000.),
        Some(n) => format!("{n}"),
    }
}

fn short_path(p: &str) -> String {
    for pre in ["/Users/", "/home/"] {
        if let Some(rest) = p.strip_prefix(pre) {
            if let Some(i) = rest.find('/') {
                return format!("~{}", &rest[i..]);
            }
        }
    }
    p.to_owned()
}

/// `RUN_STATUS_META`: label, text tone, sparkline tick.
fn status_meta(s: &str) -> (&'static str, Rgba, Rgba) {
    match s {
        "scheduled" => ("Queued", theme::blue_400_v4(), alpha(theme::blue_400_v4(), 0.6)),
        "running" => ("Running", theme::indigo_400(), theme::indigo_400()),
        "succeeded" => ("Succeeded", theme::green_400(), alpha(theme::green_400(), 0.6)),
        "failed" => ("Failed", theme::red_400(), theme::red_400()),
        "timed_out" => ("Timed out", theme::amber_400(), theme::amber_400()),
        "cancelled" => ("Cancelled", theme::zinc_400(), theme::zinc_600()),
        "skipped" => ("Skipped", theme::zinc_400(), theme::surface_lighter()),
        _ => ("Unknown", theme::zinc_400(), theme::zinc_600()),
    }
}

fn status_hint(s: &str) -> Option<&'static str> {
    match s {
        "timed_out" => Some("Stopped on reaching the configured time limit."),
        "cancelled" => Some("Cancelled manually."),
        "skipped" => Some("The previous run was still going when this one was due, so it was not started."),
        _ => None,
    }
}

fn failing(s: &str) -> bool {
    s == "failed" || s == "timed_out"
}

fn trigger_glyph(t: &str) -> IconName {
    match t {
        "webhook" => IconName::Webhook,
        "once" => IconName::CalendarClock,
        _ => IconName::Clock,
    }
}

fn managed_hint(a: &Automation) -> String {
    let m = a.managed.as_ref();
    let by = m.map(|m| if m.by == "agent" { "Agent".to_owned() } else { m.by.clone() }).unwrap_or_default();
    let wher = m.and_then(|m| m.edit_hint.clone()).map(|h| format!(" — change it in {h}")).unwrap_or_default();
    format!("Managed by the {by}{wher}")
}

// ── Shared atoms (the Agent view uses them too) ───────────────────────────

/// `Stat`: a KPI tile.
pub(crate) fn stat(value: impl Into<SharedString>, label: &'static str, tone: Option<Rgba>) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .bg(theme::surface())
        .border_1()
        .border_color(theme::border())
        .rounded(px(8.))
        .px(px(14.))
        .py(px(12.))
        .child(
            div()
                .text_size(px(20.))
                .font_weight(FontWeight::SEMIBOLD)
                .line_height(px(20.))
                .truncate()
                .text_color(tone.unwrap_or(theme::zinc_200()))
                .child(value.into()),
        )
        .child(div().mt(px(6.)).text_size(px(11.)).text_color(theme::zinc_500()).child(label))
}

/// `Toggle`: 34×19 switch.
pub(crate) fn toggle(id: impl Into<ElementId>, on: bool, disabled: bool) -> Stateful<Div> {
    div()
        .id(id)
        .relative()
        .w(px(34.))
        .h(px(19.))
        .flex_none()
        .rounded_full()
        .border_1()
        .when(on, |d| d.bg(alpha(theme::indigo_400(), 0.4)).border_color(gpui_kit::transparent_black()))
        .when(!on, |d| d.bg(theme::surface_lighter()).border_color(theme::border_light()))
        .when(disabled, |d| d.opacity(0.5))
        .when(!disabled, |d| d.cursor_pointer())
        .child(
            div()
                .absolute()
                .top(px(1.))
                .left(px(if on { 16. } else { 1. }))
                .size(px(15.))
                .rounded_full()
                .bg(if on { theme::indigo_400() } else { theme::zinc_300() }),
        )
}

/// `text-[9px] uppercase` pill with a border.
pub(crate) fn pill(text: &str, fg: Rgba, bg: Rgba, border: Rgba) -> Div {
    div()
        .flex_none()
        .px(px(6.))
        .py(px(2.))
        .rounded_full()
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_color(fg)
        .text_size(px(9.))
        .line_height(px(13.5))
        .font_weight(FontWeight::SEMIBOLD)
        .child(text.to_uppercase())
}

/// The 48px view header: icon, title, muted subtitle.
pub(crate) fn view_header(glyph: IconName, title: &'static str, sub: &'static str) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .min_w_0()
        .text_size(px(15.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme::zinc_200())
        .child(icon(glyph, 16., theme::indigo_400()))
        .child(title)
        .child(div().ml(px(4.)).min_w_0().truncate().text_size(px(11.)).font_weight(FontWeight::NORMAL).text_color(theme::zinc_600()).child(sub))
}

pub(crate) fn reload_button(id: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(28.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .hover(|s| s.bg(theme::surface_light()))
        .cursor_pointer()
        .child(icon(IconName::RotateCw, 13., theme::zinc_500()))
}

fn section_title(title: &'static str) -> Div {
    div().text_size(px(10.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::zinc_600()).child(title.to_uppercase())
}

impl CodibyApp {
    fn automations_reload(&mut self, cx: &mut Context<Self>) {
        self.automations.loading = true;
        let port = api::server_port();
        cx.spawn(async move |this, cx| {
            let res = cx.background_executor().spawn(async move { fetch_all(port) }).await;
            let _ = this.update(cx, |this, cx| {
                let st = &mut this.automations;
                st.loading = false;
                match res {
                    Ok((items, sparks)) => {
                        st.items = items;
                        st.sparks = sparks;
                        st.error = None;
                        if st.selected.as_deref() == Some("") {
                            st.selected = st.items.iter().find(|a| a.enabled).or(st.items.first()).map(|a| a.id.clone());
                        }
                    }
                    Err(e) => st.error = Some(e.to_string()),
                }
                this.automations_history(false, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Loads the drawer's history when the selection or filter changed (or `force`).
    fn automations_history(&mut self, force: bool, cx: &mut Context<Self>) {
        let st = &mut self.automations;
        let Some(id) = st.selected.clone().filter(|s| !s.is_empty()) else { return };
        let key = format!("{id}:{}", st.filter);
        if !force && st.history_for.as_deref() == Some(key.as_str()) {
            return;
        }
        if st.history_for.as_deref().is_none_or(|k| !k.starts_with(&format!("{id}:"))) {
            st.history.clear();
        }
        st.history_for = Some(key);
        let filter = st.filter;
        let port = api::server_port();
        cx.spawn(async move |this, cx| {
            let id2 = id.clone();
            let runs = cx.background_executor().spawn(async move { fetch_history(port, &id2, filter) }).await;
            let _ = this.update(cx, |this, cx| {
                if this.automations.selected.as_deref() == Some(id.as_str()) {
                    this.automations.history = runs;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// First render starts the load and a poll that re-reads while the view is shown.
    fn automations_start(&self, cx: &mut Context<Self>) {
        if self.automations.started.replace(true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            let _ = this.update(cx, |this, cx| this.automations_reload(cx));
            loop {
                cx.background_executor().timer(std::time::Duration::from_secs(POLL_SECS)).await;
                let alive = this.update(cx, |this, cx| {
                    if this.nav == NavView::Automations {
                        this.automations_reload(cx);
                        this.automations_history(true, cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Untested against the live bridge on purpose: it changes server state.
    fn automations_mutate(&mut self, id: String, method: &'static str, path: String, body: Value, cx: &mut Context<Self>) {
        self.automations.busy.insert(id.clone(), true);
        let port = api::server_port();
        cx.spawn(async move |this, cx| {
            let res = cx.background_executor().spawn(async move { api::send_json(port, method, &path, &body) }).await;
            let _ = this.update(cx, |this, cx| {
                this.automations.busy.remove(&id);
                match res {
                    Ok(v) => {
                        if let Some(e) = v.get("error").and_then(Value::as_str) {
                            this.automations.notice = Some(e.to_owned());
                        } else if v.get("skipped").and_then(Value::as_bool) == Some(true) {
                            this.automations.notice = Some("The run was skipped: a run was already in progress.".into());
                        }
                    }
                    Err(e) => this.automations.notice = Some(e.to_string()),
                }
                this.automations_reload(cx);
                this.automations_history(true, cx);
            });
        })
        .detach();
    }

    fn automations_toggle(&mut self, a: &Automation, cx: &mut Context<Self>) {
        if a.managed.is_some() {
            let hint = a.managed.as_ref().and_then(|m| m.edit_hint.clone()).map(|h| format!(" — change it in {h}")).unwrap_or_default();
            self.automations.notice = Some(format!("“{}” is managed by the Agent{hint}.", a.name));
            cx.notify();
            return;
        }
        self.automations_mutate(a.id.clone(), "POST", format!("/automations/{}/update", a.id), json!({"enabled": !a.enabled}), cx);
    }

    fn automations_run_now(&mut self, a: &Automation, cx: &mut Context<Self>) {
        self.automations_mutate(a.id.clone(), "POST", format!("/automations/{}/run", a.id), json!({}), cx);
    }

    pub(crate) fn render_automations(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.automations_start(cx);
        let st = &self.automations;
        let now = now_ms();
        let header = div()
            .h(px(48.))
            .flex_none()
            .border_b_1()
            .border_color(theme::border())
            .flex()
            .items_center()
            .justify_between()
            .px(px(20.))
            .child(view_header(IconName::Zap, "Automations", "prompts that run on their own on a schedule"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(reload_button("automations-reload").on_click(cx.listener(|this, _, _, cx| this.automations_reload(cx))))
                    .child(
                        div()
                            .h(px(30.))
                            .px(px(12.))
                            .rounded(px(6.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .bg(theme::indigo_400())
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::base())
                            .child(icon(IconName::Plus, 13., theme::base()))
                            .child("New automation"),
                    ),
            );

        let mut body = div().id("automations-body").flex_1().min_h_0().overflow_y_scroll().px(px(20.)).py(px(18.));
        if let Some(err) = &st.error {
            body = body.child(
                div()
                    .mt(px(80.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(div().text_size(px(13.)).text_color(theme::zinc_300()).child("Couldn't load automations"))
                    .child(div().mt(px(6.)).text_size(px(11.5)).font_family(theme::FONT_MONO).text_color(theme::zinc_500()).child(err.clone())),
            );
        } else if st.items.is_empty() && st.loading {
            body = body.child(div().pt(px(130.)).flex().justify_center().child(icon(IconName::LoaderCircle, 18., theme::zinc_600())));
        } else if st.items.is_empty() {
            body = body.child(
                div()
                    .pt(px(54.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(
                        div()
                            .size(px(48.))
                            .rounded(px(12.))
                            .bg(alpha(theme::indigo_500(), 0.12))
                            .flex()
                            .items_center()
                            .justify_center()
                            .mb(px(16.))
                            .child(icon(IconName::Zap, 22., theme::indigo_400())),
                    )
                    .child(div().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::zinc_200()).child("No automations yet"))
                    .child(
                        div()
                            .mt(px(6.))
                            .text_size(px(12.))
                            .text_color(theme::zinc_500())
                            .child("An automation runs a prompt in your folder on the schedule you set, without you opening a session."),
                    ),
            );
        } else {
            let day_ago = now - 86_400_000.;
            let active = st.items.iter().filter(|a| a.enabled).count();
            let empty = Vec::new();
            let runs_of = |id: &str| st.sparks.get(id).unwrap_or(&empty);
            let running = st.items.iter().filter(|a| runs_of(&a.id).iter().any(|r| r.status == "running" || r.status == "scheduled")).count();
            let fail = st.items.iter().filter(|a| runs_of(&a.id).iter().any(|r| failing(&r.status) && r.created_at >= day_ago)).count();
            body = body.child(
                div()
                    .flex()
                    .gap(px(10.))
                    .mb(px(18.))
                    .child(stat(active.to_string(), "Active", (active > 0).then(theme::green_400)))
                    .child(stat((st.items.len() - active).to_string(), "Paused", None))
                    .child(stat(running.to_string(), "Running now", (running > 0).then(theme::indigo_400)))
                    .child(stat(fail.to_string(), "Failing (24h)", (fail > 0).then(theme::red_400))),
            );
            let mut list = div().flex().flex_col().gap(px(8.));
            for a in &st.items {
                list = list.child(self.render_automation_row(a, runs_of(&a.id), now, cx));
            }
            body = body.child(list);
        }

        let notice = st.notice.clone().map(|n| {
            div()
                .px(px(20.))
                .py(px(8.))
                .border_b_1()
                .border_color(theme::border())
                .bg(alpha(theme::amber_500(), 0.08))
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(px(11.5))
                .text_color(theme::amber_300())
                .child(icon(IconName::TriangleAlert, 13., theme::amber_300()))
                .child(n)
        });

        let selected = st.selected.as_ref().and_then(|id| st.items.iter().find(|a| &a.id == id));
        let drawer = selected.map(|a| self.render_automation_drawer(a, now, window, cx));

        div()
            .size_full()
            .flex()
            .flex_col()
            .min_w_0()
            .bg(theme::surface())
            .line_height(relative(1.5))
            .child(header)
            .when_some(notice, |d, n| d.child(n))
            .child(body)
            .when_some(drawer, |d, dr| d.child(dr))
    }

    fn render_automation_row(&self, a: &Automation, runs: &[Run], now: f64, cx: &mut Context<Self>) -> impl IntoElement {
        let last = runs.iter().find(|r| r.status != "scheduled" && r.status != "running");
        let running = runs.iter().any(|r| r.status == "running");
        let webhook = a.trigger_type == "webhook";
        let once = a.trigger_type == "once";
        let cron = a.cron_expression.clone().unwrap_or_default();
        let humanized = humanize_cron(&cron);
        let busy = self.automations.busy.get(&a.id).copied().unwrap_or(false);

        let status_pill = if running {
            pill("Running", theme::indigo_400(), alpha(theme::indigo_500(), 0.12), alpha(theme::indigo_400(), 0.35))
        } else if !a.enabled {
            pill(if a.finished_once(now) { "Done" } else { "Paused" }, theme::zinc_500(), alpha(theme::zinc_500_v4(), 0.1), alpha(theme::zinc_500_v4(), 0.3))
        } else if let Some(l) = runs.iter().find(|r| r.status != "scheduled").filter(|r| failing(&r.status)) {
            pill(status_meta(&l.status).0, theme::red_400(), alpha(theme::red_500(), 0.1), alpha(theme::red_400(), 0.3))
        } else {
            pill("Active", theme::green_400(), alpha(theme::green_500(), 0.1), alpha(theme::green_400(), 0.3))
        };

        let code = |t: String, mono: bool| {
            div()
                .text_size(px(10.))
                .line_height(px(15.))
                .text_color(theme::zinc_400())
                .bg(theme::base())
                .border_1()
                .border_color(theme::border())
                .rounded(px(4.))
                .px(px(6.))
                .py(px(1.))
                .when(mono, |d| d.font_family(theme::FONT_MONO))
                .child(t)
        };
        let dot = || div().text_color(theme::zinc_700()).child("·");
        let mut meta = div().flex().flex_wrap().items_center().gap_x(px(8.)).gap_y(px(4.)).mt(px(4.)).text_size(px(11.)).text_color(theme::zinc_500());
        if webhook {
            meta = meta.child("When its webhook is called");
        } else if once {
            meta = meta.child(format!("Once · {}", short_stamp(a.run_at, now)));
        } else {
            if humanized != cron {
                meta = meta.child(humanized.clone());
            }
            meta = meta.child(code(cron.clone(), true)).child(code(a.timezone.clone(), false));
        }
        meta = meta.child(dot());
        if a.target_session_id.is_some() {
            meta = meta.child(target_label(a));
        } else {
            meta = meta
                .child(div().max_w(px(220.)).truncate().font_family(theme::FONT_MONO).text_size(px(10.5)).child(short_path(&a.cwd)))
                .child(dot())
                .child(format!("{}{}", a.provider, a.model.as_ref().map(|m| format!(" · {m}")).unwrap_or_default()));
        }

        let mut strip = div().flex().gap(px(2.)).items_end();
        for r in runs.iter().rev() {
            strip = strip.child(div().w(px(4.)).h(px(14.)).rounded(px(1.)).bg(status_meta(&r.status).2));
        }
        let (last_text, last_tone) = if running {
            ("running…".to_owned(), theme::indigo_400())
        } else if let Some(l) = last {
            let m = status_meta(&l.status);
            (format!("{} · {}", m.0.to_lowercase(), rel_past(l.created_at, now)), m.1)
        } else {
            ("no runs".to_owned(), theme::zinc_600())
        };

        let (next_b, next_sub) = if webhook {
            (if a.enabled { "Waiting" } else { "—" }.to_owned(), if a.enabled { "for its webhook" } else { "paused" }.to_owned())
        } else {
            (
                if a.enabled { rel_future(a.next_run_at, now) } else { "—".into() },
                if a.enabled { short_stamp(a.next_run_at, now) } else if a.finished_once(now) { "ran once".into() } else { "paused".into() },
            )
        };

        let id = a.id.clone();
        let (ta, ra) = (a.clone(), a.clone());
        div()
            .id(SharedString::from(format!("aut-{}", a.id)))
            .flex()
            .items_center()
            .gap(px(14.))
            .bg(theme::surface())
            .border_1()
            .border_color(theme::border())
            .rounded(px(8.))
            .px(px(14.))
            .py(px(12.))
            .cursor_pointer()
            .hover(|s| s.border_color(theme::border_light()).bg(theme::surface_light()))
            .when(!a.enabled, |d| d.opacity(0.6))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.automations.selected = Some(id.clone());
                this.automations.prompt_open = false;
                this.automations.open_run = None;
                this.automations_history(false, cx);
                cx.notify();
            }))
            .child(
                div()
                    .size(px(32.))
                    .flex_none()
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(if a.enabled { alpha(theme::indigo_500(), 0.12) } else { alpha(theme::zinc_500_v4(), 0.12) })
                    .child(icon(trigger_glyph(&a.trigger_type), 16., if a.enabled { theme::indigo_400() } else { theme::zinc_500() })),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::zinc_200())
                            .child(div().min_w_0().truncate().child(a.name.clone()))
                            .child(status_pill)
                            .when(a.managed.is_some(), |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(4.))
                                        .child(pill(
                                            if a.managed.as_ref().is_some_and(|m| m.by == "agent") { "Managed by the Agent" } else { "Managed" },
                                            theme::indigo_300(),
                                            alpha(theme::indigo_400(), 0.1),
                                            alpha(theme::indigo_400(), 0.3),
                                        )),
                                )
                            }),
                    )
                    .child(meta),
            )
            .child(
                div()
                    .w(px(120.))
                    .flex_none()
                    .child(if runs.is_empty() {
                        div().text_size(px(11.)).text_color(theme::zinc_600()).child("no history")
                    } else {
                        strip
                    })
                    .child(div().mt(px(4.)).text_size(px(11.)).text_color(last_tone).child(last_text)),
            )
            .child(
                div()
                    .w(px(128.))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .items_end()
                    .text_size(px(11.))
                    .text_color(theme::zinc_500())
                    .child(div().font_weight(FontWeight::MEDIUM).text_color(theme::zinc_400()).child(next_b))
                    .child(next_sub),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .flex_none()
                    .child(
                        div()
                            .id(SharedString::from(format!("aut-run-{}", a.id)))
                            .size(px(26.))
                            .rounded(px(6.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .hover(|s| s.bg(theme::surface_lighter()))
                            .when(busy, |d| d.opacity(0.4))
                            .child(icon(if busy { IconName::LoaderCircle } else { IconName::Play }, 13., theme::zinc_600()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if !this.automations.busy.contains_key(&ra.id) {
                                    this.automations_run_now(&ra, cx);
                                }
                            })),
                    )
                    .child(toggle(SharedString::from(format!("aut-toggle-{}", a.id)), a.enabled, busy || a.managed.is_some()).on_click(cx.listener(
                        move |this, _, _, cx| {
                            cx.stop_propagation();
                            if !this.automations.busy.contains_key(&ta.id) {
                                this.automations_toggle(&ta, cx);
                            }
                        },
                    ))),
            )
    }

    fn render_automation_drawer(&self, a: &Automation, now: f64, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let st = &self.automations;
        let runs = &st.history;
        let viewport = window.viewport_size();
        let webhook = a.trigger_type == "webhook";
        let once = a.trigger_type == "once";
        let cron = a.cron_expression.clone().unwrap_or_default();
        let humanized = humanize_cron(&cron);
        let busy = st.busy.get(&a.id).copied().unwrap_or(false);

        let finished: Vec<&Run> = runs.iter().filter(|r| !matches!(r.status.as_str(), "scheduled" | "running" | "skipped")).collect();
        let ok = finished.iter().filter(|r| r.status == "succeeded").count();
        let total = finished.len();
        let cost: f64 = runs.iter().filter_map(|r| r.cost_usd).sum();
        let last = runs.iter().find(|r| r.status != "scheduled");

        let kpi = |label: String, value: String, tone: Option<Rgba>, sub: String| {
            div()
                .flex_1()
                .min_w_0()
                .bg(theme::base())
                .border_1()
                .border_color(theme::border())
                .rounded(px(6.))
                .px(px(10.))
                .py(px(8.))
                .child(div().text_size(px(9.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::zinc_600()).child(label.to_uppercase()))
                .child(div().mt(px(6.)).text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(tone.unwrap_or(theme::zinc_200())).child(value))
                .child(div().text_size(px(11.)).text_color(theme::zinc_500()).child(sub))
        };
        let next_kpi = if webhook {
            kpi("Trigger".into(), if a.enabled { "Webhook" } else { "Paused" }.into(), None, if a.enabled { "waiting for a call" } else { "not answering calls" }.into())
        } else if a.finished_once(now) {
            kpi("Next".into(), "Done".into(), None, format!("was due {}", short_stamp(a.run_at, now)))
        } else {
            kpi(
                "Next".into(),
                if a.enabled { rel_future(a.next_run_at, now) } else { "Paused".into() },
                None,
                if a.enabled { short_stamp(a.next_run_at, now) } else { "not scheduled".into() },
            )
        };
        let last_kpi = match last {
            Some(l) => {
                let m = status_meta(&l.status);
                kpi("Last".into(), m.0.into(), Some(m.1), format!("{} · {}", rel_past(l.created_at, now), fmt_duration(l.duration_ms)))
            }
            None => kpi("Last".into(), "—".into(), None, "no runs".into()),
        };
        let kpis = div()
            .flex()
            .gap(px(8.))
            .mb(px(16.))
            .child(next_kpi)
            .child(last_kpi)
            .child(kpi(
                format!("Success ({total})"),
                if total > 0 { format!("{ok}/{total}") } else { "—".into() },
                None,
                if total > 0 { format!("{}%", ((ok as f64 / total as f64) * 100.).round()) } else { "no data".into() },
            ))
            .child(kpi(
                "Cost".into(),
                if total > 0 { fmt_cost(Some(cost)) } else { "—".into() },
                None,
                if total > 0 { format!("~{} / run", fmt_cost(Some(cost / total as f64))) } else { "no data".into() },
            ));

        let section = |title: &'static str, action: Option<AnyElement>| {
            div().mb(px(8.)).flex().items_center().justify_between().child(section_title(title)).when_some(action, |d, a| d.child(a))
        };

        let prompt_open = st.prompt_open;
        let prompt = div()
            .mb(px(18.))
            .child(section(
                "Prompt",
                Some(
                    div()
                        .id("aut-prompt-toggle")
                        .text_size(px(11.))
                        .text_color(theme::indigo_400())
                        .cursor_pointer()
                        .child(if prompt_open { "collapse" } else { "expand" })
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.automations.prompt_open = !this.automations.prompt_open;
                            cx.notify();
                        }))
                        .into_any_element(),
                ),
            ))
            .child(
                div().bg(theme::base()).border_1().border_color(theme::border()).rounded(px(6.)).px(px(12.)).py(px(10.)).child(
                    div()
                        .text_size(px(12.))
                        .line_height(relative(1.55))
                        .text_color(theme::zinc_400())
                        .when(!prompt_open, |d| d.max_h(px(80.)).overflow_hidden())
                        .child(a.prompt.clone()),
                ),
            );

        let dt = |t: &'static str| div().w(px(80.)).flex_none().text_color(theme::zinc_600()).child(t);
        let row = |t: &'static str, dd: Div| div().flex().gap(px(14.)).child(dt(t)).child(dd.flex_1().min_w_0());
        let trigger = if webhook {
            div().text_color(theme::zinc_400()).child("Webhook — only runs when something calls its URL")
        } else if once {
            div().text_color(theme::zinc_400()).child(format!("Once — {}, then it turns itself off", short_stamp(a.run_at, now)))
        } else {
            div()
                .flex()
                .flex_wrap()
                .items_baseline()
                .text_color(theme::zinc_400())
                .when(humanized != cron, |d| d.child(format!("{humanized} · ")))
                .child(div().font_family(theme::FONT_MONO).text_size(px(11.)).text_color(theme::zinc_300()).child(cron.clone()))
                .child(format!(" · {}", a.timezone))
        };
        let (pm_label, pm_hint) = match a.permission_mode.as_str() {
            "acceptEdits" => ("Accept edits", "Edits files without asking; anything else stops."),
            "bypassPermissions" => ("No limits", "Does anything without asking, including commands."),
            "plan" => ("Plan only", "Only drafts a plan; touches nothing."),
            _ => ("Ask", "Stops at any action that needs permission."),
        };
        let limit = match a.max_runtime_ms {
            Some(ms) if ms > 0. => {
                let preset = match ms as i64 {
                    120_000 => Some("2 minutes"),
                    600_000 => Some("10 minutes"),
                    1_800_000 => Some("30 minutes"),
                    3_600_000 => Some("1 hour"),
                    _ => None,
                };
                format!("stops after {}", preset.map(str::to_owned).unwrap_or_else(|| fmt_duration(Some(ms))))
            }
            _ => "no time limit".into(),
        };
        let (busy_lead, busy_tail) = if a.target_session_id.is_some() {
            (" · if the session is busy, ", if once { "it retries every minute (10 times)" } else { "it is skipped" })
        } else {
            (" · if one is already running, ", "it is skipped")
        };
        let mut settings = div()
            .bg(theme::base())
            .border_1()
            .border_color(theme::border())
            .rounded(px(6.))
            .px(px(12.))
            .py(px(10.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .text_size(px(12.))
            .child(row("Trigger", trigger));
        if let Some(target) = a.target_session_id.clone() {
            let has_name = a.target_session_name.is_some();
            settings = settings
                .child(row(
                    "Runs in",
                    div().flex().items_center().gap(px(8.)).text_color(theme::zinc_400()).child(target_label(a)).when(has_name, |d| {
                        d.child(
                            div()
                                .id("aut-open-target")
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .text_size(px(11.))
                                .text_color(theme::indigo_400())
                                .cursor_pointer()
                                .child("Open")
                                .child(icon(IconName::ArrowUpRight, 11., theme::indigo_400()))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.automations.selected = None;
                                    this.open_session(target.clone(), cx);
                                })),
                        )
                    }),
                ))
                .child(row("Agent", div().text_color(theme::zinc_500()).child("The session's own folder, model and permissions")));
        } else {
            let effort = a.effort.as_deref().map(|e| format!(" · effort {}", if e == "xhigh" { "very high" } else { e })).unwrap_or_default();
            settings = settings
                .child(row("Folder", div().truncate().font_family(theme::FONT_MONO).text_size(px(11.)).text_color(theme::zinc_400()).child(a.cwd.clone())))
                .child(row(
                    "Agent",
                    div().text_color(theme::zinc_400()).child(format!("{}{}{effort}", a.provider, a.model.as_ref().map(|m| format!(" · {m}")).unwrap_or_default())),
                ))
                .child(row(
                    "Permissions",
                    div().flex().flex_wrap().text_color(theme::zinc_400()).child(pm_label).child(div().text_color(theme::zinc_600()).child(format!(" — {pm_hint}"))),
                ));
        }
        settings = settings.child(row(
            "Limits",
            div()
                .flex()
                .flex_wrap()
                .text_color(theme::zinc_400())
                .child(format!("{limit}{busy_lead}"))
                .child(div().font_weight(FontWeight::MEDIUM).text_color(theme::zinc_300()).child(busy_tail)),
        ));

        let filter = st.filter;
        let mut filters = div().flex().gap(px(4.));
        for (fid, label) in [("all", "All"), ("failed", "Failed"), ("skipped", "Skipped")] {
            let on = filter == fid || (filter.is_empty() && fid == "all");
            filters = filters.child(
                div()
                    .id(SharedString::from(format!("aut-filter-{fid}")))
                    .text_size(px(10.))
                    .line_height(px(15.))
                    .px(px(8.))
                    .py(px(3.))
                    .rounded(px(4.))
                    .border_1()
                    .cursor_pointer()
                    .when(on, |d| d.bg(theme::surface_lighter()).text_color(theme::zinc_100()).border_color(theme::border_light()))
                    .when(!on, |d| d.text_color(theme::zinc_500()).border_color(gpui_kit::transparent_black()))
                    .child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.automations.filter = fid;
                        this.automations_history(false, cx);
                        cx.notify();
                    })),
            );
        }
        let mut run_list = div().flex().flex_col().gap(px(1.)).bg(theme::border()).border_1().border_color(theme::border()).rounded(px(6.)).overflow_hidden();
        for r in runs {
            run_list = run_list.child(self.render_run_row(r, now, cx));
        }
        let runs_body = if runs.is_empty() {
            div()
                .py(px(24.))
                .flex()
                .justify_center()
                .text_size(px(12.))
                .text_color(theme::zinc_600())
                .child(if filter == "all" || filter.is_empty() { "It has not run yet." } else { "No runs with this status." })
        } else {
            run_list
        };

        let (ta, ra) = (a.clone(), a.clone());
        let action = |eid: &'static str, glyph: IconName, label: &'static str| {
            div()
                .id(eid)
                .h(px(28.))
                .px(px(10.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(12.))
                .text_color(theme::zinc_400())
                .border_1()
                .border_color(theme::border())
                .child(icon(glyph, 12., theme::zinc_400()))
                .child(label)
        };
        let close = cx.listener(|this, _, _, cx| {
            this.automations.selected = None;
            cx.notify();
        });
        let panel = div()
            .id("aut-drawer")
            .occlude()
            .absolute()
            .top(px(36.))
            .right_0()
            .bottom_0()
            .w(px(620.))
            .bg(theme::surface())
            .border_l_1()
            .border_color(theme::border_light())
            .flex()
            .flex_col()
            .font_family(theme::FONT_SANS)
            .line_height(relative(1.5))
            .child(
                div()
                    .px(px(18.))
                    .pt(px(16.))
                    .pb(px(14.))
                    .border_b_1()
                    .border_color(theme::border())
                    .flex_none()
                    .child(
                        div()
                            .flex()
                            .items_start()
                            .gap(px(10.))
                            .child(
                                div()
                                    .size(px(30.))
                                    .flex_none()
                                    .rounded(px(6.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(alpha(theme::indigo_500(), 0.12))
                                    .child(icon(trigger_glyph(&a.trigger_type), 15., theme::indigo_400())),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(div().truncate().text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::zinc_200()).child(a.name.clone()))
                                    .when_some(a.description.clone().filter(|d| !d.is_empty()), |d, desc| {
                                        d.child(div().mt(px(4.)).text_size(px(12.)).text_color(theme::zinc_500()).child(desc))
                                    })
                                    .when(a.managed.is_some(), |d| {
                                        d.child(
                                            div()
                                                .mt(px(6.))
                                                .flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .text_size(px(11.))
                                                .text_color(alpha(theme::indigo_300(), 0.9))
                                                .child(icon(IconName::Lock, 11., theme::indigo_300()))
                                                .child(format!("{}.", managed_hint(a))),
                                        )
                                    }),
                            )
                            .child(toggle("aut-drawer-toggle", a.enabled, busy || a.managed.is_some()).on_click(cx.listener(move |this, _, _, cx| {
                                if !this.automations.busy.contains_key(&ta.id) {
                                    this.automations_toggle(&ta, cx);
                                }
                            })))
                            .child(
                                div()
                                    .id("aut-drawer-close")
                                    .size(px(26.))
                                    .rounded(px(6.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .hover(|s| s.bg(theme::surface_lighter()))
                                    .cursor_pointer()
                                    .child(icon(IconName::X, 15., theme::zinc_600()))
                                    .on_click(close),
                            ),
                    )
                    .child(
                        div()
                            .mt(px(12.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                div()
                                    .id("aut-drawer-run")
                                    .h(px(28.))
                                    .px(px(10.))
                                    .rounded(px(6.))
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .bg(theme::indigo_400())
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::base())
                                    .cursor_pointer()
                                    .when(busy, |d| d.opacity(0.5))
                                    .child(icon(if busy { IconName::LoaderCircle } else { IconName::Play }, 11., theme::base()))
                                    .child("Run now")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if !this.automations.busy.contains_key(&ra.id) {
                                            this.automations_run_now(&ra, cx);
                                        }
                                    })),
                            )
                            .when(a.managed.is_none(), |d| d.child(action("aut-edit", IconName::Pencil, "Edit")).child(action("aut-dup", IconName::Copy, "Duplicate")))
                            .child(div().flex_1())
                            .child(div().size(px(26.)).flex().items_center().justify_center().child(icon(IconName::Trash, 14., theme::zinc_600()))),
                    ),
            )
            .child(
                div()
                    .id("aut-drawer-body")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(18.))
                    .py(px(16.))
                    .child(kpis)
                    .child(prompt)
                    .child(div().mb(px(18.)).child(section("Settings", None)).child(settings))
                    .child(div().mb(px(18.)).child(section("Runs", Some(filters.into_any_element()))).child(runs_body)),
            );

        deferred(
            anchored().position(point(px(0.), px(0.))).child(
                div()
                    .w(viewport.width)
                    .h(viewport.height)
                    .relative()
                    .child(
                        div()
                            .id("aut-scrim")
                            .absolute()
                            .inset_0()
                            .bg(theme::scrim())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.automations.selected = None;
                                cx.notify();
                            })),
                    )
                    .child(panel),
            ),
        )
        .with_priority(1)
    }

    fn render_run_row(&self, r: &Run, now: f64, cx: &mut Context<Self>) -> impl IntoElement {
        let (label, tone, tick) = status_meta(&r.status);
        let active = r.status == "running" || r.status == "scheduled";
        let open = self.automations.open_run.as_deref() == Some(r.id.as_str());
        let when = match (active, r.started_at) {
            (true, Some(t)) => format!("started {}", rel_past(t, now)),
            _ => short_stamp(Some(r.created_at), now),
        };
        let rid = r.id.clone();
        let mut row = div().bg(theme::base()).hover(|s| s.bg(theme::surface())).child(
            div()
                .id(SharedString::from(format!("run-{}", r.id)))
                .w_full()
                .px(px(12.))
                .py(px(10.))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    let st = &mut this.automations;
                    st.open_run = if st.open_run.as_deref() == Some(rid.as_str()) { None } else { Some(rid.clone()) };
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .text_size(px(12.))
                        .child(div().size(px(7.)).flex_none().rounded_full().bg(tick))
                        .child(div().w(px(76.)).flex_none().font_weight(FontWeight::MEDIUM).text_color(tone).child(label))
                        .child(
                            div()
                                .flex_none()
                                .px(px(6.))
                                .py(px(1.))
                                .rounded(px(4.))
                                .bg(theme::surface_lighter())
                                .text_size(px(9.))
                                .line_height(px(13.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::zinc_500())
                                .child(r.trigger.to_uppercase()),
                        )
                        .child(div().flex_1().min_w_0().truncate().text_size(px(11.)).text_color(theme::zinc_500()).child(when))
                        .child(div().w(px(56.)).flex_none().flex().justify_end().text_size(px(11.)).text_color(theme::zinc_500()).child(fmt_duration(r.duration_ms)))
                        .child(div().w(px(64.)).flex_none().flex().justify_end().text_size(px(11.)).text_color(theme::zinc_500()).child(fmt_cost(r.cost_usd))),
                ),
        );
        if open {
            let text = r.error.clone().or_else(|| r.result_text.clone()).or_else(|| status_hint(&r.status).map(str::to_owned));
            let is_err = r.error.is_some() && r.status != "skipped";
            let tokens = if r.input_tokens.is_some() || r.output_tokens.is_some() {
                format!("{}↓ {}↑", fmt_tokens(r.input_tokens), fmt_tokens(r.output_tokens))
            } else {
                String::new()
            };
            let session = r.session_id.clone();
            row = row.child(
                div().px(px(12.)).pb(px(12.)).child(
                    div()
                        .pt(px(10.))
                        .border_t_1()
                        .border_color(theme::border())
                        .when_some(text, |d, t| {
                            d.child(
                                div()
                                    .id(SharedString::from(format!("run-text-{}", r.id)))
                                    .max_h(px(180.))
                                    .overflow_y_scroll()
                                    .text_size(px(11.))
                                    .line_height(relative(1.6))
                                    .rounded(px(4.))
                                    .border_1()
                                    .px(px(10.))
                                    .py(px(8.))
                                    .when(is_err, |d| d.text_color(theme::red_300()).border_color(alpha(theme::red_400(), 0.25)).bg(alpha(theme::red_500(), 0.05)))
                                    .when(!is_err, |d| d.text_color(theme::zinc_400()).border_color(theme::border()).bg(theme::surface()))
                                    .child(t),
                            )
                        })
                        .child(
                            div()
                                .mt(px(8.))
                                .flex()
                                .items_center()
                                .gap(px(12.))
                                .text_size(px(11.))
                                .text_color(theme::zinc_600())
                                .when(!tokens.is_empty(), |d| d.child(tokens))
                                .when_some(r.stop_reason.clone(), |d, s| d.child(format!("stop: {s}")))
                                .child(div().flex_1())
                                .when_some(session, |d, sid| {
                                    d.child(
                                        div()
                                            .id(SharedString::from(format!("run-open-{}", r.id)))
                                            .flex()
                                            .items_center()
                                            .gap(px(4.))
                                            .text_color(theme::indigo_400())
                                            .cursor_pointer()
                                            .child("Open session")
                                            .child(icon(IconName::ArrowUpRight, 11., theme::indigo_400()))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.automations.selected = None;
                                                this.open_session(sid.clone(), cx);
                                            })),
                                    )
                                }),
                        ),
                ),
            );
        }
        row
    }
}

/// "in <session>" for an automation that continues an existing session.
fn target_label(a: &Automation) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(4.))
        .min_w_0()
        .child(icon(IconName::MessageSquare, 11., theme::zinc_500()))
        .child(match &a.target_session_name {
            Some(n) => div().max_w(px(220.)).truncate().child(format!("in {n}")),
            None => div().flex().gap(px(4.)).child("in").child(div().text_color(theme::amber_400()).child("a session that no longer exists")),
        })
}
