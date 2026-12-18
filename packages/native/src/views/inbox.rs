//! The Inbox (`components/Inbox.tsx` + `lib/inbox.ts`): stored items from the
//! bridge (Slack, pull requests) plus rows derived live from session state,
//! grouped by what they ask of you. Left: the list with source tabs. Right:
//! the selected row — a live session with its composer, a Slack conversation
//! with a reply box, or a pull request — and the hand-off to an agent.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::component::text::TextView;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{ago, initials, local_time, mix, model_label, person_color, plain_preview};
use crate::api::{self, SessionInfo};
use crate::app::{CodibyApp, now_ms};
use crate::chat::{assistant_text, markdown_style, render_message_in_list, thought_row_in_list};
use crate::model::NavView;
use crate::theme;
use crate::ui::icon;

// ── data ────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct InboxItem {
    pub id: String,
    pub source: String,
    pub kind: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub context: serde_json::Map<String, Value>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default, rename = "occurredAt")]
    pub occurred_at: f64,
    #[serde(default, rename = "readAt")]
    pub read_at: Option<f64>,
    #[serde(default, rename = "doneAt")]
    pub done_at: Option<f64>,
}

impl InboxItem {
    fn ctx_str(&self, k: &str) -> String {
        match self.context.get(k) {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Null) | None => String::new(),
            Some(v) => v.to_string(),
        }
    }
    fn ctx_num(&self, k: &str) -> Option<f64> {
        self.context.get(k).and_then(Value::as_f64)
    }
    /// `slackConnectionOf`.
    fn connection(&self) -> String {
        self.context.get("connectionId").and_then(Value::as_str).unwrap_or("default").to_owned()
    }
    fn agent_session(&self) -> Option<String> {
        self.context.get("sessionId").and_then(Value::as_str).map(str::to_owned)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Source {
    Session,
    Slack,
    Pr,
}

impl Source {
    fn label(self) -> &'static str {
        match self {
            Source::Session => "Session",
            Source::Slack => "Slack",
            Source::Pr => "Pull request",
        }
    }
    fn color(self) -> Rgba {
        match self {
            Source::Session => theme::ib_k_session(),
            Source::Slack => theme::ib_k_slack(),
            Source::Pr => theme::ib_k_pr(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Bucket {
    Finished,
    Working,
    Progress,
    Decision,
    Broke,
    Read,
}

/// `BUCKETS`, in display order.
const BUCKETS: [(Bucket, &str); 6] = [
    (Bucket::Finished, "Sessions finished"),
    (Bucket::Working, "Working"),
    (Bucket::Progress, "With an agent"),
    (Bucket::Decision, "Needs a decision"),
    (Bucket::Broke, "Something broke"),
    (Bucket::Read, "To read"),
];

fn bucket_order(b: Bucket) -> usize {
    BUCKETS.iter().position(|(k, _)| *k == b).unwrap_or(0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tone {
    Plain,
    Warn,
    Err,
    Ok,
    Live,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RowStatus {
    Wait,
    Err,
    Ok,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AgentPhase {
    Working,
    Waiting,
    Finished,
    Idle,
    Gone,
}

#[derive(Clone, Debug)]
pub(crate) struct AgentState {
    pub session_id: String,
    pub name: String,
    pub state: AgentPhase,
    pub preview: String,
}

#[derive(Clone, Debug)]
pub(crate) struct Row {
    pub id: String,
    pub source: Source,
    pub bucket: Bucket,
    pub title: String,
    pub where_: String,
    pub body: String,
    pub tag: Option<(&'static str, Tone)>,
    pub person: Option<String>,
    pub status: Option<RowStatus>,
    pub at: f64,
    pub unread: bool,
    pub session_id: Option<String>,
    pub item: Option<InboxItem>,
    pub agent: Option<AgentState>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tab {
    All,
    Session,
    Slack,
    Pr,
}

const TABS: [(Tab, &str); 4] = [(Tab::All, "All"), (Tab::Session, "Sessions"), (Tab::Slack, "Slack"), (Tab::Pr, "Pull requests")];

impl Tab {
    fn matches(self, s: Source) -> bool {
        matches!((self, s), (Tab::All, _) | (Tab::Session, Source::Session) | (Tab::Slack, Source::Slack) | (Tab::Pr, Source::Pr))
    }
    fn source(self) -> Option<Source> {
        match self {
            Tab::All => None,
            Tab::Session => Some(Source::Session),
            Tab::Slack => Some(Source::Slack),
            Tab::Pr => Some(Source::Pr),
        }
    }
}

/// A project as the Inbox needs it: where an agent starts, which GitHub orgs
/// its pull requests come from.
#[derive(Clone, Debug)]
pub(crate) struct ProjectDef {
    pub id: String,
    pub name: String,
    pub folders: Vec<String>,
    pub github_orgs: Vec<String>,
}

pub(crate) fn parse_projects(prefs: &Value) -> Vec<ProjectDef> {
    let mut out: Vec<ProjectDef> = prefs
        .get("projects")
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .filter_map(|(id, v)| {
                    let name = v.get("name")?.as_str()?.trim().to_owned();
                    let folders = v
                        .get("folders")
                        .and_then(Value::as_array)
                        .map(|a| a.iter().filter(|f| f.get("remoteId").is_none_or(Value::is_null)).filter_map(|f| f.get("path")?.as_str().map(str::to_owned)).collect())
                        .unwrap_or_default();
                    let github_orgs = v
                        .get("githubOrgs")
                        .and_then(Value::as_array)
                        .map(|a| a.iter().filter_map(|o| o.as_str().map(str::to_owned)).collect())
                        .unwrap_or_default();
                    Some(ProjectDef { id: id.clone(), name, folders, github_orgs })
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort_by_key(|p| p.name.to_lowercase());
    out
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct SlackReaction {
    pub name: String,
    #[serde(default)]
    pub count: u32,
    #[serde(default)]
    pub mine: bool,
    #[serde(default)]
    pub unicode: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct SlackMsg {
    #[serde(default)]
    pub avatar: Option<String>,
    #[serde(default)]
    pub user: Option<String>,
    #[serde(default)]
    pub name: String,
    pub ts: String,
    #[serde(default)]
    pub mine: bool,
    #[serde(default)]
    pub root: bool,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub markdown: Option<String>,
    #[serde(default)]
    pub reactions: Vec<SlackReaction>,
}

pub(crate) struct SlackThread {
    item_id: String,
    msgs: Option<Result<Vec<SlackMsg>, String>>,
}

#[derive(Clone)]
enum InboxListEntry {
    Empty(String),
    Header { bucket: Bucket, label: &'static str, count: usize, shut: bool },
    Row { row: Row, selected: bool },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum InlineRow {
    Top,
    Older(usize),
    Msg(usize),
    Thinking,
    Partial,
    Loading,
    Bottom,
}

#[derive(Default)]
struct InlineThreadCache {
    session: String,
    built: Option<(u64, usize, usize, bool, usize)>,
    body: Vec<InlineRow>,
    body_keys: Vec<u64>,
    rows: Vec<InlineRow>,
    keys: Vec<u64>,
    env: crate::markdown::ThreadEnv,
}

pub(crate) struct InboxState {
    pub items: Vec<InboxItem>,
    pub tab: Tab,
    pub selected: Option<String>,
    pub collapsed: HashSet<Bucket>,
    pub projects: Vec<ProjectDef>,
    /// Row id → project picked for its agent.
    pub project_pick: HashMap<String, String>,
    /// Any Slack connection up (`slackOff` is its negation).
    pub slack_up: bool,
    pub thread: Option<SlackThread>,
    pub reply: Entity<TextareaState>,
    pub sending: bool,
    pub declining: bool,
    /// The session row shown live on the right (subscribed with history).
    pub inline_session: Option<String>,
    /// How many of the inline session's latest messages are drawn.
    pub visible_messages: usize,
    last_selected: Option<String>,
    rows_list: ListState,
    rows_entries: RefCell<Vec<InboxListEntry>>,
    rows_keys: RefCell<Vec<u64>>,
    rows_now: Cell<f64>,
    inline_list: ListState,
    inline_cache: RefCell<InlineThreadCache>,
}

impl InboxState {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<CodibyApp>) -> (Self, Subscription) {
        let reply = cx.new(|cx| TextareaState::new(window, cx).placeholder("Reply in thread…").auto_grow(1, 6));
        let sub = cx.subscribe_in(&reply, window, |this: &mut CodibyApp, _, ev: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { secondary: true, .. } = ev {
                this.inbox_send_reply(window, cx);
            }
        });
        let inline_list = ListState::new(0, ListAlignment::Top, px(600.));
        inline_list.set_follow_mode(FollowMode::Tail);
        let state = Self {
            items: Vec::new(),
            tab: Tab::All,
            selected: None,
            collapsed: HashSet::new(),
            projects: Vec::new(),
            project_pick: HashMap::new(),
            slack_up: true,
            thread: None,
            reply,
            sending: false,
            declining: false,
            inline_session: None,
            visible_messages: 200,
            last_selected: None,
            rows_list: ListState::new(0, ListAlignment::Top, px(240.)),
            rows_entries: RefCell::new(Vec::new()),
            rows_keys: RefCell::new(Vec::new()),
            rows_now: Cell::new(0.),
            inline_list,
            inline_cache: RefCell::new(InlineThreadCache::default()),
        };
        (state, sub)
    }
}

const AGENT_TAG: fn(AgentPhase) -> (&'static str, Tone) = |s| match s {
    AgentPhase::Working => ("Agent working", Tone::Live),
    AgentPhase::Waiting => ("Agent needs you", Tone::Warn),
    AgentPhase::Finished => ("Agent finished", Tone::Ok),
    AgentPhase::Idle => ("With an agent", Tone::Plain),
    AgentPhase::Gone => ("Session closed", Tone::Plain),
};

/// `itemRow`.
fn item_row(item: &InboxItem) -> Row {
    let unread = item.read_at.is_none();
    let base = Row {
        id: item.id.clone(),
        source: Source::Pr,
        bucket: Bucket::Decision,
        title: item.title.clone(),
        where_: String::new(),
        body: item.body.clone(),
        tag: None,
        person: None,
        status: None,
        at: item.occurred_at,
        unread,
        session_id: None,
        item: Some(item.clone()),
        agent: None,
    };
    if item.source == "slack" {
        let where_ = item.context.get("where").and_then(Value::as_str).unwrap_or("Slack").to_owned();
        let in_thread = item.context.get("inThread").is_some_and(truthy);
        let what = match item.kind.as_str() {
            "dm" => "",
            "mention" if in_thread => " · mention in thread",
            "mention" => " · mention",
            _ => " · reply in your thread",
        };
        return Row {
            source: Source::Slack,
            bucket: if item.kind == "dm" { Bucket::Read } else { Bucket::Decision },
            where_: format!("{where_}{what}"),
            person: Some(initials(&item.title)),
            ..base
        };
    }
    let repo = item.ctx_str("repo").rsplit('/').next().unwrap_or("").to_owned();
    let number = item.ctx_str("number");
    if item.kind == "checks_failing" {
        return Row {
            bucket: Bucket::Broke,
            where_: format!("{repo} #{number} · yours"),
            status: Some(RowStatus::Err),
            tag: Some(("Checks failing", Tone::Err)),
            ..base
        };
    }
    let author = item.ctx_str("author");
    Row {
        where_: format!("{repo} #{number} · review requested"),
        person: (!author.is_empty()).then(|| initials(&author)),
        ..base
    }
}

/// `longAgo`: "3 days ago", "4 months ago".
fn long_ago(ts: f64, now: f64) -> String {
    let d = ((now - ts) / 86_400_000.).max(0.);
    if d < 1. {
        "today".into()
    } else if d < 2. {
        "yesterday".into()
    } else if d < 30. {
        format!("{} days ago", d as i64)
    } else if d < 365. {
        format!("{} month{} ago", (d / 30.) as i64, if d < 60. { "" } else { "s" })
    } else {
        format!("{} year{} ago", (d / 365.) as i64, if d < 730. { "" } else { "s" })
    }
}

/// Slack Markdown → what the text view can show: custom emoji images become
/// their `:name:`, people mentioned keep their name in bold.
fn slack_markdown(md: &str) -> String {
    use regex::Regex;
    use std::sync::LazyLock;
    static EMOJI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"!\[(:[^\]]+:)\]\([^)]+\)").unwrap());
    static USER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[(@[^\]]+)\]\(slack-user:[^)]+\)").unwrap());
    let s = EMOJI.replace_all(md, "$1");
    USER.replace_all(&s, "**$1**").into_owned()
}

fn hm(ts: &str) -> String {
    let secs = ts.split('.').next().and_then(|s| s.parse::<i64>().ok()).unwrap_or(0);
    let t = local_time(secs);
    let (h12, ampm) = match t.hour {
        0 => (12, "AM"),
        1..=11 => (t.hour, "AM"),
        12 => (12, "PM"),
        h => (h - 12, "PM"),
    };
    format!("{h12:02}:{:02} {ampm}", t.min)
}

/// JavaScript truthiness for a context value.
fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

// ── state & actions ─────────────────────────────────────────────────────────

impl CodibyApp {
    /// `GET /inbox` and the Slack connection state.
    pub(crate) fn inbox_load(&mut self, cx: &mut Context<Self>) {
        let port = api::server_port();
        cx.spawn(async move |this, cx| {
            let (items, slack) = cx
                .background_executor()
                .spawn(async move { (api::get_json(port, "/inbox"), api::get_json(port, "/integrations/slack")) })
                .await;
            let _ = this.update(cx, |this, cx| {
                match items.and_then(|v| Ok(serde_json::from_value::<Vec<InboxItem>>(v)?)) {
                    Ok(list) => this.inbox.items = list,
                    Err(e) => eprintln!("codiby: inbox: {e}"),
                }
                if let Ok(s) = slack {
                    this.inbox.slack_up = s
                        .get("connections")
                        .and_then(Value::as_object)
                        .is_some_and(|m| m.values().any(|c| matches!(c.get("state").and_then(Value::as_str), Some("connected" | "connecting"))));
                }
                let urls: Vec<String> = this.inbox.items.iter().filter_map(|i| i.context.get("avatar")?.as_str().map(str::to_owned)).collect();
                this.want_avatars(urls, cx);
                this.views_sync(cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn inbox_raw_frame(&mut self, kind: &str, frame: &Value, cx: &mut Context<Self>) {
        match kind {
            "inbox_item" => {
                let Some(item) = frame.get("item").and_then(|v| serde_json::from_value::<InboxItem>(v.clone()).ok()) else { return };
                self.inbox.items.retain(|i| i.id != item.id);
                if let Some(url) = item.context.get("avatar").and_then(Value::as_str) {
                    self.want_avatars([url.to_owned()], cx);
                }
                self.inbox.items.insert(0, item);
            }
            "inbox_removed" => {
                if let Some(id) = frame.get("id").and_then(Value::as_str) {
                    self.inbox.items.retain(|i| i.id != id);
                }
            }
            "slack_message" => {
                // A new message in the open conversation: reload it.
                let open = self.inbox.thread.as_ref().map(|t| t.item_id.clone());
                if let Some(item) = open.and_then(|id| self.inbox.items.iter().find(|i| i.id == id).cloned()) {
                    if frame.get("channel").and_then(Value::as_str) == Some(item.ctx_str("channel").as_str()) {
                        self.inbox_load_thread(&item, false, cx);
                    }
                }
            }
            _ => {}
        }
    }

    fn last_message_at(&self, s: &SessionInfo) -> f64 {
        let last = self
            .chats
            .get(&s.id)
            .and_then(|c| c.messages.iter().rev().find(|m| m.role != "system" && m.timestamp > 0.))
            .map(|m| m.timestamp)
            .unwrap_or(0.);
        last.max(s.updated_at)
    }

    /// The newest real line of a session (no system notes, tools or thinking).
    fn last_message(&self, id: &str) -> Option<String> {
        let c = self.chats.get(id)?;
        c.messages
            .iter()
            .rev()
            .filter(|m| m.role != "system" && !m.is_tool_result && m.tool_name.is_none() && !m.is_thinking)
            .map(|m| m.text().trim().to_owned())
            .find(|t| !t.is_empty())
    }

    fn last_preview(&self, id: &str) -> String {
        let t = self.last_message(id).unwrap_or_default();
        let one: String = t.split_whitespace().collect::<Vec<_>>().join(" ");
        one.chars().take(160).collect()
    }

    /// `describe`: `code · Opus 5.5`.
    fn describe(&self, s: &SessionInfo) -> String {
        let group = self.prefs.as_ref().and_then(|p| p.map.get(&s.id).and_then(|g| p.groups.get(g)).map(|g| g.name.clone()));
        let where_ = group.unwrap_or_else(|| s.cwd.rsplit(['/', '\\']).find(|p| !p.is_empty()).unwrap_or(&s.cwd).to_owned());
        let model = s.model.clone().filter(|m| !m.is_empty()).or_else(|| s.provider_default_model.clone().filter(|m| !m.is_empty()));
        let provider = match s.provider.as_str() {
            "codex" => "Codex",
            "opencode" => "OpenCode",
            _ => "Claude",
        };
        format!("{where_} · {}", model.map(|m| model_label(Some(&m))).unwrap_or_else(|| provider.into()))
    }

    fn agent_of(&self, sid: &str) -> AgentState {
        let preview = self.last_preview(sid);
        match self.sessions.iter().find(|s| s.id == sid) {
            Some(s) if s.status == "open" => {
                let state = if self.activity.permission.contains(sid) {
                    AgentPhase::Waiting
                } else if self.is_streaming(sid) || s.runtime_status == "starting" {
                    AgentPhase::Working
                } else if self.activity.awaiting.contains(sid) {
                    AgentPhase::Finished
                } else {
                    AgentPhase::Idle
                };
                AgentState { session_id: sid.into(), name: s.name.clone(), state, preview }
            }
            other => AgentState {
                session_id: sid.into(),
                name: other.map(|s| s.name.clone()).unwrap_or_else(|| "Agent session".into()),
                state: AgentPhase::Gone,
                preview,
            },
        }
    }

    /// `buildInboxRows`: every row, bucket by bucket, newest first in each.
    pub(crate) fn inbox_rows(&self) -> Vec<Row> {
        let open: Vec<&InboxItem> = self.inbox.items.iter().filter(|i| i.done_at.is_none()).collect();
        let handled: HashSet<String> = open.iter().filter_map(|i| i.agent_session()).collect();
        let mut rows: Vec<Row> = open
            .iter()
            .map(|i| {
                let row = item_row(i);
                match i.agent_session() {
                    Some(sid) => {
                        let agent = self.agent_of(&sid);
                        Row {
                            bucket: Bucket::Progress,
                            tag: Some(AGENT_TAG(agent.state)),
                            status: match agent.state {
                                AgentPhase::Waiting => Some(RowStatus::Wait),
                                AgentPhase::Finished => Some(RowStatus::Ok),
                                _ => None,
                            },
                            unread: matches!(agent.state, AgentPhase::Finished | AgentPhase::Waiting),
                            agent: Some(agent),
                            ..row
                        }
                    }
                    None => row,
                }
            })
            .collect();
        for s in self.open_sessions() {
            if handled.contains(&s.id) {
                continue;
            }
            let body = plain_preview(&self.last_preview(&s.id));
            let base = Row {
                id: format!("session:{}", s.id),
                source: Source::Session,
                bucket: Bucket::Finished,
                title: s.name.clone(),
                where_: self.describe(s),
                body,
                tag: None,
                person: None,
                status: None,
                at: self.last_message_at(s),
                unread: true,
                session_id: Some(s.id.clone()),
                item: None,
                agent: None,
            };
            let a = &self.activity;
            let row = if a.permission.contains(&s.id) {
                Row { bucket: Bucket::Decision, status: Some(RowStatus::Wait), tag: Some(("Needs approval", Tone::Warn)), ..base }
            } else if self.is_streaming(&s.id) {
                Row { bucket: Bucket::Working, unread: false, tag: Some(("Working", Tone::Live)), ..base }
            } else if a.interrupted.contains(&s.id) {
                Row { bucket: Bucket::Broke, status: Some(RowStatus::Err), tag: Some(("Interrupted", Tone::Err)), ..base }
            } else if a.awaiting.contains(&s.id) {
                Row { bucket: Bucket::Finished, status: Some(RowStatus::Ok), tag: Some(("Turn finished", Tone::Plain)), ..base }
            } else {
                continue;
            };
            rows.push(row);
        }
        rows.sort_by(|a, b| bucket_order(a.bucket).cmp(&bucket_order(b.bucket)).then(b.at.total_cmp(&a.at)));
        rows
    }

    /// The badge on the sidebar's Inbox chip (`inboxCount={inboxRows.length}`).
    /// Counts the rows `inbox_rows` would build without building them: the
    /// sidebar draws this every frame, and the rows' previews are not cheap.
    pub(crate) fn inbox_count(&self) -> usize {
        let open: Vec<&InboxItem> = self.inbox.items.iter().filter(|i| i.done_at.is_none()).collect();
        let handled: HashSet<String> = open.iter().filter_map(|i| i.agent_session()).collect();
        let a = &self.activity;
        let sessions = self
            .open_sessions()
            .into_iter()
            .filter(|s| !handled.contains(&s.id))
            .filter(|s| a.permission.contains(&s.id) || self.is_streaming(&s.id) || a.interrupted.contains(&s.id) || a.awaiting.contains(&s.id))
            .count();
        open.len() + sessions
    }

    /// Keeps a selection while there is something to select, marks a stored
    /// item read when it's opened, and loads what the detail shows.
    pub(crate) fn inbox_sync(&mut self, cx: &mut Context<Self>) {
        let rows = self.inbox_rows();
        let tab = self.inbox.tab;
        let current = self.inbox.selected.as_ref().and_then(|id| rows.iter().find(|r| &r.id == id)).cloned();
        let current = match current {
            Some(c) => Some(c),
            None => {
                let first = rows.iter().find(|r| tab.matches(r.source)).cloned();
                if let Some(f) = &first {
                    self.inbox.selected = Some(f.id.clone());
                }
                first
            }
        };
        let changed = current.as_ref().map(|r| r.id.clone()) != self.inbox.last_selected;
        if !changed {
            return;
        }
        self.inbox.last_selected = current.as_ref().map(|r| r.id.clone());
        self.inbox.visible_messages = 200;
        self.inbox.declining = false;
        let Some(row) = current else { return };
        // Read on open.
        if let Some(item) = row.item.as_ref().filter(|_| row.unread) {
            if let Some(i) = self.inbox.items.iter_mut().find(|i| i.id == item.id) {
                i.read_at = Some(now_ms());
            }
            self.inbox_post(format!("/inbox/{}/read", enc(&item.id)), json!({}), cx);
        }
        // The session shown live gets its history.
        let want = row.session_id.clone().filter(|_| row.source == Source::Session);
        if want != self.inbox.inline_session {
            if let Some(prev) = self.inbox.inline_session.take() {
                if self.active.as_deref() != Some(prev.as_str()) {
                    self.client_for(&prev).subscribe_lite(&prev);
                }
            }
            if let Some(id) = &want {
                self.client_for(id).subscribe(id);
                self.inbox.inline_list.set_follow_mode(FollowMode::Tail);
            }
            self.inbox.inline_session = want;
        }
        if row.source == Source::Slack {
            if let Some(item) = &row.item {
                self.inbox_load_thread(item, true, cx);
            }
        } else {
            self.inbox.thread = None;
        }
    }

    fn inbox_load_thread(&mut self, item: &InboxItem, reset: bool, cx: &mut Context<Self>) {
        let mut q = format!("channel={}&ts={}", enc(&item.ctx_str("channel")), enc(&item.ctx_str("ts")));
        let thread_ts = item.ctx_str("threadTs");
        if !thread_ts.is_empty() {
            q.push_str(&format!("&threadTs={}", enc(&thread_ts)));
        }
        let path = format!("/integrations/slack/{}/thread?{q}", enc(&item.connection()));
        if reset || self.inbox.thread.as_ref().is_none_or(|t| t.item_id != item.id) {
            self.inbox.thread = Some(SlackThread { item_id: item.id.clone(), msgs: None });
            self.inbox.reply.update(cx, |_, _| {});
        }
        let item_id = item.id.clone();
        let port = api::server_port();
        cx.spawn(async move |this, cx| {
            let res = cx.background_executor().spawn(async move { api::get_json(port, &path) }).await;
            let _ = this.update(cx, |this, cx| {
                let Some(t) = this.inbox.thread.as_mut().filter(|t| t.item_id == item_id) else { return };
                let parsed = res
                    .and_then(|v| Ok(serde_json::from_value::<Vec<SlackMsg>>(v)?))
                    .map_err(|e| e.to_string());
                if let Ok(list) = &parsed {
                    let urls: Vec<String> = list.iter().filter_map(|m| m.avatar.clone()).collect();
                    t.msgs = Some(parsed);
                    this.want_avatars(urls, cx);
                } else if t.msgs.is_none() {
                    t.msgs = Some(parsed);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn inbox_post(&self, path: String, body: Value, cx: &mut Context<Self>) {
        let port = api::server_port();
        cx.background_executor()
            .spawn(async move {
                if let Err(e) = api::send_json(port, "POST", &path, &body) {
                    eprintln!("codiby: POST {path}: {e}");
                }
            })
            .detach();
    }

    fn inbox_select(&mut self, id: String, cx: &mut Context<Self>) {
        self.inbox.selected = Some(id);
        self.inbox_sync(cx);
        cx.notify();
    }

    fn inbox_open_session(&mut self, id: String, cx: &mut Context<Self>) {
        self.inbox.inline_session = None;
        self.inbox.last_selected = None;
        self.open_session(id, cx);
        self.nav = NavView::Sessions;
        cx.notify();
    }

    /// `handleInboxDone`.
    fn inbox_done(&mut self, row: &Row, cx: &mut Context<Self>) {
        if let Some(item) = &row.item {
            self.inbox.items.retain(|i| i.id != item.id);
            self.inbox_post(format!("/inbox/{}/done", enc(&item.id)), json!({}), cx);
        } else if let Some(sid) = &row.session_id {
            match row.bucket {
                Bucket::Finished => {
                    self.activity.awaiting.remove(sid);
                }
                Bucket::Broke => {
                    self.activity.interrupted.remove(sid);
                }
                _ => return self.inbox_open_session(sid.clone(), cx),
            }
        }
        self.inbox_sync(cx);
        cx.notify();
    }

    fn inbox_archive(&mut self, sid: String, cx: &mut Context<Self>) {
        let port = api::server_port();
        cx.background_executor()
            .spawn(async move {
                if let Err(e) = api::send_json(port, "POST", &format!("/sessions/{sid}/update"), &json!({"status": "archived"})) {
                    eprintln!("codiby: archive: {e}");
                }
            })
            .detach();
    }

    fn inbox_decline(&mut self, row: &Row, cx: &mut Context<Self>) {
        let Some(item) = row.item.clone() else { return };
        self.inbox.declining = true;
        let port = api::server_port();
        let row = row.clone();
        cx.spawn(async move |this, cx| {
            let path = format!("/inbox/{}/decline-review", enc(&item.id));
            let res = cx.background_executor().spawn(async move { api::send_json(port, "POST", &path, &json!({})) }).await;
            let _ = this.update(cx, |this, cx| {
                this.inbox.declining = false;
                match res {
                    Ok(_) => this.inbox_done(&row, cx),
                    Err(e) => eprintln!("codiby: decline review: {e}"),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn inbox_send_reply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.inbox.reply.read(cx).value().trim().to_string();
        if text.is_empty() || self.inbox.sending {
            return;
        }
        let Some(item_id) = self.inbox.thread.as_ref().map(|t| t.item_id.clone()) else { return };
        let Some(item) = self.inbox.items.iter().find(|i| i.id == item_id).cloned() else { return };
        let is_dm = item.kind == "dm";
        let first_root = self
            .inbox
            .thread
            .as_ref()
            .and_then(|t| t.msgs.as_ref())
            .and_then(|r| r.as_ref().ok())
            .and_then(|m| m.first())
            .filter(|m| m.root)
            .map(|m| m.ts.clone());
        let thread_ts = item.ctx_str("threadTs");
        let target: Value = if !thread_ts.is_empty() {
            thread_ts.into()
        } else if is_dm {
            Value::Null
        } else {
            first_root.unwrap_or_else(|| item.ctx_str("ts")).into()
        };
        let body = json!({"channel": item.ctx_str("channel"), "threadTs": target, "text": text, "itemId": item.id});
        let path = format!("/integrations/slack/{}/reply", enc(&item.connection()));
        self.inbox.sending = true;
        let port = api::server_port();
        cx.spawn_in(window, async move |this, cx| {
            let res = cx.background_executor().spawn(async move { api::send_json(port, "POST", &path, &body) }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.inbox.sending = false;
                match res {
                    Ok(_) => this.inbox.reply.update(cx, |s, cx| s.set_value("", window, cx)),
                    Err(e) => eprintln!("codiby: slack reply: {e}"),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The project an item's agent starts in: a Slack item's own connection,
    /// a PR's org, or the one picked (default: the first).
    fn owner_project(&self, row: &Row) -> Option<ProjectDef> {
        let item = row.item.as_ref()?;
        match row.source {
            Source::Slack => self.inbox.projects.iter().find(|p| p.id == item.connection()).cloned(),
            Source::Pr => {
                let owner = item.ctx_str("repo").split('/').next().unwrap_or("").to_lowercase();
                self.inbox.projects.iter().find(|p| p.github_orgs.iter().any(|o| o.to_lowercase() == owner)).cloned()
            }
            Source::Session => None,
        }
    }

    fn agent_project(&self, row: &Row) -> Option<ProjectDef> {
        self.owner_project(row).or_else(|| {
            let pick = self.inbox.project_pick.get(&row.id);
            pick.and_then(|id| self.inbox.projects.iter().find(|p| &p.id == id)).or(self.inbox.projects.first()).cloned()
        })
    }

    /// `onHandToAgent`: start a session in the project's first folder with
    /// the prompt, and link it to the item so the row follows it.
    fn inbox_hand_off(&mut self, row: &Row, prompt: String, cx: &mut Context<Self>) {
        let Some(item) = row.item.clone() else { return };
        let Some(cwd) = self.agent_project(row).and_then(|p| p.folders.first().cloned()) else { return };
        let port = api::server_port();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move {
                    api::send_json(port, "POST", "/sessions", &json!({"cwd": cwd, "provider": "claude", "permissionMode": "default", "ungrouped": true}))
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let sid = match res.map(|v| v.get("id").and_then(Value::as_str).map(str::to_owned)) {
                    Ok(Some(sid)) => sid,
                    Ok(None) => return eprintln!("codiby: hand-off: no session id"),
                    Err(e) => return eprintln!("codiby: hand-off: {e}"),
                };
                this.client.subscribe_lite(&sid);
                this.activity.tracked.insert(sid.clone());
                this.client.send_message(&sid, &prompt);
                if let Some(i) = this.inbox.items.iter_mut().find(|i| i.id == item.id) {
                    i.context.insert("sessionId".into(), sid.clone().into());
                    i.context.insert("handedAt".into(), now_ms().into());
                }
                this.inbox_post(format!("/inbox/{}/link-session", enc(&item.id)), json!({"sessionId": sid}), cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// The session the composer talks to while the Inbox shows one inline.
    pub(crate) fn inbox_composer_target(&self) -> Option<String> {
        (self.nav == NavView::Inbox).then(|| self.inbox.inline_session.clone()).flatten()
    }
}

fn enc(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

// ── rendering ───────────────────────────────────────────────────────────────

fn icon_btn(id: impl Into<ElementId>, glyph: IconName) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(28.))
        .rounded(px(6.))
        .flex()
        .items_center()
        .justify_center()
        .text_color(theme::ib_mute())
        .hover(|s| s.bg(theme::surface_light()).text_color(theme::zinc_100()))
        .cursor_pointer()
        .child(icon(glyph, 15., theme::ib_mute()))
}

/// `.ib-btn`.
fn btn(id: impl Into<ElementId>, glyph: Option<IconName>, label: impl Into<SharedString>) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .h(px(28.))
        .px(px(10.))
        .rounded(px(7.))
        .border_1()
        .border_color(theme::border())
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(px(12.5))
        .text_color(theme::zinc_400())
        .whitespace_nowrap()
        .hover(|s| s.bg(theme::surface_light()))
        .cursor_pointer()
        .when_some(glyph, |d, g| d.child(icon(g, 14., theme::zinc_400())))
        .child(label.into())
}

/// `.ib-btn.acc`.
fn btn_acc(id: impl Into<ElementId>, glyph: IconName, label: impl Into<SharedString>, enabled: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .h(px(28.))
        .px(px(10.))
        .rounded(px(7.))
        .bg(theme::ib_k_session())
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(px(12.5))
        .text_color(gpui_kit::white())
        .whitespace_nowrap()
        .when(!enabled, |d| d.opacity(0.45))
        .when(enabled, |d| d.cursor_pointer())
        .child(icon(glyph, 14., gpui_kit::white()))
        .child(label.into())
}

/// `.ib-tag`.
fn tag(label: &'static str, tone: Tone) -> Div {
    let (fg, bd): (Rgba, Rgba) = match tone {
        Tone::Plain => (theme::zinc_400(), theme::border()),
        Tone::Warn => (theme::ib_warn(), mix(theme::ib_warn(), 0.35)),
        Tone::Err => (theme::ib_err(), mix(theme::ib_err(), 0.35)),
        Tone::Ok => (theme::ib_ok(), mix(theme::ib_ok(), 0.35)),
        Tone::Live => (theme::ib_k_session(), mix(theme::ib_k_session(), 0.35)),
    };
    div()
        .flex_none()
        .h(px(18.))
        .px(px(5.))
        .rounded(px(5.))
        .border_1()
        .border_color(bd)
        .flex()
        .items_center()
        .text_size(px(11.))
        .font_weight(FontWeight::NORMAL)
        .text_color(fg)
        .child(label)
}

impl CodibyApp {
    fn source_tile(&self, row: &Row) -> Div {
        let k = row.source.color();
        let glyph = match row.source {
            Source::Session => IconName::Bot,
            Source::Pr => IconName::GitPullRequest,
            Source::Slack if row.item.as_ref().is_some_and(|i| i.kind == "dm") => IconName::MessageCircle,
            Source::Slack => IconName::Hash,
        };
        let mut tile = div()
            .relative()
            .flex_none()
            .size(px(36.))
            .rounded(px(10.))
            .bg(mix(k, 0.16))
            .flex()
            .items_center()
            .justify_center()
            .child(icon(glyph, 17., k));
        if let Some(st) = row.status {
            let (bg, g) = match st {
                RowStatus::Wait => (theme::ib_warn(), IconName::Pause),
                RowStatus::Err => (theme::ib_err(), IconName::X),
                RowStatus::Ok => (theme::ib_ok(), IconName::Check),
            };
            tile = tile.child(
                div()
                    .absolute()
                    .right(px(-5.))
                    .bottom(px(-5.))
                    .size(px(20.))
                    .rounded_full()
                    .bg(bg)
                    .border_2()
                    .border_color(theme::surface())
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(g, 10., gpui_kit::white())),
            );
        } else if let Some(url) = row.item.as_ref().and_then(|i| i.context.get("avatar")).and_then(Value::as_str) {
            let who = div()
                .absolute()
                .right(px(-6.))
                .bottom(px(-6.))
                .size(px(22.))
                .rounded(px(7.))
                .border_2()
                .border_color(theme::surface())
                .overflow_hidden();
            tile = tile.child(match self.avatar(url) {
                Some(imgdata) => who.child(img(imgdata).size(px(18.)).rounded(px(5.)).object_fit(ObjectFit::Cover)),
                None => who.bg(theme::surface_light()),
            });
        } else if let Some(p) = &row.person {
            tile = tile.child(
                div()
                    .absolute()
                    .right(px(-6.))
                    .bottom(px(-6.))
                    .size(px(22.))
                    .rounded(px(7.))
                    .bg(person_color(&row.title))
                    .border_2()
                    .border_color(theme::surface())
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(8.5))
                    .font_weight(FontWeight::BOLD)
                    .text_color(gpui_kit::white())
                    .child(p.clone()),
            );
        }
        tile
    }

    fn render_inbox_row(&self, row: &Row, selected: bool, now: f64, cx: &mut Context<Self>) -> impl IntoElement {
        let k = row.source.color();
        let id = row.id.clone();
        div()
            .id(SharedString::from(format!("ib-row-{}", row.id)))
            .relative()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .flex()
            .gap(px(12.))
            .px(px(20.))
            .py(px(12.))
            .border_b_1()
            .border_color(theme::border())
            .cursor_pointer()
            .when(selected, |d| d.bg(theme::surface_light()))
            .when(!selected, |d| d.hover(|s| s.bg(mix(theme::surface_light(), 0.6))))
            .on_click(cx.listener(move |this, _, _, cx| this.inbox_select(id.clone(), cx)))
            .when(selected, |d| d.child(div().absolute().left_0().top(px(8.)).bottom(px(8.)).w(px(2.)).rounded(px(2.)).bg(k)))
            .child(self.source_tile(row))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(k)
                                    .child(row.source.label().to_uppercase()),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(12.))
                                    .text_color(theme::ib_mute())
                                    .child(format!(" · {}", row.where_)),
                            ),
                    )
                    .child(
                        div()
                            .mt(px(2.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .min_w_0()
                            .font_weight(FontWeight::MEDIUM)
                            .child(div().min_w_0().truncate().child(row.title.clone()))
                            .when_some(row.tag, |d, (l, t)| d.child(tag(l, t))),
                    )
                    .when(!row.body.is_empty(), |d| {
                        d.child(div().mt(px(2.)).truncate().text_color(theme::zinc_400()).child(row.body.clone()))
                    }),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .items_end()
                    .gap(px(6.))
                    .text_size(px(11.5))
                    .text_color(theme::ib_mute())
                    .child(ago(row.at, now))
                    .when(row.unread, |d| d.child(div().size(px(7.)).rounded_full().bg(theme::ib_k_session()))),
            )
    }

    pub(crate) fn render_inbox(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = now_ms();
        let rows = self.inbox_rows();
        let tab = self.inbox.tab;
        let visible: Vec<&Row> = rows.iter().filter(|r| tab.matches(r.source)).collect();
        let mut counts: HashMap<Option<Source>, usize> = HashMap::new();
        counts.insert(None, rows.len());
        for r in &rows {
            *counts.entry(Some(r.source)).or_default() += 1;
        }
        let waiting = rows.iter().filter(|r| r.bucket != Bucket::Working).count();
        let current = self.inbox.selected.as_ref().and_then(|id| rows.iter().find(|r| &r.id == id));

        // Header.
        let head = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .pt(px(18.))
            .px(px(20.))
            .pb(px(12.))
            .child(div().text_size(px(20.)).font_weight(FontWeight::SEMIBOLD).child("Inbox"))
            .child(
                div()
                    .text_color(theme::ib_mute())
                    .child(if waiting > 0 { format!("{waiting} waiting on you") } else { "All clear".into() }),
            )
            .child(
                div()
                    .ml_auto()
                    .flex()
                    .gap(px(4.))
                    .child(icon_btn("ib-refresh", IconName::RefreshCw).on_click(cx.listener(|this, _, _, cx| {
                        let port = api::server_port();
                        cx.spawn(async move |this, cx| {
                            let _ = cx
                                .background_executor()
                                .spawn(async move { api::send_json(port, "POST", "/inbox/refresh", &json!({})) })
                                .await;
                            let _ = this.update(cx, |this, cx| this.inbox_load(cx));
                        })
                        .detach();
                        let _ = this;
                    })))
                    .child(icon_btn("ib-all-done", IconName::CheckCheck).on_click(cx.listener(|this, _, _, cx| {
                        let tab = this.inbox.tab;
                        let rows: Vec<Row> = this
                            .inbox_rows()
                            .into_iter()
                            .filter(|r| tab.matches(r.source) && r.bucket != Bucket::Working && (r.item.is_some() || r.source == Source::Session))
                            .collect();
                        for r in &rows {
                            this.inbox_done(r, cx);
                        }
                    }))),
            );

        // Tabs.
        let mut tabs = div().flex().items_center().gap(px(2.)).px(px(16.)).pb(px(10.)).border_b_1().border_color(theme::border());
        for (t, label) in TABS {
            let on = t == tab;
            let n = counts.get(&t.source()).copied().unwrap_or(0);
            tabs = tabs.child(
                div()
                    .id(SharedString::from(format!("ib-tab-{label}")))
                    .h(px(28.))
                    .px(px(9.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(12.5))
                    .text_color(if on { theme::zinc_100() } else { theme::ib_mute() })
                    .when(on, |d| d.bg(theme::surface_light()))
                    .when(!on, |d| d.hover(|s| s.text_color(theme::zinc_400())))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.inbox.tab = t;
                        this.inbox_sync(cx);
                        cx.notify();
                    }))
                    .when_some(t.source(), |d, s| d.child(div().size(px(7.)).rounded(px(2.)).bg(s.color())))
                    .child(label)
                    .when(n > 0, |d| d.child(div().text_color(theme::ib_mute()).child(n.to_string()))),
            );
        }
        if !self.inbox.slack_up {
            tabs = tabs.child(
                div()
                    .ml_auto()
                    .h(px(26.))
                    .px(px(9.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(mix(theme::ib_k_slack(), 0.35))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(12.))
                    .text_color(theme::ib_k_slack())
                    .child(icon(IconName::Hash, 13., theme::ib_k_slack()))
                    .child("Connect Slack"),
            );
        }

        // Virtualized left list: only visible rows are constructed, laid out, and painted.
        self.inbox.rows_now.set(now);
        let mut flat: Vec<InboxListEntry> = Vec::new();
        let mut keys: Vec<u64> = Vec::new();
        if visible.is_empty() {
            let suffix = TABS.iter().find(|(t, _)| *t == tab && tab != Tab::All).map(|(_, l)| format!(" in {l}")).unwrap_or_default();
            let msg = format!("Nothing waiting on you{suffix}.");
            let mut h = std::collections::hash_map::DefaultHasher::new();
            (0u8, &msg).hash(&mut h);
            keys.push(h.finish());
            flat.push(InboxListEntry::Empty(msg));
        } else {
            for (b, label) in BUCKETS {
                let in_bucket: Vec<&&Row> = visible.iter().filter(|r| r.bucket == b).collect();
                if in_bucket.is_empty() {
                    continue;
                }
                let shut = self.inbox.collapsed.contains(&b);
                let mut h = std::collections::hash_map::DefaultHasher::new();
                (1u8, label, in_bucket.len(), shut).hash(&mut h);
                keys.push(h.finish());
                flat.push(InboxListEntry::Header { bucket: b, label, count: in_bucket.len(), shut });
                if !shut {
                    for r in in_bucket {
                        let sel = current.is_some_and(|c| c.id == r.id);
                        let mut h = std::collections::hash_map::DefaultHasher::new();
                        (2u8, &r.id, &r.title, &r.body, r.unread, sel, r.tag.map(|(l, _)| l), r.at.to_bits()).hash(&mut h);
                        keys.push(h.finish());
                        flat.push(InboxListEntry::Row { row: (*r).clone(), selected: sel });
                    }
                }
            }
        }
        {
            let mut old = self.inbox.rows_keys.borrow_mut();
            if *old != keys {
                let prefix = old.iter().zip(&keys).take_while(|(a, b)| a == b).count();
                let max_suffix = old.len().min(keys.len()) - prefix;
                let suffix = old.iter().rev().zip(keys.iter().rev()).take(max_suffix).take_while(|(a, b)| a == b).count();
                self.inbox.rows_list.splice(prefix..old.len() - suffix, keys.len() - prefix - suffix);
                *old = keys;
            }
            *self.inbox.rows_entries.borrow_mut() = flat;
        }
        let rows_list = div()
            .id("ib-rows")
            .flex_1()
            .min_h_0()
            .child(list(self.inbox.rows_list.clone(), cx.processor(|this, ix, _, cx| this.render_inbox_list_entry(ix, cx))).size_full());

        let detail = match current {
            Some(row) => self.render_inbox_detail(row, now, window, cx).into_any_element(),
            None => div().py(px(40.)).px(px(20.)).flex().justify_center().text_color(theme::ib_mute()).child("Select something on the left.").into_any_element(),
        };

        div()
            .size_full()
            .flex()
            .text_size(px(13.))
            .line_height(relative(1.5))
            .text_color(theme::zinc_100())
            .child(
                div()
                    .flex_1()
                    .flex_basis(px(0.))
                    .min_w(px(420.))
                    .h_full()
                    .flex()
                    .flex_col()
                    .border_r_1()
                    .border_color(theme::border())
                    .child(head)
                    .child(tabs)
                    .child(rows_list),
            )
            .child(div().flex_1().flex_basis(px(0.)).min_w_0().h_full().flex().flex_col().child(detail))
    }

    fn render_inbox_list_entry(&self, ix: usize, cx: &mut Context<Self>) -> AnyElement {
        let entry = self.inbox.rows_entries.borrow().get(ix).cloned();
        let Some(entry) = entry else { return div().into_any_element() };
        match entry {
            InboxListEntry::Empty(msg) => div()
                .w_full()
                .py(px(40.))
                .px(px(20.))
                .flex()
                .justify_center()
                .text_color(theme::ib_mute())
                .child(msg)
                .into_any_element(),
            InboxListEntry::Header { bucket: b, label, count, shut } => div()
                .id(SharedString::from(format!("ib-grp-{label}")))
                .w_full()
                .flex()
                .items_center()
                .gap(px(5.))
                .pt(px(12.))
                .pr(px(20.))
                .pb(px(6.))
                .pl(px(14.))
                .text_size(px(11.5))
                .text_color(theme::ib_mute())
                .hover(|s| s.text_color(theme::zinc_400()))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !this.inbox.collapsed.remove(&b) {
                        this.inbox.collapsed.insert(b);
                    }
                    cx.notify();
                }))
                .child(
                    div()
                        .opacity(0.7)
                        .child(icon(if shut { IconName::ChevronRight } else { IconName::ChevronDown }, 12., theme::ib_mute())),
                )
                .child(label)
                .child(div().opacity(0.6).child(count.to_string()))
                .into_any_element(),
            InboxListEntry::Row { row, selected } => {
                let now = self.inbox.rows_now.get();
                self.render_inbox_row(&row, selected, now, cx).into_any_element()
            }
        }
    }

    fn render_inbox_detail(&self, row: &Row, now: f64, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let k = row.source.color();
        let item = row.item.clone();
        let title = if row.source == Source::Slack {
            item.as_ref().map(|i| i.ctx_str("where")).unwrap_or_default()
        } else {
            row.title.clone()
        };
        let mut actions = div().ml_auto().flex().gap(px(6.)).flex_none();
        if let (Source::Session, Some(sid)) = (row.source, row.session_id.clone()) {
            let s2 = sid.clone();
            actions = actions
                .child(btn("ib-open", Some(IconName::ArrowUpRight), "Open session").on_click(cx.listener(move |this, _, _, cx| this.inbox_open_session(sid.clone(), cx))))
                .child(btn("ib-archive", Some(IconName::Archive), "Archive").on_click(cx.listener(move |this, _, _, cx| this.inbox_archive(s2.clone(), cx))));
        }
        if let Some(url) = item.as_ref().and_then(|i| i.url.clone()) {
            let label = if row.source == Source::Slack { "Open in Slack" } else { "Open on GitHub" };
            actions = actions.child(btn("ib-ext", Some(IconName::ExternalLink), label).on_click(move |_, _, cx| cx.open_url(&url)));
        }
        if row.source == Source::Pr && item.as_ref().is_some_and(|i| i.kind == "review_requested") {
            let r = row.clone();
            let declining = self.inbox.declining;
            actions = actions.child(
                btn("ib-decline", Some(IconName::UserX), "Decline review")
                    .when(declining, |d| d.opacity(0.45))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.inbox.declining {
                            this.inbox_decline(&r, cx);
                        }
                    })),
            );
        }
        if row.bucket != Bucket::Working {
            let r = row.clone();
            let (g, l) = if row.source == Source::Pr { (IconName::X, "Dismiss") } else { (IconName::CircleCheck, "Done") };
            actions = actions.child(btn("ib-done", Some(g), l).on_click(cx.listener(move |this, _, _, cx| this.inbox_done(&r, cx))));
        }
        let header = div()
            .flex_none()
            .h(px(52.))
            .px(px(20.))
            .flex()
            .items_center()
            .gap(px(10.))
            .border_b_1()
            .border_color(theme::border())
            .child(
                div()
                    .flex_none()
                    .h(px(24.))
                    .px(px(9.))
                    .rounded(px(7.))
                    .bg(mix(k, 0.14))
                    .flex()
                    .items_center()
                    .text_size(px(11.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(k)
                    .child(row.source.label().to_uppercase()),
            )
            .child(div().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(title))
            .child(actions);

        let body = match row.source {
            Source::Session => self.render_inline_session(row, window, cx).into_any_element(),
            Source::Pr => self.render_pr_detail(row, now, cx).into_any_element(),
            Source::Slack => self.render_slack_detail(row, cx).into_any_element(),
        };
        div().size_full().flex().flex_col().child(header).child(body)
    }

    fn sync_inline_thread(&self, sid: &str, cx: &mut Context<Self>) {
        let chat = self.chats.get(sid).filter(|c| c.loaded);
        let vis = self.inbox.visible_messages;
        let built = chat.map(|c| (c.rev, c.messages.len(), c.messages.as_ptr() as usize, c.loaded, vis));
        let mut t = self.inbox.inline_cache.borrow_mut();
        let switched = t.session != sid;
        if switched || t.built != built {
            t.env = match chat {
                Some(c) => crate::markdown::ThreadEnv::new(&c.messages, Some(self.markdown_actions(sid, cx))),
                None => crate::markdown::ThreadEnv::default(),
            };
            t.body.clear();
            t.body_keys.clear();
            if let Some(c) = chat {
                let main_indices: Vec<usize> = c
                    .messages
                    .iter()
                    .enumerate()
                    .filter(|(_, m)| m.parent_tool_use_id.is_none() && !m.is_tool_result && !t.env.hidden.contains(&m.id))
                    .map(|(i, _)| i)
                    .collect();
                let hidden = main_indices.len().saturating_sub(vis);
                if hidden > 0 {
                    t.body.push(InlineRow::Older(hidden));
                    let mut h = std::collections::hash_map::DefaultHasher::new();
                    (1u8, hidden).hash(&mut h);
                    t.body_keys.push(h.finish());
                }
                for &i in &main_indices[hidden..] {
                    let m = &c.messages[i];
                    let res = t.env.result_of(&m.id, &c.messages);
                    let mut h = std::collections::hash_map::DefaultHasher::new();
                    (2u8, &m.id, m.images.len(), m.is_error, res.map(|r| &r.id)).hash(&mut h);
                    t.body.push(InlineRow::Msg(i));
                    t.body_keys.push(h.finish());
                }
            }
            t.built = built;
        }
        let mut rows = vec![InlineRow::Top];
        rows.extend_from_slice(&t.body);
        match chat {
            Some(c) => {
                if !c.partial_thinking.is_empty() {
                    rows.push(InlineRow::Thinking);
                }
                if !c.partial_text.is_empty() {
                    rows.push(InlineRow::Partial);
                }
            }
            None => rows.push(InlineRow::Loading),
        }
        rows.push(InlineRow::Bottom);

        let mut keys = Vec::with_capacity(rows.len());
        keys.push(u64::MAX);
        keys.extend_from_slice(&t.body_keys);
        for r in &rows[1 + t.body.len()..] {
            keys.push(match r {
                InlineRow::Thinking => u64::MAX - 1,
                InlineRow::Partial => u64::MAX - 2,
                InlineRow::Loading => u64::MAX - 3,
                InlineRow::Bottom => u64::MAX - 4,
                _ => u64::MAX - 5,
            });
        }

        if switched {
            t.session = sid.to_owned();
            self.inbox.inline_list.reset(rows.len());
            self.inbox.inline_list.set_follow_mode(FollowMode::Tail);
        } else if keys != t.keys {
            let old = &t.keys;
            let prefix = old.iter().zip(&keys).take_while(|(a, b)| a == b).count();
            let max_suffix = old.len().min(keys.len()) - prefix;
            let suffix = old.iter().rev().zip(keys.iter().rev()).take(max_suffix).take_while(|(a, b)| a == b).count();
            self.inbox.inline_list.splice(prefix..old.len() - suffix, keys.len() - prefix - suffix);
        }
        t.rows = rows;
        t.keys = keys;
    }

    fn render_inline_row(&self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (row, sid, env) = {
            let t = self.inbox.inline_cache.borrow();
            (t.rows.get(ix).copied(), t.session.clone(), t.env.clone())
        };
        let Some(row) = row else { return div().into_any_element() };
        let col = div().w_full().min_w_0().max_w(px(864.)).px(px(16.));
        let center = |inner: Div| div().w_full().flex().justify_center().child(inner);
        match row {
            InlineRow::Top | InlineRow::Bottom => div().w_full().h(px(14.)).into_any_element(),
            InlineRow::Loading => center(
                col.child(div().py(px(40.)).flex().justify_center().text_size(px(12.)).text_color(theme::zinc_600()).child("Loading…")),
            )
            .into_any_element(),
            InlineRow::Older(hidden) => center(
                col.child(
                    div()
                        .id("ib-older")
                        .w_full()
                        .py(px(8.))
                        .flex()
                        .justify_center()
                        .text_size(px(12.))
                        .text_color(theme::zinc_500())
                        .hover(|s| s.text_color(theme::zinc_300()))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.inbox.visible_messages += 200;
                            cx.notify();
                        }))
                        .child(format!("Show {} older messages ({hidden} hidden)", hidden.min(200))),
                ),
            )
            .into_any_element(),
            InlineRow::Msg(i) => {
                let Some(c) = self.chats.get(&sid) else { return div().into_any_element() };
                match c.messages.get(i).and_then(|m| {
                    render_message_in_list(m, &c.messages, &env, Some(self.inbox.inline_list.clone()), window, cx)
                }) {
                    Some(el) => center(col.pt(px(4.)).child(el)).into_any_element(),
                    None => div().into_any_element(),
                }
            }
            InlineRow::Thinking => {
                let Some(c) = self.chats.get(&sid) else { return div().into_any_element() };
                center(
                    col.pt(px(4.)).child(thought_row_in_list(
                        &format!("ib-thinking-{sid}"),
                        &c.partial_thinking,
                        Some(self.inbox.inline_list.clone()),
                    )),
                )
                .into_any_element()
            }
            InlineRow::Partial => {
                let Some(c) = self.chats.get(&sid) else { return div().into_any_element() };
                center(col.pt(px(4.)).child(assistant_text(&c.partial_text, env.streaming_ctx("ib-partial"), window, cx))).into_any_element()
            }
        }
    }

    /// `InlineSession`: the session's thread, live, and its composer.
    fn render_inline_session(&self, row: &Row, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let sid = row.session_id.clone().unwrap_or_default();
        self.sync_inline_thread(&sid, cx);
        let thread = list(self.inbox.inline_list.clone(), cx.processor(|this, ix, window, cx| this.render_inline_row(ix, window, cx))).size_full();
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(div().id("ib-session-scroll").flex_1().min_h_0().child(thread))
            .child(div().flex_none().px(px(16.)).pb(px(14.)).child(self.render_composer(true, cx)))
    }

    fn project_picker(&self, row: &Row, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if self.owner_project(row).is_some() || self.inbox.projects.is_empty() {
            return None;
        }
        let current = self.agent_project(row)?;
        let rid = row.id.clone();
        Some(
            div()
                .id("ib-project")
                .h(px(28.))
                .px(px(8.))
                .rounded(px(7.))
                .bg(theme::base())
                .border_1()
                .border_color(theme::border())
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(12.5))
                .text_color(theme::zinc_400())
                .cursor_pointer()
                // A native select isn't ported: a click steps to the next project.
                .on_click(cx.listener(move |this, _, _, cx| {
                    let list = &this.inbox.projects;
                    let cur = this.inbox.project_pick.get(&rid).and_then(|id| list.iter().position(|p| &p.id == id)).unwrap_or(0);
                    let next = list[(cur + 1) % list.len()].id.clone();
                    this.inbox.project_pick.insert(rid.clone(), next);
                    cx.notify();
                }))
                .child(current.name)
                .child(icon(IconName::ChevronDown, 12., theme::zinc_500())),
        )
    }

    /// `.ib-agent`: hand the item to an agent.
    fn agent_block(&self, row: &Row, title: &'static str, text: Div, button: (&'static str, String), enabled: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let r = row.clone();
        let (label, prompt) = button;
        div()
            .border_1()
            .border_dashed()
            .border_color(theme::border())
            .rounded(px(10.))
            .p(px(12.))
            .flex()
            .gap(px(10.))
            .items_start()
            .text_color(theme::zinc_400())
            .child(div().mt(px(2.)).flex_none().child(icon(IconName::Bot, 16., theme::ib_k_session())))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .child(div().text_color(theme::zinc_100()).font_weight(FontWeight::MEDIUM).child(title))
                    .child(div().mt(px(2.)).child(text))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(6.))
                            .mt(px(10.))
                            .child(btn_acc("ib-agent-go", IconName::Sparkles, label, enabled).on_click(cx.listener(move |this, _, _, cx| {
                                if enabled {
                                    this.inbox_hand_off(&r, prompt.clone(), cx);
                                }
                            })))
                            .children(self.project_picker(row, cx)),
                    ),
            )
    }

    /// `AgentCard`: where a handed-off item stands.
    fn agent_card(&self, row: &Row, cx: &mut Context<Self>) -> impl IntoElement {
        let a = row.agent.clone().expect("agent");
        let (label, color, dot) = match a.state {
            AgentPhase::Working => ("Working on it…", theme::ib_k_session(), theme::ib_k_session()),
            AgentPhase::Waiting => ("Needs your decision to continue", theme::ib_warn(), theme::ib_warn()),
            AgentPhase::Finished => ("Finished — read what it found", theme::ib_ok(), theme::ib_ok()),
            AgentPhase::Idle => ("Idle", theme::zinc_400(), theme::ib_mute()),
            AgentPhase::Gone => ("The session was closed", theme::zinc_400(), theme::ib_mute()),
        };
        let sid = a.session_id.clone();
        let sid2 = sid.clone();
        let r = row.clone();
        div()
            .border_1()
            .border_color(theme::border())
            .rounded(px(10.))
            .px(px(14.))
            .py(px(12.))
            .bg(mix(theme::ib_k_session(), 0.05))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(div().size(px(10.)).flex_none().rounded_full().bg(dot))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .child(div().text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::ib_mute()).child("AGENT SESSION"))
                            .child(div().truncate().font_weight(FontWeight::MEDIUM).child(a.name.clone())),
                    )
                    .when(a.state != AgentPhase::Gone, |d| {
                        d.child(btn("ib-agent-open", Some(IconName::ArrowUpRight), "Open session").on_click(cx.listener(move |this, _, _, cx| this.inbox_open_session(sid.clone(), cx))))
                    }),
            )
            .child(div().mt(px(10.)).text_size(px(12.5)).text_color(color).child(label))
            .when(!a.preview.is_empty(), |d| d.child(div().mt(px(6.)).line_height(relative(1.55)).text_color(theme::zinc_400()).line_clamp(6).child(a.preview.clone())))
            .when(a.state == AgentPhase::Finished, |d| {
                d.child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .mt(px(12.))
                        .child(btn_acc("ib-agent-review", IconName::ArrowUpRight, "Review the result", true).on_click(cx.listener(move |this, _, _, cx| this.inbox_open_session(sid2.clone(), cx))))
                        .child(btn("ib-agent-done", Some(IconName::CircleCheck), "Done").on_click(cx.listener(move |this, _, _, cx| this.inbox_done(&r, cx)))),
                )
            })
    }

    fn render_pr_detail(&self, row: &Row, now: f64, cx: &mut Context<Self>) -> impl IntoElement {
        let item = row.item.clone().expect("pr item");
        let failing = item.kind == "checks_failing";
        let updated = item.ctx_num("updatedAt").unwrap_or(row.at);
        let mut dates = div().flex().items_center().flex_wrap().gap_x(px(14.)).gap_y(px(6.)).mt(px(10.)).text_size(px(12.)).text_color(theme::ib_mute());
        if let Some(c) = item.ctx_num("createdAt") {
            dates = dates.child(format!("Opened {}", long_ago(c, now)));
        }
        dates = dates.child(format!("Updated {}", long_ago(updated, now)));
        if now - updated > 30. * 86_400_000. {
            dates = dates.child(tag("Stale", Tone::Warn));
        }
        let pr = div()
            .pb(px(4.))
            .child(div().text_size(px(12.)).text_color(theme::ib_mute()).child(format!("{} #{}", item.ctx_str("repo"), item.ctx_str("number"))))
            .child(div().mt(px(4.)).text_size(px(15.)).font_weight(FontWeight::SEMIBOLD).child(row.title.clone()))
            .child(div().mt(px(6.)).line_height(relative(1.55)).text_color(theme::zinc_400()).child(row.body.clone()))
            .child(dates);
        let url = item.url.clone().unwrap_or_default();
        let author = item.ctx_str("author");
        let prompt = if failing {
            format!("The checks are failing on my pull request {url}. Use `gh pr checks` and the job logs to find out why, fix it on the PR's branch (in a worktree if needed), and tell me what you changed.")
        } else {
            format!(
                "{} asked me to review {url} (\"{}\"). Read it with `gh pr view` / `gh pr diff`, check it against this codebase, and write a review I can post: what's wrong, what's risky, what's fine. Don't post it yourself.",
                if author.is_empty() { "A teammate" } else { &author },
                row.title
            )
        };
        let has_project = self.agent_project(row).is_some_and(|p| !p.folders.is_empty());
        let agent = if row.agent.is_some() {
            self.agent_card(row, cx).into_any_element()
        } else {
            self.agent_block(
                row,
                if failing { "Fix it with an agent" } else { "Review it with an agent" },
                div().child(if failing {
                    "Starts a session that reads the failing checks with gh, fixes them on the PR branch and reports what changed."
                } else {
                    "Starts a session that reads the diff with gh and writes up a review for you to post."
                }),
                (if failing { "Fix checks" } else { "Review PR" }, prompt),
                has_project,
                cx,
            )
            .into_any_element()
        };
        div()
            .id("ib-thread")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(20.))
            .py(px(16.))
            .flex()
            .flex_col()
            .gap(px(14.))
            .child(pr)
            .child(agent)
    }

    fn render_slack_detail(&self, row: &Row, cx: &mut Context<Self>) -> impl IntoElement {
        let item = row.item.clone().expect("slack item");
        let is_dm = item.kind == "dm";
        let highlight = item.ctx_str("ts");
        let mut conv = div().id("ib-conv").flex_1().min_h_0().overflow_y_scroll().px(px(20.)).pt(px(10.)).pb(px(16.)).flex().flex_col();
        let thread = self.inbox.thread.as_ref().filter(|t| t.item_id == item.id);
        let msgs: Vec<SlackMsg> = match thread.and_then(|t| t.msgs.as_ref()) {
            None => {
                conv = conv.child(div().text_color(theme::ib_mute()).child("Loading conversation…"));
                Vec::new()
            }
            Some(Err(e)) => {
                conv = conv.child(div().text_color(theme::ib_mute()).child(format!("Couldn't load the conversation: {e}")));
                Vec::new()
            }
            Some(Ok(m)) => m.clone(),
        };
        for (i, m) in msgs.iter().enumerate() {
            let prev = i.checked_sub(1).map(|j| &msgs[j]);
            let cont = prev.is_some_and(|p| {
                !(p.root && i == 1)
                    && p.user == m.user
                    && m.user.is_some()
                    && m.ts.parse::<f64>().unwrap_or(0.) - p.ts.parse::<f64>().unwrap_or(0.) < 300.
            });
            let hl = m.ts == highlight;
            let time = hm(&m.ts);
            let avatar: AnyElement = if cont {
                div().w(px(32.)).flex_none().into_any_element()
            } else {
                match m.avatar.as_deref().and_then(|u| self.avatar(u)) {
                    Some(data) => div()
                        .flex_none()
                        .size(px(32.))
                        .rounded(px(9.))
                        .overflow_hidden()
                        .when(hl, |d| d.shadow(vec![BoxShadow { color: theme::ib_k_slack().into(), offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(2.), inset: false }]))
                        .child(img(data).size(px(32.)).rounded(px(9.)).object_fit(ObjectFit::Cover))
                        .into_any_element(),
                    None => div()
                        .flex_none()
                        .size(px(32.))
                        .rounded(px(9.))
                        .bg(person_color(&m.name))
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(gpui_kit::white())
                        .child(initials(&m.name))
                        .into_any_element(),
                }
            };
            let text_color = if hl { theme::zinc_100() } else { theme::zinc_400() };
            let content: AnyElement = match &m.markdown {
                Some(md) => TextView::markdown(ElementId::Name(format!("slk-{}", m.ts).into()), slack_markdown(md))
                    .style(markdown_style())
                    .selectable(true)
                    .into_any_element(),
                None => div().child(m.text.clone()).into_any_element(),
            };
            let mut reactions = div().flex().flex_wrap().gap(px(4.)).mt(px(4.));
            for r in &m.reactions {
                reactions = reactions.child(
                    div()
                        .h(px(24.))
                        .px(px(7.))
                        .rounded(px(12.))
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .border_1()
                        .border_color(if r.mine { mix(theme::ib_k_slack(), 0.45) } else { theme::border() })
                        .bg(if r.mine { mix(theme::ib_k_slack(), 0.12) } else { theme::surface_light().into() })
                        .child(r.unicode.clone().unwrap_or_else(|| format!(":{}:", r.name)))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if r.mine { theme::ib_k_slack() } else { theme::zinc_400() })
                                .child(r.count.to_string()),
                        ),
                );
            }
            conv = conv.child(
                div()
                    .id(SharedString::from(format!("slk-msg-{}", m.ts)))
                    .mx(px(-20.))
                    .px(px(20.))
                    .when(!cont, |d| d.mt(px(6.)).pt(px(6.)).pb(px(6.)))
                    .when(cont, |d| d.pb(px(2.)))
                    .flex()
                    .gap(px(10.))
                    .hover(|s| s.bg(mix(theme::surface_light(), 0.55)))
                    .child(avatar)
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .when(!cont, |d| {
                                d.child(
                                    div()
                                        .flex()
                                        .items_baseline()
                                        .gap(px(8.))
                                        .line_height(relative(1.3))
                                        .child(div().font_weight(FontWeight::SEMIBOLD).text_color(theme::zinc_100()).child(if m.mine { "You".to_owned() } else { m.name.clone() }))
                                        .child(div().text_size(px(11.5)).text_color(theme::ib_mute()).child(time)),
                                )
                            })
                            .child(div().text_size(px(13.)).line_height(relative(1.55)).text_color(text_color).child(content))
                            .when(!m.reactions.is_empty(), |d| d.child(reactions)),
                    ),
            );
            if m.root && i == 0 && msgs.len() > 1 {
                let n = msgs.len() - 1;
                conv = conv.child(
                    div()
                        .mt(px(10.))
                        .mb(px(4.))
                        .ml(px(42.))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .text_size(px(12.))
                        .text_color(theme::ib_mute())
                        .child(format!("{n} {}", if n == 1 { "reply" } else { "replies" }))
                        .child(div().flex_1().h(px(1.)).bg(theme::border())),
                );
            }
        }
        // The agent block, after the messages.
        let project = self.agent_project(row);
        let thread_text: String = msgs.iter().map(|m| format!("{}: {}", m.name, m.text)).collect::<Vec<_>>().join("\n");
        let where_ = item.ctx_str("where");
        let prompt = format!(
            "Someone is waiting on me in Slack ({where_}). The conversation so far:\n\n{thread_text}\n\nThe message for me is from {}: \"{}\".\n\nWork out what they need using this repository, do the investigation or the change if it is small and clear, and end with a short reply I can send back. Do not post anything to Slack.",
            row.title, row.body
        );
        let agent = if row.agent.is_some() {
            self.agent_card(row, cx).into_any_element()
        } else {
            // One paragraph with the project name in mono, as `<code>` inline.
            let name = project.as_ref().map(|p| p.name.clone());
            let (pre, mid, post) = (
                "Starts a session in ",
                name.clone().unwrap_or_else(|| "a project".into()),
                " with this conversation as context, to look into it and draft a reply for you to approve. Nothing is posted to Slack.",
            );
            let run = |len: usize, family: &'static str| TextRun {
                len,
                font: font(family),
                color: theme::zinc_400().into(),
                background_color: None,
                underline: None,
                strikethrough: None,
            };
            let runs = vec![
                run(pre.len(), theme::FONT_SANS),
                run(mid.len(), if name.is_some() { theme::FONT_MONO } else { theme::FONT_SANS }),
                run(post.len(), theme::FONT_SANS),
            ];
            let text = div().child(StyledText::new(format!("{pre}{mid}{post}")).with_runs(runs));
            let ready = project.as_ref().is_some_and(|p| !p.folders.is_empty()) && !msgs.is_empty();
            self.agent_block(row, "Hand this to an agent", text, ("Ask an agent", prompt), ready, cx).into_any_element()
        };
        conv = conv.child(div().mt(px(16.)).child(agent));

        let can_send = !self.inbox.reply.read(cx).value().trim().is_empty() && !self.inbox.sending;
        let reply = div()
            .flex_none()
            .mx(px(20.))
            .mb(px(20.))
            .rounded(px(10.))
            .border_1()
            .border_color(theme::border())
            .bg(theme::base())
            .child(
                div().pt(px(12.)).px(px(14.)).min_h(px(56.)).max_h(px(160.)).child(
                    Textarea::new(&self.inbox.reply).appearance(false).text_size(px(13.)).text_color(theme::zinc_100()),
                ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .pt(px(6.))
                    .pr(px(8.))
                    .pb(px(8.))
                    .pl(px(14.))
                    .child(div().text_size(px(11.5)).text_color(theme::ib_mute()).child("Sends as you · ⌘↩"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .child(icon_btn("ib-emoji", IconName::FaceSlightlySmiling))
                            .child(
                                div()
                                    .id("ib-send")
                                    .size(px(28.))
                                    .rounded(px(7.))
                                    .bg(theme::zinc_100())
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .when(!can_send, |d| d.opacity(0.35))
                                    .when(can_send, |d| d.cursor_pointer())
                                    .on_click(cx.listener(|this, _, window, cx| this.inbox_send_reply(window, cx)))
                                    .child(icon(IconName::ArrowUp, 15., theme::surface())),
                            ),
                    ),
            );
        let _ = is_dm;
        div().flex_1().min_h_0().flex().flex_col().child(conv).child(reply)
    }
}
