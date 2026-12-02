//! The Overview (`components/Overview.tsx`): what happened over the last day,
//! week or month — a KPI strip with sparklines, tokens per day by provider,
//! and the sessions grouped by who has to move next.

use std::collections::HashMap;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::Deserialize;
use serde_json::json;

use super::activity::Dot;
use super::{MONTHS, ago, local_time, model_label};
use crate::api::{self, SessionInfo};
use crate::app::{CodibyApp, now_ms};
use crate::model::NavView;
use crate::theme;
use crate::ui::icon;

#[derive(Clone, Debug, Default, Deserialize)]
pub(crate) struct Series {
    #[serde(default)]
    pub total: f64,
    #[serde(default)]
    pub previous: f64,
    #[serde(default)]
    pub active: f64,
    #[serde(default)]
    pub additions: f64,
    #[serde(default)]
    pub deletions: f64,
    #[serde(default)]
    pub merged: f64,
    #[serde(default)]
    pub opened: f64,
    #[serde(default)]
    pub daily: Vec<f64>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub(crate) struct PerSession {
    #[serde(default)]
    pub branch: Option<String>,
    #[serde(default)]
    pub additions: f64,
    #[serde(default)]
    pub deletions: f64,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub(crate) struct OverviewStats {
    pub days: Vec<String>,
    #[serde(default, rename = "tokensByProvider")]
    pub tokens_by_provider: HashMap<String, Vec<f64>>,
    #[serde(default)]
    pub spend: Series,
    #[serde(default)]
    pub sessions: Series,
    #[serde(default)]
    pub lines: Option<Series>,
    #[serde(default)]
    pub prs: Option<Series>,
    #[serde(default, rename = "perSession")]
    pub per_session: HashMap<String, PerSession>,
}

pub(crate) struct OverviewState {
    pub days: u32,
    pub stats: Option<OverviewStats>,
    pub loaded: bool,
    pub now: f64,
    ticking: bool,
}

impl Default for OverviewState {
    fn default() -> Self {
        Self { days: 7, stats: None, loaded: false, now: now_ms(), ticking: false }
    }
}

const RANGES: [(u32, &str); 3] = [(1, "Today"), (7, "7 days"), (30, "30 days")];
const PROVIDERS: [(&str, &str); 3] = [("claude", "Claude"), ("codex", "Codex"), ("opencode", "OpenCode")];

fn group_digits(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn int(n: f64) -> String {
    let v = n.round();
    if v < 0. { format!("-{}", group_digits((-v) as u64)) } else { group_digits(v as u64) }
}

fn money(n: f64) -> String {
    let cents = (n * 100.).round() as i64;
    format!("${}.{:02}", group_digits((cents.abs() / 100) as u64), cents.abs() % 100)
}

fn compact(n: f64) -> String {
    if n >= 1e6 {
        let v = (n / 1e6 * 10.).round() / 10.;
        if v.fract() == 0. { format!("{}M", v as i64) } else { format!("{v}M") }
    } else if n >= 1e3 {
        format!("{}k", (n / 1e3).round() as i64)
    } else {
        format!("{}", n as i64)
    }
}

/// `Delta`: change against the previous period. More spend reads red.
fn delta(now: f64, prev: f64, pct_format: bool) -> Option<Div> {
    if prev == 0. && now == 0. {
        return None;
    }
    let (text, up) = if !pct_format {
        let d = now - prev;
        (format!("{}{}", if d >= 0. { "+" } else { "−" }, int(d.abs())), d >= 0.)
    } else if prev == 0. {
        ("new".into(), true)
    } else {
        let pct = ((now - prev) / prev * 100.).round() as i64;
        (format!("{}{}%", if pct > 0 { "+" } else { "−" }, pct.abs()), pct <= 0)
    };
    Some(delta_span(text, if up { theme::ib_ok() } else { theme::ib_err() }))
}

fn delta_span(text: impl Into<SharedString>, color: Rgba) -> Div {
    div().text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(color).child(text.into())
}

/// `Spark`: a polyline over the period, 22px tall.
fn spark(data: Vec<f64>) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let w = f32::from(bounds.size.width);
            let h = f32::from(bounds.size.height);
            let max = data.iter().cloned().fold(1., f64::max);
            let pts: Vec<(f32, f32)> = if data.len() > 1 {
                data.iter()
                    .enumerate()
                    .map(|(i, v)| ((i as f32 / (data.len() - 1) as f32) * w, (20. - (*v / max) as f32 * 18.) / 22. * h))
                    .collect()
            } else {
                vec![(0., 20. / 22. * h), (w, 20. / 22. * h)]
            };
            let mut b = PathBuilder::stroke(px(1.2));
            for (i, (x, y)) in pts.iter().enumerate() {
                let p = point(bounds.origin.x + px(*x), bounds.origin.y + px(*y));
                if i == 0 { b.move_to(p) } else { b.line_to(p) }
            }
            if let Ok(path) = b.build() {
                window.paint_path(path, theme::ov_c1());
            }
        },
    )
    .w_full()
    .h(px(22.))
    .mt(px(10.))
}

fn day_label(key: &str, i: usize, n: usize) -> String {
    if i == n - 1 {
        return "Today".into();
    }
    let mut parts = key.split('-').skip(1);
    let m: usize = parts.next().and_then(|s| s.parse().ok()).unwrap_or(1);
    let d: u32 = parts.next().and_then(|s| s.parse().ok()).unwrap_or(1);
    if n > 14 { d.to_string() } else { format!("{} {d}", MONTHS[(m.max(1) - 1).min(11)]) }
}

/// `UsageChart`: the SVG's 1000×190 box drawn at `width` px.
fn usage_chart(stats: &OverviewStats, width: f32) -> impl IntoElement {
    const W: f32 = 1000.;
    const H: f32 = 150.;
    const L: f32 = 44.;
    const TOP: f32 = 10.;
    let s = width / W;
    let n = stats.days.len().max(1);
    let series: Vec<Vec<f64>> = PROVIDERS
        .iter()
        .map(|(p, _)| stats.tokens_by_provider.get(*p).cloned().unwrap_or_else(|| vec![0.; n]))
        .collect();
    let totals: Vec<f64> = (0..n).map(|i| series.iter().map(|v| v.get(i).copied().unwrap_or(0.)).sum()).collect();
    let raw_max = totals.iter().cloned().fold(1., f64::max);
    let step = {
        let t = raw_max / 3.;
        let p = 10f64.powf(t.log10().floor());
        [1., 2., 5., 10.].iter().map(|m| m * p).find(|v| *v >= t).unwrap_or(10. * p)
    };
    let max = step * 3.;
    let slot = (W - L) / n as f32;
    let bw = (slot * 0.6).min(56.);
    let mut chart = div().relative().w(px(width)).h(px(190. * s));
    for k in 0..4 {
        let y = TOP + H - (k as f32 / 3.) * H;
        chart = chart
            .child(
                div()
                    .absolute()
                    .left(px(L * s))
                    .top(px(y * s - 0.5))
                    .w(px((W - L) * s))
                    .h(px(1.))
                    .bg(if k > 0 { theme::ov_grid() } else { theme::border() }),
            )
            .child(
                div()
                    .absolute()
                    .left(px(0.))
                    .w(px((L - 10.) * s))
                    .top(px((y + 4.) * s - 11. * s))
                    .flex()
                    .justify_end()
                    .font_family(theme::FONT_MONO)
                    .text_size(px(11. * s))
                    .line_height(px(13. * s))
                    .text_color(theme::ov_faint())
                    .child(if k > 0 { compact(step * k as f64) } else { "0".into() }),
            );
    }
    for (i, key) in stats.days.iter().enumerate() {
        let x = L + i as f32 * slot + (slot - bw) / 2.;
        let mut y = TOP + H;
        let today = i == n - 1;
        for (j, ser) in series.iter().enumerate() {
            let h = (ser.get(i).copied().unwrap_or(0.) / max) as f32 * H;
            if h <= 0. {
                continue;
            }
            y -= h;
            let gap = if j > 0 { 1. } else { 0. };
            let color = match (today, j) {
                (true, 0) => theme::ov_t1(),
                (true, 1) => theme::ov_t2(),
                (true, _) => theme::ov_t3(),
                (false, 0) => theme::ov_c1(),
                (false, 1) => theme::ov_c2(),
                (false, _) => theme::ov_c3(),
            };
            chart = chart.child(
                div()
                    .absolute()
                    .left(px(x * s))
                    .top(px((y + gap) * s))
                    .w(px(bw * s))
                    .h(px((h - gap).max(0.) * s))
                    .rounded(px(2. * s))
                    .bg(color),
            );
        }
        if n <= 14 || i % 2 == n % 2 || today {
            chart = chart.child(
                div()
                    .absolute()
                    .left(px((x + bw / 2. - 40.) * s))
                    .w(px(80. * s))
                    .top(px(182. * s - 11.5 * s))
                    .flex()
                    .justify_center()
                    .text_size(px(11.5 * s))
                    .line_height(px(14. * s))
                    .text_color(if today { theme::zinc_100() } else { theme::zinc_600() })
                    .child(day_label(key, i, n)),
            );
        }
    }
    chart
}

impl CodibyApp {
    /// Sessions in scope (all projects): the sidebar's open sessions.
    fn overview_sessions(&self) -> Vec<&SessionInfo> {
        self.open_sessions().collect()
    }

    pub(crate) fn overview_load(&mut self, cx: &mut Context<Self>) {
        let mut ids: Vec<String> = self.overview_sessions().iter().map(|s| s.id.clone()).collect();
        ids.sort();
        let days = self.overview.days;
        let port = api::server_port();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { api::send_json(port, "POST", "/stats/overview", &json!({"sessionIds": ids, "days": days})) })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.overview.days != days {
                    return;
                }
                this.overview.stats = res.ok().and_then(|v| serde_json::from_value(v).ok());
                this.overview.loaded = true;
                this.overview.now = now_ms();
                cx.notify();
            });
        })
        .detach();
        if !self.overview.ticking {
            self.overview.ticking = true;
            cx.spawn(async move |this, cx| loop {
                cx.background_executor().timer(Duration::from_secs(60)).await;
                let alive = this.update(cx, |this, cx| {
                    if this.nav == NavView::Overview {
                        this.overview_load(cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            })
            .detach();
        }
    }

    pub(crate) fn render_overview(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let stats = self.overview.stats.as_ref();
        let now = now_ms();
        let t = local_time((now / 1000.) as i64);
        const WD: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
        let date_line = format!("{}, {} {} · All projects", WD[t.wday.clamp(0, 6) as usize], MONTHS[t.month.clamp(0, 11) as usize], t.mday);

        // The pane's width decides the chart's (the SVG scales with it).
        let pane = f32::from(window.viewport_size().width) - 208. - 2. - 8. - 2.;
        let content = (pane.min(1080.) - 80.).max(300.);
        let chart_w = content - 2. - 32.;

        let mut seg = div().ml_auto().flex().p(px(2.)).rounded(px(7.)).bg(theme::surface_light());
        for (d, label) in RANGES {
            let on = self.overview.days == d;
            seg = seg.child(
                div()
                    .id(SharedString::from(format!("ov-range-{d}")))
                    .px(px(10.))
                    .py(px(4.))
                    .rounded(px(5.))
                    .text_size(px(12.5))
                    .text_color(if on { theme::zinc_100() } else { theme::zinc_600() })
                    .when(on, |b| {
                        b.bg(theme::surface()).shadow(vec![BoxShadow {
                            color: theme::border().into(),
                            offset: point(px(0.), px(0.)),
                            blur_radius: px(0.),
                            spread_radius: px(1.),
                            inset: false,
                        }])
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.overview.days = d;
                        this.overview_load(cx);
                        cx.notify();
                    }))
                    .child(label),
            );
        }
        let head = div()
            .flex()
            .items_end()
            .gap(px(16.))
            .mb(px(28.))
            .child(
                div()
                    .child(div().text_size(px(22.)).font_weight(FontWeight::SEMIBOLD).child("Overview"))
                    .child(div().mt(px(4.)).text_color(theme::zinc_600()).child(date_line)),
            )
            .child(seg);

        let kpi = |label: &'static str, value: String, extra: Option<Div>, data: Vec<f64>, first: bool| {
            div()
                .flex_1()
                .min_w_0()
                .px(px(16.))
                .py(px(14.))
                .when(!first, |d| d.border_l_1().border_color(theme::border()))
                .child(div().text_size(px(12.)).text_color(theme::zinc_600()).child(label))
                .child(
                    div()
                        .mt(px(4.))
                        .flex()
                        .items_baseline()
                        .gap(px(8.))
                        .whitespace_nowrap()
                        .child(div().text_size(px(22.)).font_weight(FontWeight::SEMIBOLD).child(value))
                        .children(extra),
                )
                .child(spark(data))
        };
        let dash = || "—".to_string();
        let kpis = div()
            .flex()
            .border_1()
            .border_color(theme::border())
            .rounded(px(10.))
            .mb(px(20.))
            .child(kpi(
                "Sessions",
                stats.map(|s| int(s.sessions.active)).unwrap_or_else(dash),
                stats.and_then(|s| delta(s.sessions.active, s.sessions.previous, false)),
                stats.map(|s| s.sessions.daily.clone()).unwrap_or_default(),
                true,
            ))
            .child(kpi(
                "Spend",
                stats.map(|s| money(s.spend.total)).unwrap_or_else(dash),
                stats.and_then(|s| delta(s.spend.total, s.spend.previous, true)),
                stats.map(|s| s.spend.daily.clone()).unwrap_or_default(),
                false,
            ))
            .child(kpi(
                "Lines changed",
                stats.and_then(|s| s.lines.as_ref()).map(|l| format!("+{}", int(l.additions))).unwrap_or_else(dash),
                stats.and_then(|s| s.lines.as_ref()).map(|l| delta_span(format!("−{}", int(l.deletions)), theme::zinc_600())),
                stats.and_then(|s| s.lines.as_ref()).map(|l| l.daily.clone()).unwrap_or_default(),
                false,
            ))
            .child(kpi(
                "PRs merged",
                stats.and_then(|s| s.prs.as_ref()).map(|p| int(p.merged)).unwrap_or_else(dash),
                stats.and_then(|s| s.prs.as_ref()).map(|p| delta_span(format!("of {} opened", int(p.opened)), theme::zinc_600())),
                stats.and_then(|s| s.prs.as_ref()).map(|p| p.daily.clone()).unwrap_or_default(),
                false,
            ));

        let panel = |title: &'static str, count: String, right: Div, body: AnyElement| {
            div()
                .border_1()
                .border_color(theme::border())
                .rounded(px(10.))
                .mb(px(20.))
                .overflow_hidden()
                .child(
                    div()
                        .h(px(44.))
                        .px(px(16.))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .border_b_1()
                        .border_color(theme::border())
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                        .child(div().text_color(theme::ov_faint()).child(count))
                        .child(right.ml_auto().flex().gap(px(14.)).items_center().text_size(px(12.)).text_color(theme::zinc_600())),
                )
                .child(body)
        };

        let mut legend = div();
        for (j, (_, label)) in PROVIDERS.iter().enumerate() {
            let c = [theme::ov_c1(), theme::ov_c2(), theme::ov_c3()][j];
            legend = legend.child(div().flex().items_center().gap(px(6.)).child(div().size(px(8.)).rounded(px(2.)).bg(c)).child(*label));
        }
        let usage_body = div().pt(px(12.)).px(px(16.)).pb(px(8.)).child(match stats {
            Some(s) => usage_chart(s, chart_w).into_any_element(),
            None => div()
                .h(px(160.))
                .flex()
                .items_center()
                .justify_center()
                .text_color(theme::zinc_600())
                .child(if self.overview.loaded { "Usage needs a newer bridge — restart the server to load it." } else { "Loading…" })
                .into_any_element(),
        });
        let usage = panel("Usage", "tokens per day".into(), legend, usage_body.into_any_element());

        // Who has to move next.
        let mut waiting = Vec::new();
        let mut running = Vec::new();
        let mut done = Vec::new();
        for s in self.overview_sessions() {
            let st = self.dot_state(s);
            if matches!(st, Dot::Working | Dot::Starting) {
                running.push(s);
            } else if matches!(st, Dot::Waiting | Dot::Error) || self.activity.awaiting.contains(&s.id) {
                waiting.push(s);
            } else {
                done.push(s);
            }
        }
        let recent = |s: &SessionInfo| if s.last_sent_at > 0. { s.last_sent_at } else { s.updated_at };
        for g in [&mut waiting, &mut running, &mut done] {
            g.sort_by(|a, b| recent(b).total_cmp(&recent(a)));
        }
        done.truncate(8);
        let groups: Vec<(&str, Vec<&SessionInfo>)> =
            [("Waiting on you", waiting), ("Running", running), ("Done", done)].into_iter().filter(|(_, r)| !r.is_empty()).collect();
        let shown: usize = groups.iter().map(|(_, r)| r.len()).sum();

        const COLS: [f32; 4] = [134., 129., 165., 120.];
        let cell = |w: Option<f32>| {
            let d = div().px(px(16.)).flex().items_center().whitespace_nowrap().overflow_hidden();
            match w {
                Some(w) => d.w(px(w)).flex_none(),
                None => d.flex_1().min_w_0(),
            }
        };
        let mut table = div().flex().flex_col().child(
            div()
                .flex()
                .border_b_1()
                .border_color(theme::border())
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::zinc_600())
                .child(cell(None).py(px(8.)).child("Title"))
                .child(cell(Some(COLS[0])).py(px(8.)).child("Branch"))
                .child(cell(Some(COLS[1])).py(px(8.)).child("Model"))
                .child(cell(Some(COLS[2])).py(px(8.)).child("Changes"))
                .child(cell(Some(COLS[3])).py(px(8.)).justify_end().child("Updated")),
        );
        let grp_row = |text: String| {
            div().h(px(30.)).px(px(16.)).flex().items_center().bg(theme::ov_grp()).border_b_1().border_color(theme::border()).text_size(px(12.)).text_color(theme::zinc_600()).child(text)
        };
        if groups.is_empty() {
            table = table.child(grp_row("No sessions in this project yet".into()));
        }
        let ticket_re = regex::Regex::new(r"\b([A-Z]{2,6}-[A-Z]?\d+)\b").unwrap();
        let total_rows = shown;
        let mut drawn = 0;
        for (label, rows) in &groups {
            table = table.child(grp_row(format!("{label} · {}", rows.len())));
            for s in rows {
                drawn += 1;
                let ps = stats.and_then(|st| st.per_session.get(&s.id));
                let ticket = ticket_re.captures(&s.name).map(|c| c[1].to_owned());
                let title = match &ticket {
                    Some(t) => s.name.replacen(t.as_str(), "", 1).trim().to_owned(),
                    None => s.name.clone(),
                };
                let id = s.id.clone();
                let last = drawn == total_rows;
                let changes: AnyElement = match ps.filter(|p| p.additions > 0. || p.deletions > 0.) {
                    Some(p) => div()
                        .flex()
                        .font_family(theme::FONT_MONO)
                        .text_size(px(12.))
                        .child(div().text_color(theme::ib_ok()).child(format!("+{}", int(p.additions))))
                        .child(div().ml(px(6.)).text_color(theme::ib_err()).child(format!("−{}", int(p.deletions))))
                        .into_any_element(),
                    None => div().text_color(theme::zinc_600()).child("—").into_any_element(),
                };
                table = table.child(
                    div()
                        .id(SharedString::from(format!("ov-row-{}", s.id)))
                        .h(px(40.))
                        .flex()
                        .when(!last, |d| d.border_b_1().border_color(theme::border()))
                        .hover(|st| st.bg(theme::surface_light()))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| this.open_session(id.clone(), cx)))
                        .child(
                            cell(None).gap(px(8.)).font_weight(FontWeight::MEDIUM).child(session_dot(self.dot_state(s))).child(
                                div().max_w(px(380.)).min_w_0().truncate().child(title),
                            )
                            .when_some(ticket, |d, t| d.child(div().font_family(theme::FONT_MONO).text_size(px(11.5)).font_weight(FontWeight::NORMAL).text_color(theme::zinc_600()).child(t)))
                            .when(self.activity.permission.contains(&s.id), |d| {
                                d.child(
                                    div()
                                        .h(px(20.))
                                        .px(px(7.))
                                        .rounded(px(5.))
                                        .border_1()
                                        .border_color(theme::ov_warn_bd())
                                        .bg(theme::ov_warn_bg())
                                        .flex()
                                        .items_center()
                                        .text_size(px(11.5))
                                        .font_weight(FontWeight::NORMAL)
                                        .text_color(theme::ib_warn())
                                        .child("Needs approval"),
                                )
                            }),
                        )
                        .child(
                            cell(Some(COLS[0]))
                                .font_family(theme::FONT_MONO)
                                .text_size(px(12.))
                                .text_color(theme::zinc_400())
                                .child(ps.and_then(|p| p.branch.clone()).unwrap_or_default()),
                        )
                        .child(cell(Some(COLS[1])).text_color(theme::zinc_400()).child(model_label(
                            s.model.as_deref().filter(|m| !m.is_empty()).or(s.provider_default_model.as_deref()),
                        )))
                        .child(cell(Some(COLS[2])).child(changes))
                        .child(
                            cell(Some(COLS[3]))
                                .justify_end()
                                .text_color(theme::zinc_600())
                                .child(ago(if s.last_sent_at > 0. { s.last_sent_at } else { s.updated_at }, self.overview.now.max(now - 60_000.))),
                        ),
                );
            }
        }
        let sessions = panel(
            "Sessions",
            shown.to_string(),
            div().child("Group by status").child(icon(IconName::SlidersHorizontal, 15., theme::zinc_600())),
            table.into_any_element(),
        );

        div().id("overview").size_full().overflow_y_scroll().text_size(px(13.)).line_height(relative(1.5)).text_color(theme::zinc_100()).child(
            div()
                .w_full()
                .max_w(px(1080.))
                .mx_auto()
                .pt(px(36.))
                .px(px(40.))
                .pb(px(48.))
                .child(head)
                .child(kpis)
                .child(usage)
                .child(sessions)
                .when(stats.and_then(|s| s.prs.as_ref()).is_some_and(|p| p.opened > 0.), |d| {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .mt(px(-6.))
                            .mx(px(2.))
                            .text_size(px(12.))
                            .text_color(theme::ov_faint())
                            .child(icon(IconName::GitPullRequest, 13., theme::ov_faint()))
                            .child("PRs and lines count your own work in the repos these sessions run in."),
                    )
                }),
        )
    }
}

/// `SessionDot`: a 6px dot in a 14px box; colour carries the state.
pub(crate) fn session_dot(st: Dot) -> impl IntoElement {
    let dot = div().size(px(6.)).rounded_full();
    let dot = match st {
        Dot::Working | Dot::Starting | Dot::Done => dot.bg(theme::dot_run()),
        Dot::Waiting => dot.bg(theme::dot_wait()),
        Dot::Error => dot.bg(theme::dot_err()),
        Dot::Idle => dot.bg(theme::dot_idle()),
        Dot::Off => dot.border_1().border_color(theme::dot_idle()),
    };
    div().size(px(14.)).flex_none().flex().items_center().justify_center().child(dot)
}
