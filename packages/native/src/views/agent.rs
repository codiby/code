//! Agent (`components/agent/AgentView.tsx`): the always-on personal agent on
//! this host. The header and tab strip are ported, and the Overview tab
//! (`OverviewSection.tsx`): on/off, the agent's chat, channel health and the
//! latest channel traffic. The other nine tabs are not ported yet.
//!
//! `/agent/messages` is owner-only: the request carries the bridge token from
//! `~/.codiby/ui-mobile-token`, the same credential the phone app uses.

use std::cell::Cell;

use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::Deserialize;
use serde_json::Value;

use crate::api;
use crate::app::{CodibyApp, now_ms};
use crate::model::NavView;
use crate::theme::{self, alpha};
use crate::ui::icon;
use crate::views::automations::{pill, reload_button, stat, toggle, view_header};

const TABS: [&str; 10] = ["Overview", "Activity", "Channels", "Rules", "Memory", "Persona", "Heartbeat", "Connections", "Devices", "Browser"];

#[derive(Clone, Debug, Default, Deserialize)]
pub(crate) struct Persona {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub emoji: String,
    #[serde(default)]
    pub timezone: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AgentSession {
    pub id: String,
    #[serde(default)]
    pub runtime_status: String,
    #[serde(default)]
    pub is_streaming: bool,
    #[serde(default)]
    pub pending_approval: Option<Value>,
    #[serde(default)]
    pub message_count: u64,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ChannelStatus {
    #[serde(default)]
    pub connected: bool,
    #[serde(default)]
    pub detail: Option<String>,
    #[serde(default)]
    pub last_error: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Channel {
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub status: ChannelStatus,
    #[serde(default)]
    pub owner_paired: bool,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct AgentStatus {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub persona: Persona,
    #[serde(default)]
    pub session: Option<AgentSession>,
    #[serde(default)]
    pub channels: Vec<Channel>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TrafficMessage {
    #[serde(default)]
    pub direction: String,
    #[serde(default)]
    pub trusted: bool,
    #[serde(default)]
    pub handled_at: Option<f64>,
    #[serde(default)]
    pub channel_type: String,
    #[serde(default)]
    pub peer: String,
    #[serde(default)]
    pub peer_name: Option<String>,
    #[serde(default)]
    pub created_at: f64,
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Default)]
pub(crate) struct AgentState {
    tab: usize,
    status: Option<AgentStatus>,
    status_error: Option<String>,
    traffic: Option<Vec<TrafficMessage>>,
    traffic_error: Option<String>,
    started: Cell<bool>,
}

impl AgentState {
    pub(crate) fn is_online(&self) -> bool {
        self.status.as_ref().is_some_and(|s| s.channels.iter().any(|c| c.status.connected))
    }
}

/// `GET` with the bridge token, for the owner-only agent routes.
fn get_owner_json(port: u16, path: &str) -> anyhow::Result<Value> {
    let mut req = ureq::get(format!("http://localhost:{port}{path}"));
    if let Some(t) = std::env::var("HOME").ok().and_then(|h| std::fs::read_to_string(format!("{h}/.codiby/ui-mobile-token")).ok()) {
        req = req.header("Authorization", format!("Bearer {}", t.trim()));
    }
    Ok(req.call()?.body_mut().read_json()?)
}

fn channel_label(kind: &str) -> String {
    match kind {
        "telegram" => "Telegram".into(),
        "whatsapp" => "WhatsApp".into(),
        "http_webhook" => "Webhook".into(),
        "ios_shortcut" => "iOS Shortcut".into(),
        other => other.into(),
    }
}

/// `relativeTime` in `agent/ui.tsx`.
fn relative_time(ts: f64, now: f64) -> String {
    if ts <= 0. {
        return "—".into();
    }
    let diff = ts - now;
    let abs = diff.abs();
    for (ms, unit) in [(86_400_000., "d"), (3_600_000., "h"), (60_000., "min")] {
        if abs >= ms {
            let n = (abs / ms).round();
            return if diff < 0. { format!("{n} {unit} ago") } else { format!("in {n} {unit}") };
        }
    }
    if diff < 0. { "just now".into() } else { "in a moment".into() }
}

fn tone_pill(text: &str, tone: &str) -> Div {
    match tone {
        "green" => pill(text, theme::green_300(), alpha(theme::green_500(), 0.1), alpha(theme::green_500(), 0.3)),
        "amber" => pill(text, theme::amber_300(), alpha(theme::amber_500(), 0.1), alpha(theme::amber_500(), 0.3)),
        "red" => pill(text, theme::red_300(), alpha(theme::red_500(), 0.1), alpha(theme::red_500(), 0.3)),
        "indigo" => pill(text, theme::indigo_300(), alpha(theme::indigo_400(), 0.1), alpha(theme::indigo_400(), 0.3)),
        _ => pill(text, theme::zinc_400(), theme::surface_light(), theme::border()),
    }
}

fn card() -> Div {
    div().bg(theme::surface()).border_1().border_color(theme::border()).rounded(px(8.)).px(px(14.)).py(px(12.))
}

fn empty_note(text: &'static str) -> Div {
    div()
        .text_size(px(12.))
        .text_color(theme::zinc_500())
        .border_1()
        .border_dashed()
        .border_color(theme::border())
        .rounded(px(8.))
        .px(px(16.))
        .py(px(24.))
        .flex()
        .justify_center()
        .child(text)
}

fn error_note(text: String) -> Div {
    div()
        .px(px(12.))
        .py(px(8.))
        .rounded(px(6.))
        .border_1()
        .border_color(alpha(theme::amber_500(), 0.3))
        .bg(alpha(theme::amber_500(), 0.08))
        .flex()
        .items_center()
        .gap(px(8.))
        .text_size(px(11.5))
        .text_color(theme::amber_300())
        .child(icon(IconName::TriangleAlert, 13., theme::amber_300()))
        .child(div().flex_1().min_w_0().child(text))
}

fn section(title: &'static str, hint: Option<&'static str>) -> Div {
    div().mb(px(8.)).child(div().h(px(24.)).flex().items_center().text_size(px(10.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::zinc_600()).child(title.to_uppercase())).when_some(hint, |d, h| {
        d.child(div().mt(px(2.)).text_size(px(11.)).text_color(theme::zinc_500()).child(h))
    })
}

impl CodibyApp {
    fn agent_reload(&mut self, cx: &mut Context<Self>) {
        let port = api::server_port();
        cx.spawn(async move |this, cx| {
            let (status, traffic) = cx
                .background_executor()
                .spawn(async move {
                    let status = get_owner_json(port, "/agent/status").and_then(|v| Ok(serde_json::from_value::<AgentStatus>(v)?));
                    let traffic = get_owner_json(port, "/agent/messages?limit=30").and_then(|v| {
                        if let Some(e) = v.get("error").and_then(Value::as_str) {
                            anyhow::bail!("{e}");
                        }
                        Ok(serde_json::from_value::<Vec<TrafficMessage>>(v.get("messages").cloned().unwrap_or(Value::Array(vec![])))?)
                    });
                    (status, traffic)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let st = &mut this.agent;
                match status {
                    Ok(s) => {
                        st.status = Some(s);
                        st.status_error = None;
                    }
                    Err(e) => st.status_error = Some(e.to_string()),
                }
                match traffic {
                    Ok(t) => {
                        st.traffic = Some(t);
                        st.traffic_error = None;
                    }
                    Err(e) => st.traffic_error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn agent_start(&self, cx: &mut Context<Self>) {
        if self.agent.started.replace(true) {
            return;
        }
        cx.spawn(async move |this, cx| {
            let _ = this.update(cx, |this, cx| this.agent_reload(cx));
            loop {
                cx.background_executor().timer(std::time::Duration::from_secs(10)).await;
                let alive = this.update(cx, |this, cx| {
                    if this.nav == NavView::Agent {
                        this.agent_reload(cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    pub(crate) fn render_agent(&self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.agent_start(cx);
        let header = div()
            .h(px(48.))
            .flex_none()
            .border_b_1()
            .border_color(theme::border())
            .flex()
            .items_center()
            .justify_between()
            .gap(px(16.))
            .px(px(20.))
            .child(view_header(IconName::Bot, "Agent", "your always-on assistant, reachable from your messaging apps"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .flex_none()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(icon(IconName::Server, 13., theme::zinc_500()))
                            .child(
                                div()
                                    .h(px(28.))
                                    .px(px(8.))
                                    .rounded(px(6.))
                                    .bg(theme::base())
                                    .border_1()
                                    .border_color(theme::border())
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .text_size(px(12.))
                                    .text_color(theme::zinc_200())
                                    .child("This computer")
                                    .child(icon(IconName::ChevronDown, 12., theme::zinc_400())),
                            ),
                    )
                    .child(reload_button("agent-reload").on_click(cx.listener(|this, _, _, cx| this.agent_reload(cx)))),
            );

        let mut tabs = div().flex_none().px(px(20.)).flex().gap(px(4.)).border_b_1().border_color(theme::border());
        for (i, label) in TABS.iter().enumerate() {
            let on = self.agent.tab == i;
            tabs = tabs.child(
                div()
                    .id(SharedString::from(format!("agent-tab-{i}")))
                    .px(px(10.))
                    .pt(px(8.))
                    .pb(px(6.))
                    .mb(px(-1.))
                    .border_b_2()
                    .border_color(if on { theme::indigo_400() } else { theme::alpha(theme::indigo_400(), 0.) })
                    .text_size(px(12.))
                    .text_color(if on { theme::zinc_100() } else { theme::zinc_500() })
                    .when(!on, |d| d.hover(|s| s.text_color(theme::zinc_300())))
                    .cursor_pointer()
                    .child(*label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.agent.tab = i;
                        cx.notify();
                    })),
            );
        }

        let content = if self.agent.tab == 0 {
            self.render_agent_overview(cx).into_any_element()
        } else {
            empty_note("This tab is not ported to the native app yet.").into_any_element()
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .min_w_0()
            .bg(theme::surface())
            .line_height(relative(1.5))
            .child(header)
            .child(tabs)
            .child(div().id("agent-body").flex_1().min_h_0().overflow_y_scroll().px(px(20.)).py(px(18.)).child(div().max_w(px(920.)).child(content)))
    }

    fn render_agent_overview(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let st = &self.agent;
        let Some(s) = &st.status else {
            return match &st.status_error {
                Some(e) => div().child(error_note(format!("Couldn't reach the agent on this host: {e}"))),
                None => div().py(px(40.)).flex().justify_center().child(icon(IconName::LoaderCircle, 18., theme::zinc_600())),
            };
        };
        let now = now_ms();
        let connected = s.channels.iter().filter(|c| c.status.connected).count();
        let messages = st.traffic.clone().unwrap_or_default();
        let untrusted = messages.iter().filter(|m| m.direction == "in" && !m.trusted && m.handled_at.is_none()).count();
        let session_state = s.session.as_ref().map(|ss| {
            let state = match ss.runtime_status.as_str() {
                "stopped" => "chat idle".to_owned(),
                "starting" => "chat starting".to_owned(),
                "running" => "chat running".to_owned(),
                other => format!("chat {other}"),
            };
            format!(" · {state}")
        });

        let mut top = card()
            .mb(px(18.))
            .flex()
            .items_center()
            .gap(px(16.))
            .child(div().text_size(px(28.)).line_height(px(28.)).child(if s.persona.emoji.is_empty() { "🤖".to_owned() } else { s.persona.emoji.clone() }))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::zinc_100())
                            .child(div().min_w_0().truncate().child(s.persona.name.clone()))
                            .child(if s.enabled { tone_pill("On", "green") } else { tone_pill("Off", "zinc") })
                            .when(s.session.as_ref().is_some_and(|x| x.is_streaming), |d| d.child(tone_pill("Working", "indigo")))
                            .when(s.session.as_ref().is_some_and(|x| x.pending_approval.as_ref().is_some_and(|v| !v.is_null())), |d| {
                                d.child(tone_pill("Waiting for approval", "amber"))
                            }),
                    )
                    .child(
                        div()
                            .mt(px(2.))
                            .truncate()
                            .text_size(px(11.5))
                            .text_color(theme::zinc_500())
                            .child(format!("Runs on {} · {}{}", s.host, s.persona.timezone, session_state.unwrap_or_default())),
                    ),
            );
        if let Some(ss) = &s.session {
            let sid = ss.id.clone();
            top = top.child(
                div()
                    .id("agent-open-chat")
                    .h(px(30.))
                    .px(px(12.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .border_1()
                    .border_color(theme::border())
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::zinc_300())
                    .hover(|s| s.bg(theme::surface_light()))
                    .cursor_pointer()
                    .child("Open chat")
                    .child(icon(IconName::ArrowUpRight, 12., theme::zinc_300()))
                    .on_click(cx.listener(move |this, _, _, cx| this.open_session(sid.clone(), cx))),
            );
        }
        // Turning the agent on or off is not wired here: it changes server state.
        top = top.child(toggle("agent-enabled", s.enabled, false));

        let mut out = div().child(top);
        if !s.enabled {
            out = out.child(div().mb(px(18.)).child(empty_note(
                "The agent is off on this host. Turn it on only on the machine that should run it around the clock — every host with the agent on runs its own channels.",
            )));
        }
        let all = !s.channels.is_empty() && connected == s.channels.len();
        out = out.child(
            div()
                .flex()
                .gap(px(10.))
                .mb(px(18.))
                .child(stat(format!("{connected}/{}", s.channels.len()), "Channels connected", all.then(theme::green_400)))
                .child(stat(s.session.as_ref().map(|x| x.message_count).unwrap_or(0).to_string(), "Messages in the agent's chat", None))
                .child(stat(untrusted.to_string(), "Unread from others", (untrusted > 0).then(theme::amber_300))),
        );

        let mut channels = div().mb(px(18.)).child(section("Channels", None));
        if s.channels.is_empty() {
            channels = channels.child(empty_note("No channels yet. Add Telegram or WhatsApp in the Channels tab."));
        } else {
            let mut list = div().flex().flex_col().gap(px(6.));
            for ch in &s.channels {
                let detail = ch
                    .status
                    .last_error
                    .clone()
                    .or_else(|| ch.status.detail.clone())
                    .unwrap_or_else(|| if ch.status.connected { "Connected".into() } else { "Disconnected".into() });
                let dot = if ch.status.connected {
                    theme::green_400()
                } else if ch.status.last_error.is_some() {
                    theme::red_400()
                } else {
                    theme::zinc_600()
                };
                list = list.child(
                    card()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .child(div().size(px(8.)).flex_none().rounded_full().bg(dot))
                        .child(div().flex_1().min_w_0().truncate().text_size(px(12.5)).text_color(theme::zinc_200()).child(ch.name.clone()))
                        .when(!ch.owner_paired && matches!(ch.kind.as_str(), "telegram" | "whatsapp"), |d| d.child(tone_pill("Not paired", "amber")))
                        .child(
                            div()
                                .max_w(relative(0.45))
                                .truncate()
                                .text_size(px(11.))
                                .text_color(if ch.status.last_error.is_some() { theme::red_300() } else { theme::zinc_500() })
                                .child(detail),
                        ),
                );
            }
            channels = channels.child(list);
        }
        out = out.child(channels);

        let mut traffic =
            div().mb(px(18.)).child(section("Recent channel traffic", Some("What arrived and what the agent sent. Messages from other people are never treated as instructions.")));
        if let (Some(e), None) = (&st.traffic_error, &st.traffic) {
            traffic = traffic.child(error_note(format!("Couldn't load channel traffic: {e}")));
        } else if st.traffic.is_none() {
            traffic = traffic.child(div().py(px(40.)).flex().justify_center().child(icon(IconName::LoaderCircle, 18., theme::zinc_600())));
        } else if messages.is_empty() {
            traffic = traffic.child(empty_note("Nothing yet. Messages you exchange with the agent on any channel show up here."));
        } else {
            let mut list = div().flex().flex_col().gap(px(4.));
            for m in &messages {
                let foreign = m.direction == "in" && !m.trusted;
                let flagged = foreign && m.handled_at.is_none();
                list = list.child(
                    div()
                        .flex()
                        .items_start()
                        .gap(px(10.))
                        .px(px(12.))
                        .py(px(8.))
                        .rounded(px(6.))
                        .border_1()
                        .when(flagged, |d| d.border_color(alpha(theme::amber_500(), 0.3)).bg(alpha(theme::amber_500(), 0.05)))
                        .when(!flagged, |d| d.border_color(theme::border()).bg(theme::surface()))
                        .child(
                            div()
                                .w(px(28.))
                                .flex_none()
                                .mt(px(2.))
                                .text_size(px(10.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(if m.direction == "in" { theme::sky_300() } else { theme::indigo_300() })
                                .child(if m.direction == "in" { "IN" } else { "OUT" }),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap(px(6.))
                                        .text_size(px(11.))
                                        .text_color(theme::zinc_500())
                                        .child(channel_label(&m.channel_type))
                                        .child("·")
                                        .child(div().max_w(px(220.)).truncate().child(m.peer_name.clone().unwrap_or_else(|| m.peer.clone())))
                                        .child("·")
                                        .child(relative_time(m.created_at, now))
                                        .when(foreign, |d| {
                                            d.child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(4.))
                                                    .text_color(theme::amber_300())
                                                    .child(icon(IconName::ShieldAlert, 11., theme::amber_300()))
                                                    .child("from someone else"),
                                            )
                                        })
                                        .when(m.status.as_deref() == Some("failed"), |d| d.child(tone_pill("Failed", "red")))
                                        .when(m.status.as_deref() == Some("unconfirmed"), |d| d.child(tone_pill("Unconfirmed", "amber"))),
                                )
                                .child(match m.text.clone().filter(|t| !t.is_empty()) {
                                    Some(t) => div().text_size(px(12.)).text_color(theme::zinc_300()).line_clamp(3).child(t),
                                    None => div().text_size(px(12.)).text_color(theme::zinc_600()).child("(no text)"),
                                })
                                .when_some(m.error.clone(), |d, e| d.child(div().mt(px(2.)).text_size(px(11.)).text_color(theme::red_300()).child(e))),
                        ),
                );
            }
            traffic = traffic.child(list);
        }
        out.child(traffic)
    }
}
