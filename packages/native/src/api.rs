//! Bridge-server client. One WebSocket to `ws://localhost:<port>/ws` carries
//! the session list, preferences, history and live turn updates; requests from
//! a loopback client need no token (see `packages/core/network/local-trust.ts`).
//!
//! The socket lives on its own thread so the blocking `tungstenite` reads never
//! touch GPUI's executors. Frames go out on a channel the UI drains.

use std::net::TcpStream;
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{Value, json};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

/// Port the bridge listens on. Prefers the port resolved/spawned by `shell.rs`,
/// falling back to `CODIBY_PORT`, `~/.codiby/server.port`, `~/.codiby/app-server.port`, or `3111`.
pub fn server_port() -> u16 {
    let resolved = crate::shell::resolved_port();
    if resolved > 0 {
        return resolved;
    }
    std::env::var("CODIBY_PORT")
        .ok()
        .or_else(|| {
            let home = std::env::var("HOME").ok()?;
            std::fs::read_to_string(format!("{home}/.codiby/server.port"))
                .ok()
                .or_else(|| std::fs::read_to_string(format!("{home}/.codiby/app-server.port")).ok())
        })
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(3111)
}

#[derive(Clone, Debug, Deserialize)]
pub struct ModelChoice {
    pub id: String,
    pub label: String,
    #[serde(default, rename = "isDefault")]
    pub is_default: bool,
    #[serde(default)]
    pub efforts: Vec<String>,
    #[serde(default, rename = "providerName")]
    pub provider_name: Option<String>,
}

impl ModelChoice {
    /// Display label in the model selector: OpenCode models carry their
    /// `providerName` prefix (`Provider / Model`) when present.
    pub fn display_label(&self, provider: &str) -> String {
        if provider == "opencode" {
            if let Some(pn) = self.provider_name.as_deref().filter(|s| !s.is_empty()) {
                return format!("{pn} / {}", self.label);
            }
        }
        self.label.clone()
    }
}

fn url(port: u16, path: &str) -> String {
    format!("http://localhost:{port}{path}")
}

/// `GET <path>` → JSON. Blocking: call from a background executor.
pub fn get_json(port: u16, path: &str) -> anyhow::Result<Value> {
    Ok(ureq::get(url(port, path)).call()?.body_mut().read_json()?)
}

/// `GET <path>` → UTF-8 text (e.g. raw mockup HTML). Blocking.
pub fn get_text(port: u16, path: &str) -> anyhow::Result<String> {
    if port == 0 {
        anyhow::bail!("host unreachable");
    }
    Ok(ureq::get(url(port, path)).call()?.body_mut().read_to_string()?)
}

/// `GET <path>` → raw bytes (e.g. a resource's image). Blocking.
pub fn get_bytes(port: u16, path: &str) -> anyhow::Result<Vec<u8>> {
    if port == 0 {
        anyhow::bail!("host unreachable");
    }
    let mut res = ureq::get(url(port, path)).call()?;
    Ok(res.body_mut().with_config().limit(64 * 1024 * 1024).read_to_vec()?)
}

/// `<method> <path>` with a JSON body → JSON (or `null` for an empty body).
pub fn send_json(port: u16, method: &str, path: &str, body: &Value) -> anyhow::Result<Value> {
    let u = url(port, path);
    let mut res = match method {
        "POST" => ureq::post(u).send_json(body)?,
        "PUT" => ureq::put(u).send_json(body)?,
        other => anyhow::bail!("unsupported method {other}"),
    };
    let text = res.body_mut().read_to_string()?;
    Ok(if text.trim().is_empty() { Value::Null } else { serde_json::from_str(&text)? })
}

fn lenient_agent(timeout: Option<Duration>) -> ureq::Agent {
    ureq::Agent::config_builder().http_status_as_error(false).timeout_global(timeout).build().into()
}

/// The server's own `{error}` (or the status) for a refused request.
fn refusal(status: u16, body: &str) -> String {
    serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| v.get("error").and_then(Value::as_str).map(str::to_owned))
        .unwrap_or_else(|| format!("HTTP {status}{}", if body.trim().is_empty() { String::new() } else { format!(" — {}", body.chars().take(300).collect::<String>()) }))
}

/// `GET <path>` → JSON, giving up after `ms`. Blocking.
pub fn get_json_within(port: u16, path: &str, ms: u64) -> anyhow::Result<Value> {
    if port == 0 {
        anyhow::bail!("host unreachable");
    }
    let mut res = lenient_agent(Some(Duration::from_millis(ms))).get(url(port, path)).call()?;
    if !res.status().is_success() {
        anyhow::bail!("HTTP {}", res.status().as_u16());
    }
    Ok(res.body_mut().read_json()?)
}

/// `POST /sessions` (`createSession`): the new session, or the bridge's
/// reason for refusing it. Blocking.
pub fn create_session(port: u16, body: &Value) -> Result<Value, String> {
    if port == 0 {
        return Err("That host is unreachable — its tunnel could not be opened".into());
    }
    let mut res = lenient_agent(Some(Duration::from_secs(60))).post(url(port, "/sessions")).send_json(body).map_err(|e| e.to_string())?;
    let status = res.status().as_u16();
    let text = res.body_mut().read_to_string().map_err(|e| e.to_string())?;
    if !(200..300).contains(&status) {
        return Err(refusal(status, &text));
    }
    let v: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    if v.get("id").and_then(Value::as_str).is_none() {
        return Err(format!("Failed to create session: {status}"));
    }
    Ok(v)
}

/// `POST /sessions/:id/switch-provider` (`switchProvider`): switches a live session's
/// provider in place, returning the updated session payload. Blocking.
pub fn switch_session_provider(port: u16, session_id: &str, provider: &str) -> Result<Value, String> {
    if port == 0 {
        return Err("That host is unreachable — its tunnel could not be opened".into());
    }
    let mut res = lenient_agent(Some(Duration::from_secs(60)))
        .post(url(port, &format!("/sessions/{session_id}/switch-provider")))
        .send_json(&serde_json::json!({ "provider": provider }))
        .map_err(|e| e.to_string())?;
    let status = res.status().as_u16();
    let text = res.body_mut().read_to_string().map_err(|e| e.to_string())?;
    if !(200..300).contains(&status) {
        return Err(refusal(status, &text));
    }
    serde_json::from_str(&text).map_err(|e| e.to_string())
}

/// `POST /git/worktrees` (`createWorktree`): follows the server's event stream,
/// handing each `log` line to `on_log`, and returns the new worktree's path.
pub fn create_worktree(port: u16, body: &Value, mut on_log: impl FnMut(String)) -> Result<String, String> {
    use std::io::BufRead as _;
    if port == 0 {
        return Err("That host is unreachable — its tunnel could not be opened".into());
    }
    let mut res = lenient_agent(None).post(url(port, "/git/worktrees")).send_json(body).map_err(|e| e.to_string())?;
    let status = res.status().as_u16();
    if !(200..300).contains(&status) {
        let text = res.body_mut().read_to_string().unwrap_or_default();
        return Err(format!("HTTP {status}{}", if text.is_empty() { String::new() } else { format!(" — {}", text.chars().take(300).collect::<String>()) }));
    }
    let reader = std::io::BufReader::new(res.body_mut().as_reader());
    let mut event: Option<String> = None;
    for line in reader.lines() {
        let line = line.map_err(|e| e.to_string())?;
        if let Some(e) = line.strip_prefix("event: ") {
            event = Some(e.trim().to_owned());
            continue;
        }
        let Some(data) = line.strip_prefix("data: ") else {
            if line.is_empty() {
                event = None;
            }
            continue;
        };
        match event.as_deref() {
            Some("done") => {
                let v: Value = serde_json::from_str(data).map_err(|e| e.to_string())?;
                return v.get("path").and_then(Value::as_str).map(str::to_owned).ok_or_else(|| "no path in the reply".to_owned());
            }
            Some("error") => return Err(data.to_owned()),
            _ => on_log(data.to_owned()),
        }
    }
    Err("The worktree stream ended without a result".into())
}

/// `GET /providers/<provider>/info` → the model list the composer labels from.
pub fn fetch_models(port: u16, provider: &str) -> anyhow::Result<Vec<ModelChoice>> {
    #[derive(Deserialize)]
    struct Info {
        models: Vec<ModelChoice>,
    }
    let info: Info = ureq::get(format!("http://localhost:{port}/providers/{provider}/info"))
        .call()?
        .body_mut()
        .read_json()?;
    Ok(info.models)
}

#[derive(Clone, Debug, Deserialize)]
pub struct SessionInfo {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub cwd: String,
    #[serde(default)]
    pub created_at: f64,
    #[serde(default)]
    pub updated_at: f64,
    #[serde(default)]
    pub last_sent_at: f64,
    /// Start of that message. `None` until the next one on older sessions.
    #[serde(default)]
    pub last_sent_text: Option<String>,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub runtime_status: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub provider_default_model: Option<String>,
    #[serde(default)]
    pub permission_mode: String,
    #[serde(default)]
    pub effort: Option<String>,
    #[serde(default)]
    pub provider: String,
    #[serde(default)]
    pub ready: bool,
    /// Remote this session lives on (`None` = the local bridge). Stamped by
    /// the connection that reported it, as `claude-client.ts` does.
    #[serde(default, rename = "remoteId")]
    pub remote_id: Option<String>,
    #[serde(default, rename = "remoteColor")]
    pub remote_color: Option<String>,
    #[serde(default, rename = "remoteName")]
    pub remote_name: Option<String>,
    /// Set on a disposable (a direct chat): archived after this long idle.
    #[serde(default)]
    pub disposable_ttl_ms: Option<f64>,
    /// What is left to finish the session's ticket (`checklist`), or `None`
    /// when the session has none. A malformed one reads as `None`.
    #[serde(default, deserialize_with = "lenient")]
    pub checklist: Option<Checklist>,
}

/// A session's agent checklist: the steps to finish its ticket, the last
/// handoff and the last change to the plan.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Checklist {
    #[serde(default, deserialize_with = "null_as_default")]
    pub goal: String,
    #[serde(default)]
    pub ticket: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub steps: Vec<ChecklistStep>,
    #[serde(default, deserialize_with = "lenient")]
    pub handoff: Option<Handoff>,
    #[serde(default, deserialize_with = "lenient")]
    pub last_change: Option<LastChange>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub updated_at: f64,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct ChecklistStep {
    #[serde(default, deserialize_with = "null_as_default")]
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub title: String,
    /// `agent` | `user`.
    #[serde(default, deserialize_with = "null_as_default")]
    pub owner: String,
    /// `todo` | `active` | `done` | `waiting` | `skipped`.
    #[serde(default, deserialize_with = "null_as_default")]
    pub status: String,
    #[serde(default)]
    pub evidence: Option<String>,
    #[serde(default)]
    pub ask: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
    /// `template` | `agent` | `user`.
    #[serde(default, deserialize_with = "null_as_default")]
    pub added_by: String,
    #[serde(default, deserialize_with = "lenient")]
    pub signal: Option<StepSignal>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct StepSignal {
    #[serde(default, deserialize_with = "null_as_default")]
    pub kind: String,
    #[serde(default)]
    pub column: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Handoff {
    #[serde(default, deserialize_with = "null_as_default")]
    pub did: String,
    #[serde(default)]
    pub next_for_user: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub at: f64,
    #[serde(default, deserialize_with = "null_as_default")]
    pub source: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct LastChange {
    #[serde(default, deserialize_with = "null_as_default")]
    pub at: f64,
    #[serde(default, deserialize_with = "null_as_default")]
    pub by: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub summary: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub can_undo: bool,
}

/// One item of the agent's per-turn todo list (`TodoWrite`).
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct TodoItem {
    #[serde(default, deserialize_with = "null_as_default")]
    pub content: String,
    /// `pending` | `in_progress` | `completed`.
    #[serde(default, deserialize_with = "null_as_default")]
    pub status: String,
    #[serde(default, rename = "activeForm")]
    pub active_form: Option<String>,
}

/// `todos` as the bridge sends them; anything malformed reads as empty.
pub fn todos_of(v: Option<&Value>) -> Vec<TodoItem> {
    let Some(arr) = v.and_then(Value::as_array) else { return Vec::new() };
    arr.iter().filter_map(|t| serde_json::from_value(t.clone()).ok()).collect()
}

/// An optional field that falls back to `None` rather than failing the whole
/// record when its shape is not the expected one.
fn lenient<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let v = Value::deserialize(d)?;
    Ok(if v.is_null() { None } else { serde_json::from_value(v).ok() })
}

/// `POST /sessions/:id/checklist/edit` with one edit (`toggle`, `add`,
/// `undo`): the updated checklist, or the bridge's reason for refusing it.
/// Blocking.
pub fn checklist_op(port: u16, session_id: &str, op: &Value) -> Result<Option<Checklist>, String> {
    if port == 0 {
        return Err("Host unreachable".into());
    }
    let path = format!("/sessions/{}/checklist/edit", crate::app::urlencode(session_id));
    let mut res = lenient_agent(Some(Duration::from_secs(30))).post(url(port, &path)).send_json(op).map_err(|e| e.to_string())?;
    let status = res.status().as_u16();
    let text = res.body_mut().read_to_string().map_err(|e| e.to_string())?;
    if !(200..300).contains(&status) {
        return Err(refusal(status, &text));
    }
    let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
    if v.get("ok").and_then(Value::as_bool) == Some(false) {
        return Err(v.get("error").and_then(Value::as_str).unwrap_or("refused").to_owned());
    }
    Ok(v.get("checklist").filter(|c| !c.is_null()).and_then(|c| serde_json::from_value(c.clone()).ok()))
}

#[derive(Clone, Debug, Deserialize)]
pub struct ChatMessage {
    pub id: String,
    pub role: String,
    #[serde(default)]
    pub content: Value,
    /// Monotonic per-session sequence number used for older-history pagination.
    #[serde(default)]
    pub seq: Option<u64>,
    #[serde(default)]
    pub timestamp: f64,
    #[serde(default, rename = "toolName")]
    pub tool_name: Option<String>,
    #[serde(default, rename = "toolInput")]
    pub tool_input: Option<Value>,
    #[serde(default, rename = "isToolResult")]
    pub is_tool_result: bool,
    #[serde(default, rename = "toolUseId")]
    pub tool_use_id: Option<String>,
    #[serde(default, rename = "isThinking")]
    pub is_thinking: bool,
    #[serde(default, rename = "isError")]
    pub is_error: bool,
    #[serde(default, rename = "parentToolUseId")]
    pub parent_tool_use_id: Option<String>,
    #[serde(default, rename = "isTerminal")]
    pub is_terminal: bool,
    #[serde(default, rename = "isManagedTerminal")]
    pub is_managed_terminal: bool,
    #[serde(default, rename = "terminalCommand")]
    pub terminal_command: Option<String>,
    #[serde(default, rename = "terminalName")]
    pub terminal_name: Option<String>,
    #[serde(default, rename = "exitCode")]
    pub exit_code: Option<i32>,
    #[serde(default, rename = "terminalExited")]
    pub terminal_exited: bool,
    #[serde(default, rename = "terminalExitCode")]
    pub terminal_exit_code: Option<i32>,
    /// Pictures sent with a user message, or posted into the chat (`system`).
    #[serde(default, deserialize_with = "null_as_default")]
    pub images: Vec<WireImage>,
    #[serde(default, rename = "agentId")]
    pub agent_id: Option<String>,
    /// Set on the message `onTurnComplete` adds with the turn's result.
    #[serde(default, rename = "costUsd")]
    pub cost_usd: Option<f64>,
    #[serde(default, rename = "durationMs")]
    pub duration_ms: Option<f64>,
    /// A message this client put in the thread before the bridge echoed it.
    #[serde(skip)]
    pub local: bool,
}

/// One `{media_type, data}` picture, `data` base64.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct WireImage {
    #[serde(default)]
    pub media_type: String,
    #[serde(default)]
    pub data: String,
}

/// A user message waiting in the bridge's turn queue (`QueuedMessage`).
#[derive(Clone, Debug, Default, Deserialize)]
pub struct QueuedMessage {
    pub id: String,
    #[serde(default)]
    pub content: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub images: Vec<WireImage>,
}

fn null_as_default<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

impl ChatMessage {
    /// What the message says. A direct chat's routing inventory and route
    /// block are left out (`directMessageText`, as `MessageBubble` shows it).
    pub fn text(&self) -> String {
        match &self.content {
            Value::String(s) if self.tool_name.is_none() => crate::direct::direct_message_text(s).to_owned(),
            Value::String(s) => s.clone(),
            Value::Null => String::new(),
            other => other.to_string(),
        }
    }
}

/// Frames the UI cares about. Everything else is dropped in the reader.
#[derive(Debug)]
pub enum Event {
    Connected,
    Disconnected,
    Sessions(Vec<SessionInfo>),
    Preferences(Value),
    SessionState {
        session_id: String,
        messages: Vec<ChatMessage>,
        total_messages: usize,
        partial_text: String,
        partial_thinking: String,
        streaming: bool,
        perm_request: Option<Value>,
        interrupted: bool,
        queued: Vec<QueuedMessage>,
        draft_input: Option<String>,
        slash_commands: Vec<String>,
        /// `ui.todos`: the agent's per-turn todo list.
        todos: Vec<TodoItem>,
    },
    Message { session_id: String, message: ChatMessage },
    PartialText { session_id: String, text: String },
    PartialThinking { session_id: String, text: String },
    /// `hasQueued`: a queued follow-up starts as this turn completes.
    Status { session_id: String, status: String, has_queued: bool },
    Queue { session_id: String, queue: Vec<QueuedMessage> },
    SessionName { session_id: String, name: String },
    /// `todos`: the agent's per-turn todo list changed.
    Todos { session_id: String, todos: Vec<TodoItem> },
    /// Any other frame, untouched, for modules that consume it
    /// (`permission_request`, `todos`, …).
    Raw { kind: String, frame: Value },
}

#[derive(Clone)]
pub struct Client {
    out: mpsc::Sender<Value>,
}

impl Client {
    pub fn send(&self, frame: Value) {
        let _ = self.out.send(frame);
    }

    /// A client wired to nothing: frames sent through it land on the returned
    /// receiver. For the self-tests.
    #[allow(dead_code)]
    pub fn detached() -> (Client, mpsc::Receiver<Value>) {
        let (out, rx) = mpsc::channel();
        (Client { out }, rx)
    }

    pub fn subscribe(&self, session_id: &str) {
        self.send(json!({"type": "subscribe", "sessionId": session_id}));
        self.send(json!({"type": "active_tab_change", "sessionId": session_id}));
    }

    /// Status and flags only, no history (`state: false`): what the Inbox and
    /// Overview need from every open session.
    pub fn subscribe_lite(&self, session_id: &str) {
        self.send(json!({"type": "subscribe", "sessionId": session_id, "state": false}));
    }

    pub fn unsubscribe(&self, session_id: &str) {
        self.send(json!({"type": "unsubscribe", "sessionId": session_id}));
    }

    pub fn send_message(&self, session_id: &str, text: &str) {
        self.send_message_with_images(session_id, text, Value::Null);
    }

    /// `images` is the `[{media_type, data}]` array of `sendMessage`, or null.
    pub fn send_message_with_images(&self, session_id: &str, text: &str, images: Value) {
        self.send_message_opts(session_id, text, images, None, None);
    }

    /// `sendMessage` with its options: `id` names the message so the bridge's
    /// echo (or its queue entry) reconciles with the local copy; `interrupt`
    /// overrides the barge-in preference for a message sent mid-turn.
    pub fn send_message_opts(&self, session_id: &str, text: &str, images: Value, id: Option<&str>, interrupt: Option<bool>) {
        let mut frame = json!({
            "type": "send_message",
            "sessionId": session_id,
            "text": text,
            "client": {"kind": "desktop-app", "device": std::env::consts::OS},
        });
        if !images.is_null() {
            frame["images"] = images;
        }
        if let Some(id) = id {
            frame["id"] = json!(id);
        }
        if let Some(i) = interrupt {
            frame["interrupt"] = json!(i);
        }
        self.send(frame);
    }

    pub fn cancel_queued_message(&self, session_id: &str, message_id: &str) {
        self.send(json!({"type": "cancel_queued_message", "sessionId": session_id, "messageId": message_id}));
    }

    pub fn interrupt(&self, session_id: &str) {
        self.send(json!({"type": "interrupt", "sessionId": session_id}));
    }

    pub fn update_ui_state(&self, session_id: &str, state: Value) {
        self.send(json!({"type": "update_ui_state", "sessionId": session_id, "state": state}));
    }
}

/// `POST /sessions/<id>/restart`: restarts the session's provider process
/// while keeping its chat history. Blocking.
pub fn restart_session(port: u16, session_id: &str) -> Result<Value, String> {
    if port == 0 {
        return Err("Host unreachable".into());
    }
    let mut res = lenient_agent(Some(Duration::from_secs(30)))
        .post(url(port, &format!("/sessions/{session_id}/restart")))
        .send_empty()
        .map_err(|e| e.to_string())?;
    let status = res.status().as_u16();
    let text = res.body_mut().read_to_string().map_err(|e| e.to_string())?;
    if !(200..300).contains(&status) {
        return Err(refusal(status, &text));
    }
    Ok(if text.trim().is_empty() { Value::Null } else { serde_json::from_str(&text).unwrap_or(Value::Null) })
}

/// `POST /sessions/:id/snippets`: stores a large pasted text block as a session snippet file
/// and returns `(abs_path, filename)`. Blocking.
pub fn save_snippet(port: u16, session_id: &str, content: &str, ext: Option<&str>) -> anyhow::Result<(String, String)> {
    if port == 0 {
        anyhow::bail!("host unreachable");
    }
    let mut body = json!({ "content": content });
    if let Some(e) = ext.filter(|s| !s.is_empty()) {
        body["ext"] = json!(e);
    }
    let v = send_json(port, "POST", &format!("/sessions/{}/snippets", crate::app::urlencode(session_id)), &body)?;
    let path = v.get("path").and_then(Value::as_str).ok_or_else(|| anyhow::anyhow!("missing snippet path"))?.to_owned();
    let name = v.get("name").and_then(Value::as_str).unwrap_or("snippet.txt").to_owned();
    Ok((path, name))
}

/// `POST /sessions/<id>/resources`: uploads raw bytes for a non-image file
/// attachment on a remote session and returns `(abs_path, filename)`. Blocking.
pub fn upload_session_file(port: u16, session_id: &str, name: &str, bytes: &[u8]) -> anyhow::Result<(String, String)> {
    use base64::Engine as _;
    if port == 0 {
        anyhow::bail!("host unreachable");
    }
    let data = base64::engine::general_purpose::STANDARD.encode(bytes);
    let body = json!({ "name": name, "kind": "file", "data": data });
    let mut res = lenient_agent(Some(Duration::from_secs(60)))
        .post(url(port, &format!("/sessions/{session_id}/resources")))
        .send_json(&body)?;
    let status = res.status().as_u16();
    let text = res.body_mut().read_to_string()?;
    if !(200..300).contains(&status) {
        anyhow::bail!("{}", refusal(status, &text));
    }
    let v: Value = serde_json::from_str(&text)?;
    let path = v
        .get("path")
        .or_else(|| v.pointer("/resource/path"))
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow::anyhow!("missing uploaded file path"))?
        .to_owned();
    let out_name = v
        .get("name")
        .or_else(|| v.pointer("/resource/name"))
        .and_then(Value::as_str)
        .unwrap_or(name)
        .to_owned();
    Ok((path, out_name))
}

/// `GET /sessions/<id>/messages?before_seq=<n>&limit=<k>` → `(messages, has_more)`.
/// Blocking: call from a background executor.
pub fn fetch_older_messages(port: u16, session_id: &str, before_seq: u64, limit: usize) -> anyhow::Result<(Vec<ChatMessage>, bool)> {
    if port == 0 {
        anyhow::bail!("host unreachable");
    }
    let path = format!("/sessions/{session_id}/messages?before_seq={before_seq}&limit={limit}");
    let mut res = lenient_agent(Some(Duration::from_secs(30))).get(url(port, &path)).call()?;
    if !res.status().is_success() {
        anyhow::bail!("HTTP {}", res.status().as_u16());
    }
    // Tool-heavy sessions can easily exceed ureq's 10 MB default body cap.
    let v: Value = res.body_mut().with_config().limit(128 * 1024 * 1024).read_json()?;
    let messages: Vec<ChatMessage> = v
        .get("messages")
        .and_then(|m| serde_json::from_value(m.clone()).ok())
        .unwrap_or_default();
    let has_more = v.get("hasMore").and_then(Value::as_bool).unwrap_or(false);
    Ok((messages, has_more))
}

/// Starts the socket thread. It reconnects with the same backoff as
/// `packages/ui/src/lib/conn.ts` (2 s doubling, capped at 15 s) and replays
/// the subscriptions it has seen go out.
pub fn connect(port: u16) -> (Client, async_channel::Receiver<Event>) {
    connect_to(Arc::new(AtomicU16::new(port)), "codiby-ws", false)
}

/// Same as `connect`, but the port is read on every (re)connect, so a remote's
/// SSH tunnel can move to a new local port under a live client. Port 0 means
/// "not known yet": the thread waits instead of dialing anything.
/// When `is_remote` is true, the socket announces `?remote=1` and advertises
/// `remoteForward: true` so the remote bridge knows the user is on an external
/// host and can ask this app to tunnel ports back over SSH.
pub fn connect_to(port: Arc<AtomicU16>, name: &str, is_remote: bool) -> (Client, async_channel::Receiver<Event>) {
    let (out_tx, out_rx) = mpsc::channel::<Value>();
    let (ev_tx, ev_rx) = async_channel::unbounded::<Event>();
    thread::Builder::new()
        .name(name.into())
        .spawn(move || run(port, is_remote, out_rx, ev_tx))
        .expect("spawn ws thread");
    (Client { out: out_tx }, ev_rx)
}

fn run(port: Arc<AtomicU16>, is_remote: bool, out_rx: mpsc::Receiver<Value>, ev_tx: async_channel::Sender<Event>) {
    let mut backoff = Duration::from_secs(2);
    let mut subscribed: Vec<(String, bool)> = Vec::new();
    loop {
        let p = port.load(Ordering::Relaxed);
        if p == 0 {
            // Keep the subscription list current while there is nowhere to send.
            while let Ok(frame) = out_rx.try_recv() {
                track_subscription(&frame, &mut subscribed);
            }
            if ev_tx.is_closed() {
                return;
            }
            thread::sleep(Duration::from_millis(500));
            continue;
        }
        match open(p, is_remote) {
            Ok(mut ws) => {
                backoff = Duration::from_secs(2);
                let _ = ev_tx.send_blocking(Event::Connected);
                let _ = write(&mut ws, &json!({"type": "client_capabilities", "browserCdp": cfg!(target_os = "macos"), "remoteForward": is_remote}));
                for (id, lite) in &subscribed {
                    let frame = if *lite {
                        json!({"type": "subscribe", "sessionId": id, "state": false})
                    } else {
                        json!({"type": "subscribe", "sessionId": id})
                    };
                    let _ = write(&mut ws, &frame);
                }
                if let Err(err) = pump(&mut ws, &out_rx, &ev_tx, &mut subscribed) {
                    if ev_tx.is_closed() {
                        return;
                    }
                    eprintln!("codiby: ws pump on {p} ended: {err}");
                }
                let _ = ev_tx.send_blocking(Event::Disconnected);
            }
            Err(err) => eprintln!("codiby: ws connect to {p} failed: {err}"),
        }
        if ev_tx.is_closed() {
            return;
        }
        // Sleep in slices so a tunnel that moved to a new port is redialed at once.
        let mut waited = Duration::ZERO;
        while waited < backoff && port.load(Ordering::Relaxed) == p {
            thread::sleep(Duration::from_millis(250));
            waited += Duration::from_millis(250);
        }
        backoff = if port.load(Ordering::Relaxed) == p { (backoff * 2).min(Duration::from_secs(15)) } else { Duration::from_secs(2) };
    }
}

fn open(port: u16, is_remote: bool) -> anyhow::Result<WebSocket<MaybeTlsStream<TcpStream>>> {
    let stream = TcpStream::connect(("127.0.0.1", port))?;
    stream.set_nodelay(true)?;
    let mut cfg = tungstenite::protocol::WebSocketConfig::default();
    cfg.max_message_size = None;
    cfg.max_frame_size = None;
    let url = if is_remote {
        format!("ws://localhost:{port}/ws?remote=1")
    } else {
        format!("ws://localhost:{port}/ws")
    };
    let (ws, _) = tungstenite::client::client_with_config(url, MaybeTlsStream::Plain(stream), Some(cfg))
        .map_err(|e| anyhow::anyhow!("handshake: {e}"))?;
    if let MaybeTlsStream::Plain(s) = ws.get_ref() {
        s.set_read_timeout(Some(Duration::from_millis(30)))?;
    }
    Ok(ws)
}

fn write(ws: &mut WebSocket<MaybeTlsStream<TcpStream>>, v: &Value) -> tungstenite::Result<()> {
    ws.send(Message::text(v.to_string()))
}

fn pump(
    ws: &mut WebSocket<MaybeTlsStream<TcpStream>>,
    out_rx: &mpsc::Receiver<Value>,
    ev_tx: &async_channel::Sender<Event>,
    subscribed: &mut Vec<(String, bool)>,
) -> anyhow::Result<()> {
    loop {
        while let Ok(frame) = out_rx.try_recv() {
            track_subscription(&frame, subscribed);
            write(ws, &frame)?;
        }
        match ws.read() {
            Ok(Message::Text(t)) => {
                if let Some(ev) = parse(&t) {
                    ev_tx.send_blocking(ev).map_err(|_| anyhow::anyhow!("ui gone"))?;
                }
                if let Some(ev) = session_tasks(&t) {
                    ev_tx.send_blocking(ev).map_err(|_| anyhow::anyhow!("ui gone"))?;
                }
            }
            Ok(Message::Close(_)) => return Ok(()),
            Ok(_) => {}
            Err(tungstenite::Error::Io(e))
                if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(e) => return Err(e.into()),
        }
    }
}

fn track_subscription(frame: &Value, subscribed: &mut Vec<(String, bool)>) {
    let id = frame.get("sessionId").and_then(Value::as_str).map(str::to_owned);
    let lite = frame.get("state").and_then(Value::as_bool) == Some(false);
    match (frame.get("type").and_then(Value::as_str), id) {
        (Some("subscribe"), Some(id)) => match subscribed.iter_mut().find(|(s, _)| *s == id) {
            Some(entry) => entry.1 = lite,
            None => subscribed.push((id, lite)),
        },
        (Some("unsubscribe"), Some(id)) => subscribed.retain(|(s, _)| *s != id),
        _ => {}
    }
}

/// `session_state` also carries the session's sub-agent tasks (the Agents
/// panel); they go out as a raw `session_tasks` frame next to the typed state.
fn session_tasks(text: &str) -> Option<Event> {
    if !text.starts_with("{\"type\":\"session_state\"") {
        return None;
    }
    let v: Value = serde_json::from_str(text).ok()?;
    let tasks = v.get("state")?.get("tasks")?.clone();
    Some(Event::Raw { kind: "session_tasks".into(), frame: json!({"sessionId": v.get("sessionId"), "tasks": tasks}) })
}

fn parse(text: &str) -> Option<Event> {
    let v: Value = serde_json::from_str(text).ok()?;
    let sid = || v.get("sessionId").and_then(Value::as_str).unwrap_or_default().to_owned();
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_owned();
    Some(match v.get("type")?.as_str()? {
        "sessions" => Event::Sessions(serde_json::from_value(v.get("sessions")?.clone()).ok()?),
        "preferences" => Event::Preferences(v.get("preferences")?.clone()),
        // A lite snapshot carries flags but no history: it must not replace a
        // loaded chat, so it goes to the modules that track session activity.
        "session_state" if v.pointer("/state/lite").and_then(Value::as_bool) == Some(true) => {
            Event::Raw { kind: "session_state_lite".into(), frame: v.clone() }
        }
        "session_state" => {
            let st = v.get("state")?;
            let messages: Vec<ChatMessage> = st
                .get("messages")
                .and_then(|m| serde_json::from_value(m.clone()).ok())
                .unwrap_or_default();
            let total_messages = st
                .get("totalMessages")
                .and_then(Value::as_u64)
                .map(|n| n as usize)
                .unwrap_or(messages.len());
            let draft_input = st.get("input").and_then(Value::as_str).map(str::to_owned);
            let slash_commands = st
                .pointer("/initInfo/slashCommands")
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(|item| {
                            item.as_str()
                                .or_else(|| item.get("name").and_then(Value::as_str))
                                .map(str::to_owned)
                        })
                        .collect()
                })
                .unwrap_or_default();
            Event::SessionState {
                session_id: sid(),
                messages,
                total_messages,
                partial_text: st.get("partialText").and_then(Value::as_str).unwrap_or_default().to_owned(),
                partial_thinking: st.get("partialThinking").and_then(Value::as_str).unwrap_or_default().to_owned(),
                streaming: st.get("isStreaming").and_then(Value::as_bool).unwrap_or(false),
                perm_request: st.get("permRequest").filter(|p| !p.is_null()).cloned(),
                interrupted: st.get("wasInterrupted").and_then(Value::as_bool).unwrap_or(false),
                queued: queue_of(st.get("queuedMessages")),
                draft_input,
                slash_commands,
                todos: todos_of(st.pointer("/ui/todos")),
            }
        }
        "todos" => Event::Todos { session_id: sid(), todos: todos_of(v.get("todos")) },
        "message" => Event::Message {
            session_id: sid(),
            message: serde_json::from_value(v.get("message")?.clone()).ok()?,
        },
        "partial_text" => Event::PartialText { session_id: sid(), text: s("text") },
        "partial_thinking" => Event::PartialThinking { session_id: sid(), text: s("text") },
        "status" => Event::Status {
            session_id: sid(),
            status: s("status"),
            has_queued: v.get("hasQueued").and_then(Value::as_bool) == Some(true),
        },
        "queue_updated" => Event::Queue { session_id: sid(), queue: queue_of(v.get("queue")) },
        "session_name" => Event::SessionName { session_id: sid(), name: s("name") },
        other => Event::Raw { kind: other.to_owned(), frame: v.clone() },
    })
}

fn queue_of(v: Option<&Value>) -> Vec<QueuedMessage> {
    v.and_then(|q| serde_json::from_value(q.clone()).ok()).unwrap_or_default()
}
