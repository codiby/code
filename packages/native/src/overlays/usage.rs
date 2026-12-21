//! Usage popover (`UsagePopover.tsx`): plan limits per signed-in provider
//! from `/providers/usage`, polled every 5 minutes for the sidebar meter and
//! refreshed (bypassing the bridge's cache) whenever the panel opens.

use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::Value;

use super::tokens;
use crate::api;
use crate::app::{CodibyApp, now_ms};
use crate::theme;
use crate::ui::{icon, nav_chip};

const POLL: Duration = Duration::from_secs(5 * 60);

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Window {
    pub id: String,
    pub kind: String,
    pub label: Option<String>,
    pub scope: Option<String>,
    pub percent: f64,
    pub severity: String,
    pub resets_at: Option<String>,
    pub window_minutes: Option<f64>,
    pub is_active: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Provider {
    pub provider: String,
    pub status: String,
    pub error: Option<String>,
    pub plan: Option<String>,
    pub email: Option<String>,
    pub windows: Vec<Window>,
    pub breakdown: Vec<(String, String, f64)>,
    pub credits: Option<Value>,
}

#[derive(Default)]
pub(crate) struct UsageState {
    pub open: bool,
    pub loading: bool,
    pub error: Option<String>,
    pub fetched_at: Option<String>,
    pub providers: Vec<Provider>,
    pub started: bool,
}

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k).and_then(Value::as_str).map(str::to_owned)
}

/// The snapshot without `logged_out` providers, as the popover lists them.
pub(crate) fn parse(v: &Value) -> (Option<String>, Vec<Provider>) {
    let providers = v["providers"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter(|p| p["status"] != "logged_out")
                .map(|p| Provider {
                    provider: s(p, "provider").unwrap_or_default(),
                    status: s(p, "status").unwrap_or_default(),
                    error: s(p, "error"),
                    plan: s(&p["account"], "plan"),
                    email: s(&p["account"], "email"),
                    windows: p["windows"]
                        .as_array()
                        .map(|w| {
                            w.iter()
                                .map(|w| Window {
                                    id: s(w, "id").unwrap_or_default(),
                                    kind: s(w, "kind").unwrap_or_default(),
                                    label: s(w, "label"),
                                    scope: s(w, "scope"),
                                    percent: w["percent"].as_f64().unwrap_or(0.0),
                                    severity: s(w, "severity").unwrap_or_else(|| "normal".into()),
                                    resets_at: s(w, "resetsAt"),
                                    window_minutes: w["windowMinutes"].as_f64(),
                                    is_active: w["isActive"] == true,
                                })
                                .collect()
                        })
                        .unwrap_or_default(),
                    breakdown: p["breakdown"]
                        .as_array()
                        .map(|b| {
                            b.iter()
                                .map(|r| (s(r, "key").unwrap_or_default(), s(r, "label").unwrap_or_default(), r["percent"].as_f64().unwrap_or(0.0)))
                                .collect()
                        })
                        .unwrap_or_default(),
                    credits: p.get("credits").filter(|c| c.is_object()).cloned(),
                })
                .collect()
        })
        .unwrap_or_default();
    (s(v, "fetchedAt"), providers)
}

/// The highest percentage in play: the number on the sidebar button.
pub(crate) fn headline(providers: &[Provider]) -> Option<&Window> {
    providers.iter().flat_map(|p| &p.windows).fold(None, |worst: Option<&Window>, w| match worst {
        Some(b) if b.percent >= w.percent => Some(b),
        _ => Some(w),
    })
}

fn severity_text(sev: &str) -> Rgba {
    match sev {
        "warning" => theme::amber_400(),
        "critical" => theme::red_400(),
        _ => theme::zinc_300(),
    }
}

/// `SEVERITY_BAR` gradients as (from, to).
fn severity_bar(sev: &str) -> (Rgba, Rgba) {
    match sev {
        "warning" => (theme::amber_500(), theme::amber_300()),
        "critical" => (rgb(0xe7000b), theme::red_400()),
        _ => (theme::indigo_500(), tokens::violet_400()),
    }
}

fn bar(percent: f64, sev: &str, w: f32, h: f32) -> Div {
    let (from, to) = severity_bar(sev);
    let frac = (percent / 100.0).clamp(0.0, 1.0) as f32;
    div().w(px(w)).h(px(h)).flex_none().rounded_full().bg(theme::zinc_700()).overflow_hidden().child(
        div().h_full().w(px(w * frac)).rounded_full().bg(linear_gradient(
            90.,
            linear_color_stop(from, 0.),
            linear_color_stop(to, 1.),
        )),
    )
}

pub(crate) fn window_label(w: &Window) -> String {
    match w.kind.as_str() {
        "session" => "Session".into(),
        "weekly" => "Weekly".into(),
        _ => w.label.clone().unwrap_or_else(|| "Limit".into()),
    }
}

/// Scope wins over window length — "· Fable" says more than "· 7 d".
pub(crate) fn window_detail(w: &Window) -> Option<String> {
    if let Some(sc) = &w.scope {
        return Some(sc.clone());
    }
    if let Some(m) = w.window_minutes {
        let m = m as i64;
        return Some(if m % 10080 == 0 {
            format!("{} wk", m / 10080)
        } else if m % 1440 == 0 {
            format!("{} d", m / 1440)
        } else if m % 60 == 0 {
            format!("{} h", m / 60)
        } else {
            format!("{m} min")
        });
    }
    (w.kind == "weekly").then(|| "all models".into())
}

fn parse_iso(iso: &str) -> Option<chrono::DateTime<chrono::Local>> {
    chrono::DateTime::parse_from_rfc3339(iso).ok().map(|d| d.with_timezone(&chrono::Local))
}

pub(crate) fn reset_in(iso: Option<&str>, now_ms: f64) -> String {
    let Some(iso) = iso else { return "no reset".into() };
    let Some(d) = parse_iso(iso) else { return String::new() };
    let ms = d.timestamp_millis() as f64 - now_ms;
    if ms <= 0.0 {
        return "resetting…".into();
    }
    let minutes = (ms / 60_000.0).floor() as i64;
    let (days, hours) = (minutes / 1440, (minutes % 1440) / 60);
    if days > 0 {
        format!("resets in {days} d {hours} h")
    } else if hours > 0 {
        format!("resets in {hours} h {} m", minutes % 60)
    } else {
        format!("resets in {minutes} m")
    }
}

fn reset_at(iso: Option<&str>) -> String {
    let Some(d) = iso.and_then(parse_iso) else { return String::new() };
    if d.date_naive() == chrono::Local::now().date_naive() {
        d.format("%-I:%M %p").to_string()
    } else {
        d.format("%a %-I:%M %p").to_string()
    }
}

fn fetched_ago(iso: &str, now_ms: f64) -> String {
    let Some(d) = parse_iso(iso) else { return "—".into() };
    let secs = ((now_ms - d.timestamp_millis() as f64) / 1000.0).round().max(0.0) as i64;
    if secs < 60 {
        return format!("Updated {secs} s ago");
    }
    let m = (secs as f64 / 60.0).round() as i64;
    if m < 60 { format!("Updated {m} min ago") } else { format!("Updated {} h ago", (m as f64 / 60.0).round()) }
}

fn credits_text(c: &Value) -> Option<String> {
    let cur = c["currency"].as_str().unwrap_or("USD");
    let sym = if cur == "USD" { "$".to_string() } else { format!("{cur} ") };
    let money = |minor: f64| format!("{sym}{:.2}", minor / 100.0);
    match (c["usedMinor"].as_f64(), c["limitMinor"].as_f64()) {
        (Some(u), Some(l)) => Some(format!("{} / {}", money(u), money(l))),
        (None, Some(l)) => Some(money(l)),
        (Some(u), None) => Some(money(u)),
        _ => None,
    }
}

impl CodibyApp {
    /// First fetch plus the 5-minute poll; started once per process.
    pub(crate) fn usage_start(&mut self, cx: &mut Context<Self>) {
        if self.overlays.usage.started {
            return;
        }
        self.overlays.usage.started = true;
        cx.spawn(async move |this, cx| loop {
            if this.update(cx, |this, cx| this.usage_load(false, cx)).is_err() {
                break;
            }
            cx.background_executor().timer(POLL).await;
        })
        .detach();
    }

    pub(crate) fn usage_load(&mut self, refresh: bool, cx: &mut Context<Self>) {
        self.overlays.usage.loading = true;
        let port = api::server_port();
        cx.spawn(async move |this, cx| {
            let path = if refresh { "/providers/usage?refresh=1" } else { "/providers/usage" };
            let res = cx.background_executor().spawn(async move { api::get_json(port, path) }).await;
            let _ = this.update(cx, |this, cx| {
                let u = &mut this.overlays.usage;
                u.loading = false;
                match res {
                    Ok(v) => {
                        (u.fetched_at, u.providers) = parse(&v);
                        u.error = None;
                    }
                    Err(e) => u.error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The sidebar's Usage row with the live meter.
    pub(crate) fn render_usage_chip(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let open = self.overlays.usage.open;
        let head = headline(&self.overlays.usage.providers).cloned();
        nav_chip("usage", IconName::Gauge, "Usage", open)
            .on_click(cx.listener(|this, _, _, cx| {
                let u = &mut this.overlays.usage;
                u.open = !u.open;
                if u.open {
                    this.usage_load(true, cx);
                }
                cx.notify();
            }))
            .when_some(head, |d, w| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(bar(w.percent, &w.severity, 26., 3.))
                        .child(
                            div()
                                .w(px(26.))
                                .flex()
                                .justify_end()
                                .font_family(theme::FONT_MONO)
                                .text_size(px(10.))
                                .text_color(if w.severity == "normal" { theme::zinc_500() } else { severity_text(&w.severity) })
                                .child(format!("{}%", w.percent.round() as i64)),
                        ),
                )
            })
    }

    pub(crate) fn render_usage_popover(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let u = &self.overlays.usage;
        if !u.open {
            return None;
        }
        let now = now_ms();
        let mut body = div().id("usage-body").max_h(px(452.)).overflow_y_scroll().flex().flex_col();
        if u.providers.is_empty() {
            body = body.child(match &u.error {
                Some(e) => div()
                    .px(px(14.))
                    .py(px(12.))
                    .flex()
                    .gap(px(8.))
                    .text_size(px(11.))
                    .text_color(theme::alpha(theme::amber_400(), 0.9))
                    .child(icon(IconName::TriangleAlert, 13., theme::amber_400()))
                    .child(format!("Couldn't read usage: {e}")),
                None => div()
                    .px(px(14.))
                    .py(px(16.))
                    .text_size(px(11.))
                    .text_color(theme::zinc_600())
                    .child(if u.loading { "Loading…" } else { "No provider is signed in." }),
            });
        }
        let n = u.providers.len();
        for (i, p) in u.providers.iter().enumerate() {
            body = body.child(provider_section(p, now, i + 1 == n));
        }
        let panel = div()
            .id("usage-popover")
            .occlude()
            .absolute()
            .left(px(218.))
            .bottom(px(57.))
            .w(px(344.))
            .bg(theme::surface())
            .border_1()
            .border_color(theme::border_light())
            .rounded(px(12.))
            .overflow_hidden()
            .shadow(vec![BoxShadow {
                color: hsla(0., 0., 0., 0.5),
                offset: point(px(0.), px(25.)),
                blur_radius: px(50.),
                spread_radius: px(-12.),
                inset: false,
            }])
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .px(px(14.))
                    .py(px(10.))
                    .flex()
                    .items_start()
                    .justify_between()
                    .border_b_1()
                    .border_color(theme::border())
                    .child(
                        div()
                            .child(div().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::zinc_100()).child("Usage"))
                            .child(div().mt(px(1.)).text_size(px(10.)).text_color(theme::zinc_600()).child("Your plan limits, by provider")),
                    )
                    .child(
                        div()
                            .id("usage-close")
                            .size(px(22.))
                            .rounded(px(5.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_color(theme::zinc_600())
                            .hover(|s| s.bg(theme::surface_light()).text_color(theme::zinc_300()))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.overlays.usage.open = false;
                                cx.notify();
                            }))
                            .child(Icon::new(IconName::X).size(px(12.))),
                    ),
            )
            .child(body)
            .child(
                div()
                    .px(px(14.))
                    .py(px(8.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .border_t_1()
                    .border_color(theme::border())
                    .child(
                        div()
                            .text_size(px(10.))
                            .text_color(theme::zinc_600())
                            .child(u.fetched_at.as_deref().map(|f| fetched_ago(f, now)).unwrap_or_else(|| "—".into())),
                    )
                    .child(
                        div()
                            .id("usage-refresh")
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .px(px(6.))
                            .py(px(3.))
                            .rounded(px(5.))
                            .text_size(px(10.))
                            .text_color(theme::zinc_500())
                            .when(u.loading, |d| d.opacity(0.5))
                            .hover(|s| s.bg(theme::surface_light()).text_color(theme::zinc_300()))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                if !this.overlays.usage.loading {
                                    this.usage_load(true, cx);
                                }
                                cx.notify();
                            }))
                            .child(Icon::new(IconName::RefreshCw).size(px(11.)))
                            .child("Refresh"),
                    ),
            );
        Some(
            div()
                .id("usage-scrim")
                .absolute()
                .inset_0()
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    this.overlays.usage.open = false;
                    cx.notify();
                }))
                .child(panel)
                .into_any_element(),
        )
    }
}

fn provider_section(p: &Provider, now: f64, last: bool) -> Div {
    let (label, mark_bg, mark_fg, mark_glyph) = match p.provider.as_str() {
        "claude" => ("Claude", tokens::claude_mark(), rgb(0x1b0f09), "✳"),
        "codex" => ("Codex", theme::zinc_200(), rgb(0x18181b), "◎"),
        "antigravity" => ("Antigravity", crate::new_session::provider_color("antigravity"), rgb(0x1b0f2e), "✦"),
        other => (other, theme::zinc_200(), rgb(0x18181b), "◎"),
    };
    let mut sec = div()
        .px(px(14.))
        .py(px(12.))
        .when(!last, |d| d.border_b_1().border_color(theme::border()))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .mb(px(10.))
                .child(
                    div()
                        .size(px(18.))
                        .flex_none()
                        .rounded(px(5.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(10.))
                        .font_weight(FontWeight::BOLD)
                        .bg(mark_bg)
                        .text_color(mark_fg)
                        .child(mark_glyph),
                )
                .child(div().text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::zinc_100()).child(label.to_owned()))
                .when_some(p.plan.clone(), |d, plan| {
                    d.child(
                        div()
                            .px(px(6.))
                            .rounded_full()
                            .border_1()
                            .border_color(theme::border_light())
                            .text_size(px(10.))
                            .text_color(theme::zinc_500())
                            .child(plan),
                    )
                })
                .when_some(p.email.clone(), |d, email| {
                    d.child(div().ml_auto().max_w(px(132.)).truncate().text_size(px(10.)).text_color(theme::zinc_600()).child(email))
                }),
        );
    if p.status == "error" {
        sec = sec.child(
            div()
                .flex()
                .items_start()
                .gap(px(8.))
                .text_size(px(11.))
                .text_color(theme::alpha(theme::amber_400(), 0.9))
                .child(icon(IconName::TriangleAlert, 13., theme::amber_400()))
                .child(p.error.clone().unwrap_or_else(|| "Couldn't read usage".into())),
        );
    } else if p.windows.is_empty() {
        sec = sec.child(div().text_size(px(11.)).text_color(theme::zinc_600()).child("No limits reported."));
    } else {
        let n = p.windows.len();
        for (i, w) in p.windows.iter().enumerate() {
            sec = sec.child(meter(w, now, i + 1 == n));
        }
    }
    if !p.breakdown.is_empty() {
        let mut b = div().mt(px(10.)).pt(px(8.)).border_t_1().border_dashed().border_color(theme::border()).child(
            div().text_size(px(10.)).text_color(theme::zinc_600()).mb(px(6.)).child("WEEK BY SURFACE"),
        );
        for (_, label, pct) in &p.breakdown {
            b = b.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .mb(px(4.))
                    .text_size(px(11.))
                    .text_color(theme::zinc_400())
                    .child(div().size(px(6.)).rounded(px(2.)).bg(if *pct > 0.0 { tokens::violet_400() } else { theme::zinc_700() }))
                    .child(label.clone())
                    .child(div().ml_auto().font_family(theme::FONT_MONO).text_size(px(10.)).text_color(theme::zinc_500()).child(format!("{}%", pct.round() as i64))),
            );
        }
        sec = sec.child(b);
    }
    if let Some(c) = &p.credits {
        let enabled = c["enabled"] == true;
        sec = sec.child(
            div()
                .flex()
                .items_center()
                .gap(px(7.))
                .mt(px(10.))
                .px(px(10.))
                .py(px(7.))
                .rounded(px(6.))
                .bg(theme::surface_light())
                .text_size(px(11.))
                .text_color(theme::zinc_500())
                .child(icon(IconName::CreditCard, 12., theme::zinc_500()))
                .child(div().when(enabled, |d| d.text_color(theme::zinc_400())).child(c["label"].as_str().unwrap_or("").to_owned()))
                .when_some(credits_text(c), |d, t| {
                    d.child(div().ml_auto().font_family(theme::FONT_MONO).font_weight(FontWeight::SEMIBOLD).text_color(theme::zinc_300()).child(t))
                }),
        );
    }
    sec
}

fn meter(w: &Window, now: f64, last: bool) -> Div {
    let reached = w.percent >= 100.0;
    let left = format!(
        "{}{}",
        if reached { "limit reached".to_string() } else { reset_in(w.resets_at.as_deref(), now) },
        if w.is_active { " · active now" } else { "" }
    );
    div()
        .when(!last, |d| d.mb(px(10.)))
        .child(
            div()
                .flex()
                .items_baseline()
                .gap(px(6.))
                .mb(px(4.))
                .child(div().text_size(px(11.)).font_weight(FontWeight::MEDIUM).text_color(theme::zinc_400()).child(window_label(w)))
                .when_some(window_detail(w), |d, det| d.child(div().text_size(px(10.)).text_color(theme::zinc_600()).child(format!("· {det}"))))
                .child(
                    div()
                        .ml_auto()
                        .font_family(theme::FONT_MONO)
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(severity_text(&w.severity))
                        .child(format!("{}%", w.percent.round() as i64)),
                ),
        )
        .child(div().w_full().child(bar(w.percent, &w.severity, 314., 5.)))
        .child(
            div()
                .flex()
                .justify_between()
                .mt(px(4.))
                .text_size(px(10.))
                .text_color(theme::zinc_600())
                .child(div().when(reached, |d| d.text_color(theme::red_400())).child(left))
                .child(reset_at(w.resets_at.as_deref())),
        )
}

#[cfg(test)]
mod tests {
    use super::{headline, parse, reset_in, window_detail, window_label};
    use serde_json::json;

    #[test]
    fn parse_drops_logged_out_and_finds_headline() {
        let v = json!({"fetchedAt": "2026-12-02T05:39:48.719Z", "providers": [
            {"provider": "claude", "status": "error", "windows": [], "error": "HTTP 429"},
            {"provider": "gemini", "status": "logged_out", "windows": []},
            {"provider": "codex", "status": "ok", "account": {"plan": "Pro"}, "windows": [
                {"id": "primary", "kind": "weekly", "percent": 12, "severity": "normal", "windowMinutes": 10080},
                {"id": "s", "kind": "session", "percent": 40, "severity": "warning"}
            ]}
        ]});
        let (at, p) = parse(&v);
        assert_eq!(at.as_deref(), Some("2026-12-02T05:39:48.719Z"));
        assert_eq!(p.len(), 2);
        assert_eq!(p[1].plan.as_deref(), Some("Pro"));
        let h = headline(&p).unwrap();
        assert_eq!(h.id, "s");
        assert_eq!(window_detail(&p[1].windows[0]).as_deref(), Some("1 wk"));
        assert_eq!(window_label(&p[1].windows[1]), "Session");
    }

    #[test]
    fn reset_in_formats() {
        let now = 1_000_000_000_000.0;
        let iso = chrono::DateTime::from_timestamp_millis(now as i64 + (26 * 60 + 5) * 60_000).unwrap().to_rfc3339();
        assert_eq!(reset_in(Some(&iso), now), "resets in 1 d 2 h");
        assert_eq!(reset_in(None, now), "no reset");
    }
}
