//! Board (`SessionsBoardView.tsx`): every session keyed by its review state —
//! Backlog, Needs you, Working, In Review, Done — as lanes of group cards or
//! as a list, with a detail drawer that opens the session.
//!
//! Data: the session list and prefs the socket already carries, PR links from
//! `GET /pr-links` (kept fresh by `pr_links` frames), and the "left off" line
//! from each open session's tail (`GET /sessions/:id/messages`), since this
//! client only subscribes to the session on screen.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::Deserialize;
use serde_json::Value;

use crate::api::{self, ChatMessage, SessionInfo};
use crate::app::{CodibyApp, now_ms};
use crate::theme::{self, alpha};
use crate::tree::{self, Prefs};
use crate::ui::icon;

const NO_GROUP: &str = "__nogroup__";
const DONE_LIMIT: usize = 30;
/// Re-read previews when the board is shown and they are older than this.
const PREVIEW_TTL_MS: f64 = 60_000.;

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct PrLink {
    #[serde(rename = "prNumber")]
    pub number: u64,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub url: String,
    #[serde(default, rename = "headRefName")]
    pub head: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub repo: Option<String>,
}

impl PrLink {
    fn done(&self) -> bool {
        matches!(self.state.to_uppercase().as_str(), "MERGED" | "CLOSED")
    }
}

/// `primaryPr`: an open PR outranks a merged or closed one.
fn primary_pr(links: &[PrLink]) -> Option<&PrLink> {
    links.iter().find(|l| !l.done()).or(links.first())
}

#[derive(Clone, Default)]
struct Tail {
    preview: String,
    last_at: f64,
}

pub(crate) struct BoardState {
    list: bool,
    collapsed: HashSet<String>,
    pr_links: HashMap<String, Vec<PrLink>>,
    tails: HashMap<String, Tail>,
    backlog: HashSet<String>,
    open_id: Option<String>,
    search: Entity<InputState>,
    requested: Cell<bool>,
    tails_at: Cell<f64>,
    _sub: Subscription,
}

impl BoardState {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<CodibyApp>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search sessions…"));
        let sub = cx.subscribe(&search, |_, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                cx.notify();
            }
        });
        Self {
            list: false,
            collapsed: HashSet::new(),
            pr_links: HashMap::new(),
            tails: HashMap::new(),
            backlog: HashSet::new(),
            open_id: None,
            search,
            requested: Cell::new(false),
            tails_at: Cell::new(0.),
            _sub: sub,
        }
    }

    /// `prefs.boardBacklog`.
    pub(crate) fn on_prefs(&mut self, prefs: &Value) {
        self.backlog = prefs
            .get("boardBacklog")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect())
            .unwrap_or_default();
    }

    /// Opens straight into the list layout (snapshots).
    pub(crate) fn set_list(&mut self, list: bool) {
        self.list = list;
    }

    /// Opens the drawer on the first card (snapshots).
    pub(crate) fn open_first(&mut self) {
        self.open_id = Some(String::new());
    }
}

fn parse_pr_links(v: &Value) -> HashMap<String, Vec<PrLink>> {
    serde_json::from_value(v.clone()).unwrap_or_default()
}

/// The tail of a session: the newest real line ("where it left off") and the
/// newest non-system timestamp, the same scan as `sessionLastPreview` /
/// `sessionLastMessageAt` in `ChatApp.tsx`.
fn tail_of(msgs: &[ChatMessage]) -> Tail {
    let last_at = msgs.iter().rev().find(|m| m.role != "system" && m.timestamp > 0.).map(|m| m.timestamp).unwrap_or(0.);
    let preview = msgs
        .iter()
        .rev()
        .filter(|m| m.role != "system" && !m.is_tool_result && m.tool_name.is_none() && !m.is_thinking)
        .map(|m| m.text())
        .map(|t| t.trim().to_owned())
        .find(|t| !t.is_empty())
        .unwrap_or_default();
    let collapsed: String = preview.split_whitespace().collect::<Vec<_>>().join(" ");
    Tail { preview: collapsed.chars().take(160).collect(), last_at }
}

fn fetch_tail(port: u16, id: &str) -> Option<Tail> {
    let v = api::get_json(port, &format!("/sessions/{id}/messages?before_seq=999999999999&limit=60")).ok()?;
    let msgs: Vec<ChatMessage> = serde_json::from_value(v.get("messages")?.clone()).ok()?;
    Some(tail_of(&msgs))
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Lane {
    Backlog,
    Needs,
    Working,
    Review,
    Done,
}

const LANES: [Lane; 5] = [Lane::Backlog, Lane::Needs, Lane::Working, Lane::Review, Lane::Done];

struct LaneMeta {
    name: &'static str,
    sub: &'static str,
    glyph: IconName,
    color: Rgba,
    chip_bg: Rgba,
    alert: bool,
}

fn lane_meta(l: Lane) -> LaneMeta {
    match l {
        Lane::Backlog => LaneMeta { name: "Backlog", sub: "Parked · drag in or out", glyph: IconName::Inbox, color: theme::zinc_400(), chip_bg: alpha(theme::zinc_500_v4(), 0.14), alert: false },
        Lane::Needs => LaneMeta { name: "Needs you", sub: "Awaiting your input", glyph: IconName::Bell, color: theme::amber_400(), chip_bg: alpha(theme::amber_500(), 0.14), alert: true },
        Lane::Working => LaneMeta { name: "Working", sub: "In progress · no PR yet", glyph: IconName::CodeXml, color: theme::emerald_400(), chip_bg: alpha(theme::emerald_500(), 0.12), alert: false },
        Lane::Review => LaneMeta { name: "In Review", sub: "PR open", glyph: IconName::Eye, color: theme::sky_400(), chip_bg: alpha(theme::sky_500(), 0.12), alert: false },
        Lane::Done => LaneMeta { name: "Done", sub: "Merged · closed", glyph: IconName::CircleCheck, color: theme::emerald_400(), chip_bg: alpha(theme::emerald_500(), 0.12), alert: false },
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LiveKey {
    Run,
    Wait,
    Idle,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tone {
    Pass,
    Open,
    Closed,
    None,
}

#[derive(Clone)]
struct Row {
    s: SessionInfo,
    lane: Lane,
    group_id: String,
    live: (LiveKey, &'static str),
    qa: (Tone, String),
    pr: Option<PrLink>,
    prs: Vec<PrLink>,
    branch: String,
    last_at: f64,
    ago: String,
    preview: String,
}

/// `relTime` in `SessionsBoardView.tsx`.
fn rel_time(ts: f64, now: f64) -> String {
    if ts <= 0. {
        return String::new();
    }
    let m = ((now - ts) / 60000.).round();
    if m < 1. {
        return "now".into();
    }
    if m < 60. {
        return format!("{m}m");
    }
    let h = (m / 60.).round();
    if h < 24. {
        return format!("{h}h");
    }
    format!("{}d", (h / 24.).round())
}

fn basename(p: &str) -> String {
    p.trim_end_matches('/').rsplit('/').next().filter(|s| !s.is_empty()).unwrap_or(p).to_owned()
}

/// `projectOfSession`: the project whose folder is the longest prefix of the cwd.
fn project_of<'a>(s: &SessionInfo, prefs: &'a Prefs) -> Option<&'a tree::Project> {
    let cwd = s.cwd.trim_end_matches('/');
    if cwd.is_empty() {
        return None;
    }
    prefs
        .projects
        .iter()
        .filter_map(|p| {
            p.folders
                .iter()
                .filter(|f| cwd == f.as_str() || cwd.starts_with(&format!("{f}/")))
                .map(|f| f.len())
                .max()
                .map(|len| (p, len))
        })
        .max_by_key(|(_, len)| *len)
        .map(|(p, _)| p)
}

fn hex_of(color: Option<&str>) -> u32 {
    color.and_then(tree::group_hex).or_else(|| color.and_then(|c| u32::from_str_radix(c.trim_start_matches('#'), 16).ok())).unwrap_or(0x5b5d66)
}

impl CodibyApp {
    fn board_load(&self, cx: &mut Context<Self>) {
        let now = now_ms();
        let first = !self.board.requested.replace(true);
        let stale = now - self.board.tails_at.get() > PREVIEW_TTL_MS && !self.sessions.is_empty();
        if !first && !stale {
            return;
        }
        let port = api::server_port();
        if first {
            cx.spawn(async move |this, cx| {
                let res = cx.background_executor().spawn(async move { api::get_json(port, "/pr-links") }).await;
                match res {
                    Ok(v) => {
                        let _ = this.update(cx, |this, cx| {
                            this.board.pr_links = parse_pr_links(&v);
                            cx.notify();
                        });
                    }
                    Err(e) => eprintln!("codiby: pr links: {e}"),
                }
            })
            .detach();
        }
        if self.sessions.is_empty() {
            // Nothing to read yet; retry once the list lands.
            return;
        }
        self.board.tails_at.set(now);
        let ids: Vec<String> = self.sessions.iter().filter(|s| s.status != "archived").map(|s| s.id.clone()).collect();
        cx.spawn(async move |this, cx| {
            let tails = cx
                .background_executor()
                .spawn(async move { ids.into_iter().filter_map(|id| fetch_tail(port, &id).map(|t| (id, t))).collect::<Vec<_>>() })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.board.tails.extend(tails);
                cx.notify();
            });
        })
        .detach();
    }

    /// `pr_links` frames: the bridge rebroadcasts the map whenever a link changes.
    pub(crate) fn board_on_frame(&mut self, kind: &str, frame: &Value) {
        if kind == "pr_links" && frame.get("remoteId").is_none_or(Value::is_null) {
            if let Some(v) = frame.get("prLinks") {
                self.board.pr_links = parse_pr_links(v);
            }
        }
    }

    fn board_rows(&self, now: f64) -> Vec<Row> {
        let empty = Vec::new();
        self.sessions
            .iter()
            .map(|s| {
                let prs = self.board.pr_links.get(&s.id).unwrap_or(&empty).clone();
                let pr = primary_pr(&prs).cloned();
                let st = pr.as_ref().map(|p| p.state.to_uppercase()).unwrap_or_default();
                let lane = if self.board.backlog.contains(&s.id) {
                    Lane::Backlog
                } else if st == "MERGED" || st == "CLOSED" {
                    Lane::Done
                } else if pr.is_some() {
                    Lane::Review
                } else if s.status == "archived" {
                    Lane::Done
                } else {
                    Lane::Working
                };
                let extra = if prs.len() > 1 { format!(" +{}", prs.len() - 1) } else { String::new() };
                let qa = if st == "MERGED" {
                    (Tone::Pass, format!("Merged{extra}"))
                } else if st == "CLOSED" {
                    (Tone::Closed, format!("PR closed{extra}"))
                } else if let Some(p) = &pr {
                    (Tone::Open, format!("PR #{}{extra}", p.number))
                } else if s.status == "archived" {
                    (Tone::Closed, "Closed".into())
                } else {
                    (Tone::None, "No PR".into())
                };
                let chat = self.chats.get(&s.id).filter(|c| c.loaded);
                let tail = chat.map(|c| tail_of(&c.messages)).or_else(|| self.board.tails.get(&s.id).cloned()).unwrap_or_default();
                let streaming = chat.is_some_and(|c| c.streaming);
                let live = if s.ready && streaming {
                    (LiveKey::Run, "Running")
                } else if s.ready {
                    (LiveKey::Idle, "Active")
                } else if s.status == "archived" {
                    (LiveKey::Idle, "Closed")
                } else {
                    (LiveKey::Idle, "Idle")
                };
                let last_at = tail.last_at.max(s.updated_at).max(s.created_at);
                Row {
                    lane,
                    group_id: self.prefs.as_ref().and_then(|p| p.map.get(&s.id).cloned()).unwrap_or_else(|| NO_GROUP.into()),
                    live,
                    qa,
                    branch: pr.as_ref().map(|p| p.head.clone()).unwrap_or_default(),
                    pr,
                    prs,
                    last_at,
                    ago: rel_time(last_at, now),
                    preview: tail.preview,
                    s: s.clone(),
                }
            })
            .collect()
    }

    fn board_by_lane(&self, rows: &[Row], query: &str) -> HashMap<Lane, Vec<Row>> {
        let q = query.trim().to_lowercase();
        let mut m: HashMap<Lane, Vec<Row>> = LANES.iter().map(|l| (*l, Vec::new())).collect();
        for r in rows {
            let hit = q.is_empty()
                || r.s.name.to_lowercase().contains(&q)
                || r.preview.to_lowercase().contains(&q)
                || r.branch.to_lowercase().contains(&q)
                || r.prs.iter().any(|p| format!("#{}", p.number).contains(&q) || p.repo.as_deref().unwrap_or("").to_lowercase().contains(&q));
            if hit {
                m.get_mut(&r.lane).unwrap().push(r.clone());
            }
        }
        for v in m.values_mut() {
            v.sort_by(|a, b| b.last_at.total_cmp(&a.last_at));
        }
        m.get_mut(&Lane::Done).unwrap().truncate(DONE_LIMIT);
        m
    }

    pub(crate) fn render_board(&self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.board_load(cx);
        let now = now_ms();
        let rows = self.board_rows(now);
        let query = self.board.search.read(cx).value().to_string();
        let by_lane = self.board_by_lane(&rows, &query);
        let open_count = self.sessions.iter().filter(|s| s.status == "open").count();
        let list = self.board.list;

        let toggle = |id: &'static str, on: bool, glyph: IconName, label: &'static str, to_list: bool| {
            div()
                .id(id)
                .h(px(24.))
                .px(px(10.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if on { theme::zinc_100() } else { theme::zinc_500() })
                .when(on, |d| d.bg(theme::surface_lighter()))
                .when(!on, |d| d.hover(|s| s.text_color(theme::zinc_300())))
                .cursor_pointer()
                .child(icon(glyph, 12., if on { theme::zinc_100() } else { theme::zinc_500() }))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.board.list = to_list;
                    cx.notify();
                }))
        };

        let top = div()
            .h(px(48.))
            .flex_none()
            .border_b_1()
            .border_color(theme::border())
            .flex()
            .items_center()
            .gap(px(12.))
            .px(px(20.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(15.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::zinc_200())
                    .child(icon(IconName::LayoutGrid, 16., theme::indigo_400()))
                    .child("Sessions")
                    .child(
                        div()
                            .ml(px(4.))
                            .text_size(px(11.))
                            .font_weight(FontWeight::NORMAL)
                            .text_color(theme::zinc_600())
                            .child(format!("{open_count} open")),
                    ),
            )
            .child(
                div()
                    .ml(px(4.))
                    .p(px(2.))
                    .gap(px(2.))
                    .flex()
                    .items_center()
                    .bg(theme::surface())
                    .border_1()
                    .border_color(theme::border())
                    .rounded(px(8.))
                    .child(toggle("board-view-list", list, IconName::List, "List", true))
                    .child(toggle("board-view-board", !list, IconName::LayoutGrid, "Board", false)),
            )
            .child(div().flex_1())
            .child(
                div()
                    .w(px(220.))
                    .h(px(30.))
                    .px(px(10.))
                    .gap(px(8.))
                    .flex()
                    .items_center()
                    .bg(theme::surface())
                    .border_1()
                    .border_color(theme::border())
                    .rounded(px(8.))
                    .child(icon(IconName::Search, 13., theme::zinc_600()))
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.board.search)
                                .appearance(false)
                                .text_size(px(12.))
                                .text_color(theme::zinc_200()),
                        ),
                    ),
            );

        let body = if list {
            self.render_board_list(&by_lane, cx).into_any_element()
        } else {
            self.render_board_lanes(&by_lane, cx).into_any_element()
        };

        let order: Vec<String> = LANES.iter().flat_map(|l| by_lane[l].iter().map(|r| r.s.id.clone())).collect();
        // An empty id stands for "the first card" (snapshots).
        let drawer = self
            .board
            .open_id
            .as_ref()
            .map(|id| if id.is_empty() { order.first().cloned().unwrap_or_default() } else { id.clone() })
            .and_then(|id| rows.iter().find(|r| r.s.id == id))
            .map(|r| self.render_board_drawer(r, order.clone(), cx));

        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .min_w_0()
            .bg(theme::surface())
            .line_height(relative(1.5))
            .child(top)
            .child(body)
            .when_some(drawer, |d, dr| d.child(dr))
    }

    fn render_board_lanes(&self, by_lane: &HashMap<Lane, Vec<Row>>, cx: &mut Context<Self>) -> impl IntoElement {
        let groups = self.prefs.as_ref().map(|p| &p.groups);
        let mut inner = div().flex().gap(px(16.)).p(px(18.)).items_start();
        for l in LANES {
            let meta = lane_meta(l);
            let items = &by_lane[&l];
            // Cluster by group, ordered by group name, ungrouped last.
            let mut clusters: Vec<(String, Vec<&Row>)> = Vec::new();
            for r in items {
                match clusters.iter_mut().find(|(k, _)| *k == r.group_id) {
                    Some((_, v)) => v.push(r),
                    None => clusters.push((r.group_id.clone(), vec![r])),
                }
            }
            let name_of = |k: &str| groups.and_then(|g| g.get(k)).map(|g| g.name.clone()).unwrap_or_default();
            clusters.sort_by(|(a, _), (b, _)| match (a == NO_GROUP, b == NO_GROUP) {
                (true, false) => std::cmp::Ordering::Greater,
                (false, true) => std::cmp::Ordering::Less,
                _ => name_of(a).to_lowercase().cmp(&name_of(b).to_lowercase()),
            });

            let mut col = div().flex().flex_col().gap(px(10.)).px(px(10.)).pb(px(12.));
            if items.is_empty() {
                col = col.child(div().text_size(px(11.)).text_color(theme::zinc_600()).px(px(8.)).py(px(12.)).flex().justify_center().child("—"));
            }
            for (key, rows) in clusters {
                let group = groups.and_then(|g| g.get(&key));
                let hex = if key == NO_GROUP { 0x5b5d66 } else { hex_of(group.and_then(|g| g.color.as_deref())) };
                let collapse_key = format!("{l:?}:{key}");
                let is_collapsed = self.board.collapsed.contains(&collapse_key);
                let waiting = meta.alert && rows.iter().any(|r| r.live.0 == LiveKey::Wait);
                let label = group.map(|g| g.name.clone()).unwrap_or_else(|| "No group".into()).to_uppercase();
                let ck = collapse_key.clone();
                let header = div()
                    .id(SharedString::from(format!("grp-{collapse_key}")))
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(10.))
                    .pt(px(8.))
                    .pb(px(6.))
                    .hover(|s| s.bg(hsla(0., 0., 1., 0.02)))
                    .cursor_pointer()
                    .child(div().size(px(10.)).flex_none().rounded(px(3.)).bg(rgb(hex)))
                    .child(div().min_w_0().truncate().text_size(px(10.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::zinc_500()).child(label))
                    .when(waiting, |d| d.child(div().size(px(6.)).flex_none().rounded_full().bg(theme::amber_400())))
                    .child(div().ml_auto().text_size(px(10.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::zinc_600()).child(rows.len().to_string()))
                    .child(icon(if is_collapsed { IconName::ChevronUp } else { IconName::ChevronDown }, 13., theme::zinc_600()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.board.collapsed.remove(&ck) {
                            this.board.collapsed.insert(ck.clone());
                        }
                        cx.notify();
                    }));
                let mut card = div()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(alpha(rgb(hex), 0.25))
                    .bg(theme::surface_light())
                    .overflow_hidden()
                    .child(header);
                if !is_collapsed {
                    let mut cards = div().flex().flex_col().gap(px(6.)).px(px(8.)).pb(px(8.));
                    for r in rows {
                        cards = cards.child(self.render_board_card(r, cx));
                    }
                    card = card.child(cards);
                }
                col = col.child(card);
            }

            let count_pill = div()
                .ml_auto()
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .rounded_full()
                .px(px(8.))
                .py(px(1.))
                .bg(if meta.alert { alpha(theme::amber_500(), 0.18) } else { theme::surface_lighter() })
                .text_color(if meta.alert { theme::amber_400() } else { theme::zinc_400() })
                .child(items.len().to_string());
            inner = inner.child(
                div()
                    .flex_none()
                    .w(px(300.))
                    .rounded(px(12.))
                    .border_1()
                    .border_color(if meta.alert { alpha(theme::amber_500(), 0.3) } else { theme::border() })
                    .bg(theme::surface())
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .px(px(14.))
                            .pt(px(12.))
                            .pb(px(10.))
                            .child(
                                div()
                                    .size(px(26.))
                                    .flex_none()
                                    .rounded(px(8.))
                                    .bg(meta.chip_bg)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icon(meta.glyph, 15., meta.color)),
                            )
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_size(px(12.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(if meta.alert { meta.color } else { theme::zinc_400() })
                                            .child(meta.name.to_uppercase()),
                                    )
                                    .child(div().text_size(px(10.5)).text_color(theme::zinc_600()).child(meta.sub)),
                            )
                            .child(count_pill),
                    )
                    .child(col),
            );
        }
        div().id("board-lanes").flex_1().min_h_0().overflow_scroll().child(inner)
    }

    fn render_board_card(&self, r: &Row, cx: &mut Context<Self>) -> impl IntoElement {
        let has_footer = r.qa.0 != Tone::None;
        let id = r.s.id.clone();
        div()
            .id(SharedString::from(format!("card-{}", r.s.id)))
            .rounded(px(8.))
            .border_1()
            .border_color(theme::border())
            .bg(theme::surface_lighter())
            .px(px(10.))
            .py(px(8.))
            .cursor_pointer()
            .hover(|s| s.border_color(theme::border_light()))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.board.open_id = Some(id.clone());
                cx.notify();
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .mb(px(4.))
                    .child(live_dot(r.live))
                    .child(div().ml_auto().text_size(px(9.5)).text_color(theme::zinc_600()).child(r.ago.clone())),
            )
            .child(
                div()
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::zinc_200())
                    .line_height(relative(1.25))
                    .mb(px(2.))
                    .truncate()
                    .child(r.s.name.clone()),
            )
            .when(!r.preview.is_empty(), |d| {
                d.child(
                    div()
                        .text_size(px(10.5))
                        .text_color(theme::zinc_500())
                        .line_height(relative(1.25))
                        .truncate()
                        .when(has_footer, |d| d.mb(px(8.)))
                        .child(r.preview.clone()),
                )
            })
            .when(has_footer, |d| {
                d.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.))
                        .child(qa_badge(r.qa.0, &r.qa.1))
                        .when(!r.branch.is_empty(), |d| {
                            d.child(
                                div()
                                    .max_w(px(130.))
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .text_size(px(10.))
                                    .font_family(theme::FONT_MONO)
                                    .text_color(theme::zinc_500())
                                    .child(icon(IconName::GitBranch, 10., theme::zinc_500()))
                                    .child(div().min_w_0().truncate().child(r.branch.clone())),
                            )
                        }),
                )
            })
    }

    fn render_board_list(&self, by_lane: &HashMap<Lane, Vec<Row>>, cx: &mut Context<Self>) -> impl IntoElement {
        let prefs = self.prefs.as_ref();
        // The grid's `auto` column: as wide as the widest badge in the list.
        let badge_w = LANES
            .iter()
            .flat_map(|l| by_lane[l].iter())
            .filter(|r| r.qa.0 != Tone::None)
            .map(|r| badge_width(&r.qa.1))
            .fold(0., f32::max);
        let mut out = div().id("board-list").flex_1().min_h_0().overflow_y_scroll().px(px(16.)).pb(px(24.)).pt(px(8.));
        for l in LANES {
            let items = &by_lane[&l];
            if items.is_empty() {
                continue;
            }
            let meta = lane_meta(l);
            let mut table = div()
                .flex()
                .flex_col()
                .rounded(px(8.))
                .border_1()
                .border_color(theme::border())
                .overflow_hidden()
                .bg(theme::surface())
                .when(l == Lane::Done, |d| d.opacity(0.7));
            let n = items.len();
            for (i, r) in items.iter().enumerate() {
                let project = prefs.and_then(|p| project_of(&r.s, p));
                let dot = match r.live.0 {
                    LiveKey::Run => theme::emerald_400(),
                    LiveKey::Wait => theme::amber_400(),
                    LiveKey::Idle => theme::zinc_600(),
                };
                let id = r.s.id.clone();
                let sub = if r.preview.is_empty() { basename(&r.s.cwd) } else { r.preview.clone() };
                table = table.child(
                    div()
                        .id(SharedString::from(format!("row-{}", r.s.id)))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .px(px(10.))
                        .py(px(4.))
                        .when(i + 1 < n, |d| d.border_b_1().border_color(theme::border()))
                        .hover(|s| s.bg(theme::surface_light()))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.board.open_id = Some(id.clone());
                            cx.notify();
                        }))
                        .child(div().w(px(8.)).flex_none().flex().justify_center().child(div().size(px(6.)).rounded_full().bg(dot)))
                        .child(div().w(px(110.)).flex_none().min_w_0().child(project_chip(project)))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_baseline()
                                .gap(px(8.))
                                .child(
                                    div()
                                        .flex_none()
                                        .max_w(relative(0.55))
                                        .truncate()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme::zinc_200())
                                        .child(r.s.name.clone()),
                                )
                                .child(div().min_w_0().truncate().text_size(px(11.)).text_color(theme::zinc_500()).child(sub)),
                        )
                        .child(
                            div()
                                .w(px(badge_w))
                                .flex_none()
                                .flex()
                                .when(r.qa.0 != Tone::None, |d| d.child(qa_badge(r.qa.0, &r.qa.1))),
                        )
                        .child(div().w(px(84.)).flex_none().child(pr_chip(&r.prs)))
                        .child(div().w(px(44.)).flex_none().flex().justify_end().text_size(px(11.)).text_color(theme::zinc_600()).child(r.ago.clone())),
                );
            }
            out = out.child(
                div()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .px(px(4.))
                            .pt(px(12.))
                            .pb(px(6.))
                            .child(
                                div()
                                    .size(px(18.))
                                    .rounded(px(4.))
                                    .bg(meta.chip_bg)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icon(meta.glyph, 11., meta.color)),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(if meta.alert { meta.color } else { theme::zinc_400() })
                                    .child(meta.name.to_uppercase()),
                            )
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .rounded_full()
                                    .px(px(8.))
                                    .py(px(1.))
                                    .bg(theme::surface_lighter())
                                    .text_color(theme::zinc_400())
                                    .child(n.to_string()),
                            ),
                    )
                    .child(table),
            );
        }
        out
    }

    fn render_board_drawer(&self, r: &Row, order: Vec<String>, cx: &mut Context<Self>) -> impl IntoElement {
        let id = r.s.id.clone();
        let step = move |d: isize| {
            let order = order.clone();
            let id = id.clone();
            move |this: &mut CodibyApp, _: &ClickEvent, _: &mut Window, cx: &mut Context<CodibyApp>| {
                if order.is_empty() {
                    return;
                }
                let i = order.iter().position(|x| *x == id).unwrap_or(0) as isize;
                let n = order.len() as isize;
                this.board.open_id = Some(order[((i + d + n) % n) as usize].clone());
                cx.notify();
            }
        };
        let icon_btn = |eid: &'static str, glyph: IconName| {
            div()
                .id(eid)
                .size(px(28.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(8.))
                .border_1()
                .border_color(theme::border())
                .bg(theme::surface_light())
                .hover(|s| s.bg(theme::surface_lighter()))
                .cursor_pointer()
                .child(icon(glyph, 14., theme::zinc_400()))
        };
        let meta_chip = |mono: bool| {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::zinc_400())
                .bg(theme::surface_light())
                .border_1()
                .border_color(theme::border())
                .rounded(px(6.))
                .px(px(8.))
                .py(px(4.))
                .when(mono, |d| d.font_family(theme::FONT_MONO))
        };
        let section = |glyph: IconName, title: &'static str| {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(px(10.5))
                .font_weight(FontWeight::BOLD)
                .text_color(theme::zinc_600())
                .mb(px(10.))
                .child(icon(glyph, 12., theme::zinc_600()))
                .child(title.to_uppercase())
        };
        let kv = |k: &'static str, v: String, mono: bool, last: bool| {
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .px(px(14.))
                .py(px(10.))
                .when(!last, |d| d.border_b_1().border_color(theme::border()))
                .child(div().flex_none().text_color(theme::zinc_500()).child(k))
                .child(
                    div()
                        .ml_auto()
                        .min_w_0()
                        .truncate()
                        .text_color(theme::zinc_300())
                        .when(mono, |d| d.font_family(theme::FONT_MONO).text_size(px(11.5)))
                        .child(v),
                )
        };

        let (hero_border, hero_bg, hero_fg) = match r.qa.0 {
            Tone::Pass => (alpha(theme::emerald_500(), 0.25), alpha(theme::emerald_500(), 0.07), theme::emerald_400()),
            Tone::Open => (alpha(theme::sky_500(), 0.22), alpha(theme::sky_500(), 0.07), theme::sky_400()),
            Tone::Closed => (alpha(theme::zinc_500_v4(), 0.25), theme::surface_light(), theme::zinc_400()),
            Tone::None => (theme::border(), theme::surface_light(), theme::zinc_400()),
        };
        let across = if r.prs.len() > 1 { format!(" ({} PRs)", r.prs.len()) } else { String::new() };
        let hero_label = match (r.qa.0, &r.pr) {
            (Tone::Pass, _) => format!("Approved & merged{across}"),
            (Tone::Open, Some(p)) => format!("In review — PR #{} open{across}", p.number),
            (Tone::Open, None) => format!("In review{across}"),
            (Tone::Closed, Some(p)) => format!("PR #{} closed{across}", p.number),
            (Tone::Closed, None) => format!("Session closed{across}"),
            (Tone::None, _) => "No PR opened yet — work in progress".into(),
        };
        let open_id = r.s.id.clone();
        let mut chips = div().flex().flex_wrap().items_center().gap(px(8.));
        for p in &r.prs {
            chips = chips.child(meta_chip(false).child(icon(IconName::GitPullRequest, 11., theme::zinc_400())).child(format!("#{}", p.number)));
        }
        if !r.branch.is_empty() {
            chips = chips.child(meta_chip(true).child(icon(IconName::GitBranch, 11., theme::zinc_400())).child(r.branch.clone()));
        }
        if let Some(m) = r.s.model.as_deref().filter(|m| !m.is_empty()) {
            chips = chips.child(meta_chip(false).child(m.trim_start_matches("claude-").to_owned()));
        }
        if !r.s.cwd.is_empty() {
            chips = chips.child(meta_chip(true).child(basename(&r.s.cwd)));
        }
        let mut hero = div()
            .rounded(px(12.))
            .border_1()
            .border_color(hero_border)
            .bg(hero_bg)
            .px(px(14.))
            .py(px(12.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .text_size(px(13.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(hero_fg)
                    .child(icon(if r.qa.0 == Tone::Pass { IconName::CircleCheck } else { IconName::GitPullRequest }, 15., hero_fg))
                    .child(hero_label),
            );
        for p in &r.prs {
            let title = if p.title.is_empty() { format!("Open PR #{}", p.number) } else { p.title.clone() };
            let label = match &p.repo {
                Some(repo) => format!("{repo} · {title}"),
                None => title,
            };
            hero = hero.child(
                div()
                    .mt(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(11.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::sky_400())
                    .child(icon(IconName::ExternalLink, 12., theme::sky_400()))
                    .child(div().min_w_0().truncate().child(label)),
            );
        }
        hero = hero.child(
            div()
                .mt(px(8.))
                .text_size(px(11.))
                .line_height(relative(1.625))
                .text_color(theme::zinc_500())
                .child("CI check status isn't wired yet — once a /session-review-status endpoint lands, per-check ✓/✕ shows here."),
        );
        let left_off = if r.preview.is_empty() {
            div().text_color(theme::zinc_500()).child("No messages captured for this session yet.")
        } else {
            div()
                .child(div().text_color(theme::zinc_500()).child(format!("{} · last message", if r.ago.is_empty() { "recently".into() } else { format!("{} ago", r.ago) })))
                .child(div().mt(px(6.)).child(r.preview.clone()))
        };
        let ago = if r.ago.is_empty() { "—".to_owned() } else { format!("{} ago", r.ago) };

        div()
            .absolute()
            .inset_0()
            .child(
                div()
                    .id("board-scrim")
                    .absolute()
                    .inset_0()
                    .bg(theme::scrim())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.board.open_id = None;
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .id("board-drawer")
                    .occlude()
                    .absolute()
                    .top_0()
                    .right_0()
                    .bottom_0()
                    .w(px(460.))
                    .bg(theme::surface())
                    .border_l_1()
                    .border_color(theme::border())
                    .shadow_2xl()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .px(px(18.))
                            .pt(px(16.))
                            .pb(px(14.))
                            .border_b_1()
                            .border_color(theme::border())
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.))
                                    .mb(px(12.))
                                    .child(icon_btn("drawer-prev", IconName::ChevronLeft).on_click(cx.listener(step(-1))))
                                    .child(icon_btn("drawer-next", IconName::ChevronRight).on_click(cx.listener(step(1))))
                                    .child(div().ml(px(4.)).child(live_dot(r.live)))
                                    .child(div().ml_auto().child(icon_btn("drawer-close", IconName::X).on_click(cx.listener(|this, _, _, cx| {
                                        this.board.open_id = None;
                                        cx.notify();
                                    })))),
                            )
                            .child(
                                div()
                                    .text_size(px(17.))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(theme::zinc_100())
                                    .line_height(relative(1.25))
                                    .mb(px(10.))
                                    .child(r.s.name.clone()),
                            )
                            .child(chips),
                    )
                    .child(
                        div()
                            .id("drawer-body")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .px(px(18.))
                            .py(px(16.))
                            .child(div().mb(px(20.)).child(section(IconName::CircleCheck, "QA & Review")).child(hero))
                            .child(
                                div().mb(px(20.)).child(section(IconName::Clock, "Where it left off")).child(
                                    div()
                                        .rounded(px(12.))
                                        .border_1()
                                        .border_color(theme::border())
                                        .bg(theme::surface_light())
                                        .px(px(14.))
                                        .py(px(12.))
                                        .text_size(px(13.))
                                        .line_height(relative(1.625))
                                        .text_color(theme::zinc_300())
                                        .child(left_off),
                                ),
                            )
                            .child(
                                div().mb(px(20.)).child(section(IconName::MessageSquare, "Session")).child(
                                    div()
                                        .rounded(px(12.))
                                        .border_1()
                                        .border_color(theme::border())
                                        .bg(theme::surface_light())
                                        .text_size(px(12.5))
                                        .child(kv("Last activity", ago, false, false))
                                        .child(kv("Status", if r.s.status == "archived" { "Closed".into() } else { "Open".into() }, false, false))
                                        .child(kv("Folder", if r.s.cwd.is_empty() { "—".into() } else { r.s.cwd.clone() }, true, r.branch.is_empty()))
                                        .when(!r.branch.is_empty(), |d| d.child(kv("Branch", r.branch.clone(), true, true))),
                                ),
                            ),
                    )
                    .child(
                        div()
                            .px(px(18.))
                            .py(px(12.))
                            .border_t_1()
                            .border_color(theme::border())
                            .flex()
                            .gap(px(10.))
                            .child(
                                div()
                                    .id("drawer-open-session")
                                    .flex_1()
                                    .h(px(38.))
                                    .rounded(px(8.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .gap(px(8.))
                                    .bg(theme::indigo_400())
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::base())
                                    .cursor_pointer()
                                    .child(icon(IconName::ArrowRight, 14., theme::base()))
                                    .child("Open session")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.board.open_id = None;
                                        this.open_session(open_id.clone(), cx);
                                    })),
                            )
                            .when_some(r.pr.clone(), |d, pr| {
                                d.child(
                                    div()
                                        .id("drawer-open-pr")
                                        .h(px(38.))
                                        .px(px(14.))
                                        .rounded(px(8.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .gap(px(8.))
                                        .bg(theme::surface_light())
                                        .border_1()
                                        .border_color(theme::border())
                                        .hover(|s| s.bg(theme::surface_lighter()))
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme::zinc_200())
                                        .cursor_pointer()
                                        .child(icon(IconName::GitPullRequest, 14., theme::zinc_200()))
                                        .child("PR")
                                        .on_click(move |_, _, cx| cx.open_url(&pr.url)),
                                )
                            }),
                    ),
            )
    }
}

fn live_dot(live: (LiveKey, &'static str)) -> Div {
    let c = match live.0 {
        LiveKey::Run => theme::emerald_400(),
        LiveKey::Wait => theme::amber_400(),
        LiveKey::Idle => theme::zinc_500(),
    };
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(px(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(c)
        .child(div().size(px(6.)).rounded_full().bg(c))
        .child(live.1)
}

fn qa_colors(tone: Tone) -> (Rgba, Rgba, Rgba) {
    match tone {
        Tone::Pass => (alpha(theme::emerald_500(), 0.1), theme::emerald_400(), alpha(theme::emerald_500(), 0.2)),
        Tone::Open => (alpha(theme::sky_500(), 0.1), theme::sky_400(), alpha(theme::sky_500(), 0.2)),
        Tone::Closed => (alpha(theme::zinc_500_v4(), 0.1), theme::zinc_400(), alpha(theme::zinc_500_v4(), 0.25)),
        Tone::None => (theme::surface_lighter(), theme::zinc_500(), theme::border()),
    }
}

fn qa_badge(tone: Tone, label: &str) -> Div {
    let (bg, fg, border) = qa_colors(tone);
    let glyph = match tone {
        Tone::Pass => IconName::CircleCheck,
        Tone::Open | Tone::Closed => IconName::GitPullRequest,
        Tone::None => IconName::Circle,
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .line_height(px(16.5))
        .px(px(8.))
        .py(px(3.))
        .rounded(px(6.))
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_color(fg)
        .child(icon(glyph, 11., fg))
        .child(label.to_owned())
}

/// Rendered width of a `qa_badge`: 8+11+6+text+8 plus the 1px borders. Geist
/// SemiBold 11px averages ~6.6px per glyph.
fn badge_width(label: &str) -> f32 {
    35. + label.chars().count() as f32 * 6.6
}

fn pr_chip(prs: &[PrLink]) -> Div {
    let Some(pr) = primary_pr(prs) else {
        return div().text_size(px(10.5)).font_family(theme::FONT_MONO).text_color(theme::zinc_600()).child("—");
    };
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(px(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .font_family(theme::FONT_MONO)
        .text_color(theme::zinc_400())
        .child(icon(IconName::GitPullRequest, 11., theme::zinc_400()))
        .child(format!("#{}", pr.number))
        .when(prs.len() > 1, |d| d.child(div().text_color(theme::zinc_600()).child(format!("+{}", prs.len() - 1))))
}

fn project_chip(project: Option<&tree::Project>) -> Div {
    let Some(p) = project else {
        return div().text_size(px(10.5)).text_color(theme::zinc_600()).child("—");
    };
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .min_w_0()
        .text_size(px(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme::zinc_400())
        .child(div().size(px(8.)).flex_none().rounded(px(2.)).bg(rgb(hex_of(p.color.as_deref()))))
        .child(div().min_w_0().truncate().child(p.name.clone()))
}
