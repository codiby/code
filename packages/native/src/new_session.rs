//! The first send from the new-session stage (`GroupComposer.tsx` with
//! `ChatApp.tsx`'s `handleSpawnHome` / `handleDirectChat`).
//!
//! With a folder picked, the session is created there (host, provider,
//! model, effort, mode, worktree) while the stage reads "Creating session…";
//! it then opens with the message in it. Without one, the message goes to a
//! direct chat (`direct.rs`): a "Direct chat" row and the message with its
//! "Working" show at once while the hosts are read and the session created.

use std::collections::{HashMap, HashSet};

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};

use crate::api::{self, ModelChoice, SessionInfo, WireImage};
use crate::app::{CodibyApp, local_user_message, new_message_id};
use crate::composer::PastedImage;
use crate::direct::{self, DirectContext, DirectHost, Route};
use crate::menus::{Draft, Menu};
use crate::theme;
use crate::ui::icon;

/// Rows that stand for something the bridge doesn't have (yet).
pub(crate) const PENDING_PREFIX: &str = "pending:";
pub(crate) const INSTANT_PREFIX: &str = "pending:instant:";
const DIRECT_PREFIX: &str = "pending:draft:direct:";
/// `claude-ui-last-provider`, kept with the layout as the web keeps it in localStorage.
const PROVIDER_KEY: &str = "claude-ui-last-provider";

pub(crate) const PROVIDERS: &[(&str, &str)] = &[
    ("claude", "Claude"),
    ("codex", "Codex"),
    ("opencode", "OpenCode"),
    ("antigravity", "Antigravity"),
];

pub(crate) fn is_pending(id: &str) -> bool {
    id.starts_with(PENDING_PREFIX)
}

pub(crate) fn is_instant_pending(id: &str) -> bool {
    id.starts_with(INSTANT_PREFIX)
}

pub(crate) fn provider_label(p: &str) -> &'static str {
    PROVIDERS.iter().find(|(k, _)| *k == p).map_or("Claude", |(_, l)| l)
}

pub(crate) fn provider_color(p: &str) -> Rgba {
    match p {
        "codex" => theme::rgb(0x10a37f),
        "opencode" => theme::rgb(0x60a5fa),
        "antigravity" => theme::rgb(0xa78bfa),
        _ => theme::rgb(0xd97757),
    }
}

/// A message submitted to an instant in-memory session before `POST /sessions`
/// finished creating the real session on the bridge.
pub(crate) struct PendingSend {
    pub msg_id: String,
    pub text: String,
    pub images: Value,
    pub interrupt: Option<bool>,
}

/// Tracking state for an optimistic in-memory session (`pending:instant:…`)
/// while its real instance is being created in the background.
#[derive(Default)]
pub(crate) struct InstantCreate {
    /// Bumped whenever provider/folder changes while still pending; stale
    /// `POST /sessions` responses whose generation no longer matches are
    /// immediately closed & deleted on the bridge.
    pub generation: u64,
    pub queued_sends: Vec<PendingSend>,
    pub pending_model: Option<String>,
    pub pending_effort: Option<String>,
    pub pending_mode: Option<String>,
}

/// What `/git/info` says about the draft's folder.
#[derive(Clone, Debug, Default)]
pub(crate) struct GitInfo {
    pub is_git: bool,
    pub branch: Option<String>,
    pub top_level: Option<String>,
    /// (path, branch); the first is the main checkout.
    pub worktrees: Vec<(String, String)>,
    pub has_env: bool,
    pub package_manager: Option<String>,
}

impl GitInfo {
    fn parse(v: &Value) -> Self {
        let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
        Self {
            is_git: v.get("is_git") == Some(&Value::Bool(true)),
            branch: s("branch"),
            top_level: s("top_level"),
            worktrees: v
                .get("worktrees")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|w| Some((w.get("path")?.as_str()?.to_owned(), w.get("branch").and_then(Value::as_str).unwrap_or("").to_owned())))
                        .collect()
                })
                .unwrap_or_default(),
            has_env: v.get("has_env") == Some(&Value::Bool(true)),
            package_manager: s("package_manager"),
        }
    }
}

/// The Worktree form under the stage (`WorktreeCreateForm`, its essentials:
/// open an existing worktree, or create one on a new branch).
pub(crate) struct WorktreeForm {
    pub branch: Entity<InputState>,
    pub running: bool,
    pub log: Option<String>,
    pub error: Option<String>,
    _sub: Subscription,
}

#[derive(Default)]
pub(crate) struct Launch {
    /// `POST /sessions` for a picked folder is in flight.
    pub submitting: bool,
    /// Why the last create failed; shown under the headline.
    pub error: Option<String>,
    /// Placeholder rows (`pending:…`) merged into the sidebar.
    pub pending: Vec<SessionInfo>,
    /// Real session ids already known on the host when each pending placeholder
    /// was created, so a WS `sessions` broadcast that arrives before `POST /sessions`
    /// returns is matched 1-to-1 and suppressed instead of showing a duplicate row.
    pub pending_baseline: HashMap<String, HashSet<String>>,
    /// Direct chats waiting for the agent's route, by session id.
    pub direct: HashMap<String, DirectContext>,
    /// Replies whose route was already acted on, once each.
    pub routed: HashSet<String>,
    /// A session just created here: its folders unfold once the bridge files it.
    pub expand_to: Option<String>,
    pub opencode: bool,
    pub antigravity: bool,
    /// Optimistic instant sessions awaiting their background `POST /sessions`.
    pub instant: HashMap<String, InstantCreate>,
    /// Debounces accidental double-clicks on `+ New Session`.
    pub last_instant_create: Option<std::time::Instant>,
    /// Real sessions currently being deleted (kept out of `merge_sessions` so
    /// an in-flight WS broadcast can't briefly resurrect them in the sidebar).
    pub deleting: HashSet<String>,
    /// Session id currently switching provider in place (`POST /sessions/:id/provider`).
    pub switching_provider: Option<String>,
    /// Model lists of the other providers (`/providers/<p>/info`) for the local host.
    pub models: HashMap<String, Vec<ModelChoice>>,
    /// Per-host (`None` = local, `Some(rid)` = remote) provider → model lists.
    pub host_models: HashMap<Option<String>, HashMap<String, Vec<ModelChoice>>>,
    /// Per-host provider availability `(opencode, antigravity)`.
    pub host_providers: HashMap<Option<String>, (bool, bool)>,
    /// `host|cwd` → git info (`None` while loading).
    pub git: HashMap<String, Option<GitInfo>>,
    pub worktree: Option<WorktreeForm>,
    /// Snapshot runs: never act on a route (it could write to real sessions).
    pub routes_off: bool,
}

/// The direct chat's homework, done off the UI thread: every host's home,
/// the inventory and its excerpts, then the session itself.
struct DirectJob {
    hosts: Vec<(String, String, u16)>,
    sessions: Vec<SessionInfo>,
    text: String,
    here: String,
    body: Value,
}

impl DirectJob {
    fn run(self) -> Result<(String, DirectContext, String), String> {
        let port_of = |id: &str| self.hosts.iter().find(|h| h.0 == id).map_or(0, |h| h.2);
        let homes: Vec<DirectHost> = std::thread::scope(|s| {
            let jobs: Vec<_> = self
                .hosts
                .iter()
                .map(|(id, name, port)| {
                    s.spawn(move || {
                        let home = api::get_json_within(*port, "/folders/home", 4000).ok()?.get("home")?.as_str()?.to_owned();
                        Some(DirectHost { id: id.clone(), name: name.clone(), home })
                    })
                })
                .collect();
            jobs.into_iter().filter_map(|j| j.join().ok().flatten()).filter(|h| !h.home.is_empty()).collect()
        });
        let Some(here) = homes.iter().find(|h| h.id == self.here).cloned() else {
            return Err(if self.here.is_empty() { "Could not read this machine's home folder.".into() } else { "That host is not responding.".into() });
        };
        let reachable: HashSet<&str> = homes.iter().map(|h| h.id.as_str()).collect();
        let known: Vec<SessionInfo> =
            self.sessions.iter().filter(|s| reachable.contains(direct::host_id_of(s)) && !is_pending(&s.id)).cloned().collect();
        let candidates: Vec<SessionInfo> = direct::rank_sessions(&known, &self.text).into_iter().take(24).collect();
        let mut excerpts = Vec::new();
        // Four reads at a time, so a big inventory doesn't flood the bridges.
        for chunk in candidates.chunks(4) {
            let got: Vec<(String, Vec<String>)> = std::thread::scope(|s| {
                let jobs: Vec<_> = chunk
                    .iter()
                    .map(|c| {
                        let port = port_of(direct::host_id_of(c));
                        s.spawn(move || {
                            let path = format!("/sessions/{}/messages?before_seq={}&limit=6", c.id, (1u64 << 53) - 1);
                            let messages = api::get_json_within(port, &path, 4000)
                                .ok()
                                .and_then(|v| serde_json::from_value::<Vec<api::ChatMessage>>(v.get("messages")?.clone()).ok())
                                .map(|m| direct::excerpt_of(&m))
                                .unwrap_or_default();
                            (c.id.clone(), messages)
                        })
                    })
                    .collect();
                jobs.into_iter().filter_map(|j| j.join().ok()).collect()
            });
            excerpts.extend(got);
        }
        let ctx = DirectContext { sessions: known.into_iter().filter(|s| s.disposable_ttl_ms.is_none()).collect(), hosts: homes, excerpts };
        let mut body = self.body;
        body["cwd"] = json!(here.home);
        let created = api::create_session(port_of(&here.id), &body)?;
        let id = created["id"].as_str().unwrap_or_default().to_owned();
        let prompt = direct::direct_prompt(&self.text, &ctx, &self.here);
        Ok((id, ctx, prompt))
    }
}

impl CodibyApp {
    // ── Provider ───────────────────────────────────────────────────────────

    pub(crate) fn usable_provider(&self, p: &str) -> bool {
        let host = self.composer_host();
        let (oc, ag) = self
            .launch
            .host_providers
            .get(&host)
            .copied()
            .unwrap_or((self.launch.opencode, self.launch.antigravity));
        PROVIDERS.iter().any(|(k, _)| *k == p) && (p != "opencode" || oc) && (p != "antigravity" || ag)
    }

    /// The draft's provider: the one picked, else the last one used.
    pub(crate) fn draft_provider(&self) -> String {
        self.draft
            .provider
            .clone()
            .or_else(|| self.layout.stored(PROVIDER_KEY))
            .filter(|p| self.usable_provider(p))
            .unwrap_or_else(|| "claude".into())
    }

    /// Provider of whatever the composer acts on.
    pub(crate) fn composer_provider(&self) -> String {
        match self.composer_session() {
            Some(s) if !s.provider.is_empty() => s.provider.clone(),
            Some(_) => "claude".into(),
            None => self.draft_provider(),
        }
    }

    /// The model menu's choices for `provider` on the active composer host.
    pub(crate) fn models_of(&self, provider: &str) -> &[ModelChoice] {
        let host = self.composer_host();
        if let Some(list) = self.launch.host_models.get(&host).and_then(|m| m.get(provider)) {
            if !list.is_empty() {
                return list.as_slice();
            }
        }
        if provider == "claude" {
            &self.model_choices
        } else {
            self.launch.models.get(provider).map_or(&[], Vec::as_slice)
        }
    }

    /// Reasoning effort choices for `provider` and `model`: dynamic per-model
    /// levels for Codex and Antigravity, static list for Claude / OpenCode.
    pub(crate) fn efforts_of(&self, provider: &str, model: Option<&str>) -> Vec<(String, String)> {
        if provider == "codex" || provider == "antigravity" {
            let list = self.models_of(provider);
            let picked = model
                .and_then(|id| list.iter().find(|m| m.id == id))
                .or_else(|| list.iter().find(|m| m.is_default))
                .or_else(|| list.first());
            if let Some(m) = picked {
                if !m.efforts.is_empty() {
                    return m
                        .efforts
                        .iter()
                        .map(|id| {
                            let label = match id.as_str() {
                                "low" => "Low".to_owned(),
                                "medium" => "Medium".to_owned(),
                                "high" => "High".to_owned(),
                                "xhigh" => "X-High".to_owned(),
                                "max" => "Max".to_owned(),
                                other => crate::format::capitalize(other),
                            };
                            (id.clone(), label)
                        })
                        .collect();
                }
            }
        }
        crate::menus::EFFORTS.iter().map(|(id, l)| ((*id).to_owned(), (*l).to_owned())).collect()
    }

    /// Picking a provider clears the model and effort, which belong to the
    /// old one, and remembers it for next time.
    pub(crate) fn pick_provider(&mut self, p: String) {
        if self.draft_provider() != p {
            self.draft.model = None;
            self.draft.effort = None;
        }
        self.layout.store(PROVIDER_KEY, &p);
        self.draft.provider = Some(p);
    }

    /// Which providers exist on the local bridge and their model lists.
    pub(crate) fn load_provider_info(&mut self, cx: &mut Context<Self>) {
        self.load_provider_info_for(None, api::server_port(), cx);
    }

    /// Fetches `/providers/{claude,codex,opencode,antigravity}/info` for `host`
    /// (local when `None`, remote tunnel port when `Some(rid)`).
    pub(crate) fn load_provider_info_for(&mut self, host: Option<String>, port: u16, cx: &mut Context<Self>) {
        if port == 0 {
            return;
        }
        cx.spawn(async move |this, cx| {
            let (claude_models, opencode, antigravity, models) = cx
                .background_executor()
                .spawn(async move {
                    let parse_models = |v: &Value| -> Option<Vec<ModelChoice>> {
                        serde_json::from_value(v.get("models")?.clone()).ok()
                    };
                    std::thread::scope(|s| {
                        let cl = s.spawn(move || api::fetch_models(port, "claude").ok());
                        let oc = s.spawn(move || api::get_json_within(port, "/providers/opencode/info", 5000).ok());
                        let ag = s.spawn(move || api::get_json_within(port, "/providers/antigravity/info", 25_000).ok());
                        let cx_m = s.spawn(move || api::fetch_models(port, "codex").ok());
                        let claude_models = cl.join().ok().flatten();
                        let oc_v = oc.join().ok().flatten();
                        let ag_v = ag.join().ok().flatten();
                        let opencode = oc_v.as_ref().is_some_and(|v| v.get("available") == Some(&Value::Bool(true)));
                        let antigravity = ag_v.as_ref().is_some_and(|v| {
                            v.get("available") == Some(&Value::Bool(true)) || v.get("installed") == Some(&Value::Bool(true))
                        });
                        let mut models = HashMap::new();
                        if let Some(m) = cx_m.join().ok().flatten() {
                            models.insert("codex".to_owned(), m);
                        }
                        if let Some(m) = oc_v.as_ref().and_then(parse_models) {
                            models.insert("opencode".to_owned(), m);
                        }
                        if let Some(m) = ag_v.as_ref().and_then(parse_models) {
                            models.insert("antigravity".to_owned(), m);
                        }
                        (claude_models, opencode, antigravity, models)
                    })
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                let mut per_host = models.clone();
                if let Some(ref list) = claude_models {
                    for m in list {
                        this.model_labels.insert(m.id.clone(), m.label.clone());
                    }
                    per_host.insert("claude".to_owned(), list.clone());
                    if host.is_none() {
                        this.model_choices = list.clone();
                    }
                }
                for (prov, list) in &models {
                    for m in list {
                        this.model_labels.entry(m.id.clone()).or_insert_with(|| m.display_label(prov));
                    }
                }
                this.launch.host_providers.insert(host.clone(), (opencode, antigravity));
                this.launch.host_models.insert(host.clone(), per_host);
                if host.is_none() {
                    this.launch.opencode = opencode;
                    this.launch.antigravity = antigravity;
                    this.launch.models = models;
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Switches an active (non-empty) session's provider in place via
    /// `POST /sessions/:id/provider`, preserving conversation history.
    pub(crate) fn switch_active_session_provider(&mut self, sid: String, provider: String, cx: &mut Context<Self>) {
        if self.launch.switching_provider.is_some() {
            return;
        }
        let cur = self
            .sessions
            .iter()
            .find(|s| s.id == sid)
            .map(|s| if s.provider.is_empty() { "claude".to_owned() } else { s.provider.clone() })
            .unwrap_or_else(|| "claude".to_owned());
        if cur == provider {
            return;
        }
        let port = self.port_for(&sid);
        self.launch.switching_provider = Some(sid.clone());
        let sid_req = sid.clone();
        let prov_req = provider.clone();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { api::switch_session_provider(port, &sid_req, &prov_req) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.launch.switching_provider = None;
                match res {
                    Ok(v) => {
                        this.layout.store(PROVIDER_KEY, &provider);
                        let next_provider = v.get("provider").and_then(Value::as_str).unwrap_or(&provider).to_owned();
                        let next_model = v.get("model").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned);
                        let next_effort = v.get("effort").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned);
                        let next_default = v.get("provider_default_model").and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned);
                        let next_status = v.get("runtime_status").and_then(Value::as_str).map(str::to_owned);
                        this.patch_session_row(&sid, |s| {
                            s.provider = next_provider.clone();
                            s.model = next_model.clone();
                            s.effort = next_effort.clone();
                            s.provider_default_model = next_default.clone();
                            if let Some(st) = &next_status {
                                s.runtime_status = st.clone();
                            }
                        });
                    }
                    Err(e) => {
                        eprintln!("codiby: switch provider for {sid}: {e}");
                        let msg: crate::api::ChatMessage = serde_json::from_value(json!({
                            "id": new_message_id(),
                            "role": "system",
                            "content": format!("Could not switch provider: {e}"),
                            "timestamp": crate::app::now_ms(),
                        }))
                        .expect("system message");
                        this.chats.entry(sid.clone()).or_default().apply_message(msg);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    // ── Instant in-memory session creation & empty-session switching ────────

    /// True when no user/assistant/tool message has been sent in `id` yet, so
    /// switching provider or folder can safely close & delete it and start fresh.
    pub(crate) fn is_session_empty(&self, id: &str) -> bool {
        if is_instant_pending(id) {
            return self.launch.instant.get(id).is_none_or(|st| st.queued_sends.is_empty());
        }
        if is_pending(id) {
            return false;
        }
        let Some(chat) = self.chats.get(id) else {
            return false;
        };
        chat_is_empty(chat.loaded, chat.streaming, !chat.queued.is_empty(), &chat.messages)
    }

    /// Creates a new session instantly in memory, selects it right away, and
    /// spawns the real provider instance on the bridge in the background.
    pub(crate) fn create_instant_session(&mut self, cx: &mut Context<Self>) {
        if self.launch.last_instant_create.is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(400)) {
            return;
        }
        self.launch.last_instant_create = Some(std::time::Instant::now());
        self.launch.error = None;
        let (cwd, host) = self.initial_session_target();
        let provider = self.draft_provider();
        let mode = self.default_mode_for_host(host.as_deref());
        self.spawn_instant_session(cwd, host, provider, mode, None, cx);
    }

    /// `⌘T` in a chat: spawns a new agent session in the same folder/host to
    /// the right of the active session, grouped in a Dia-style split pill.
    pub(crate) fn create_split_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.launch.last_instant_create.is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(400)) {
            return;
        }
        self.launch.last_instant_create = Some(std::time::Instant::now());
        self.launch.error = None;
        let anchor = (self.nav == crate::model::NavView::Sessions)
            .then(|| self.active.clone())
            .flatten()
            .and_then(|id| self.sessions.iter().find(|s| s.id == id && s.status != "archived").cloned());
        let Some(anchor) = anchor else {
            self.nav = crate::model::NavView::Sessions;
            let (cwd, host) = self.initial_session_target();
            let provider = self.draft_provider();
            let mode = self.default_mode_for_host(host.as_deref());
            self.spawn_instant_session(cwd, host, provider, mode, None, cx);
            self.composer.update(cx, |s, cx| s.focus(window, cx));
            return;
        };
        let cwd = if anchor.cwd.is_empty() { self.initial_session_target().0 } else { anchor.cwd.clone() };
        let host = anchor.remote_id.clone();
        let provider = if anchor.provider.is_empty() { self.draft_provider() } else { anchor.provider.clone() };
        let mode = if anchor.permission_mode.is_empty() {
            self.default_mode_for_host(host.as_deref())
        } else {
            anchor.permission_mode.clone()
        };
        let pid = self.spawn_instant_session(cwd, host, provider, mode, None, cx);
        if crate::spaces::group_into_split(&mut self.spaces.split_groups, &pid, &anchor.id) {
            self.save_split_groups();
        }
        // Keep the anchor live on the left side of the split after select_pending switched focus.
        if !is_pending(&anchor.id) {
            self.client_for(&anchor.id).subscribe(&anchor.id);
        }
        self.refresh_session_rows();
        self.composer.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    /// Picks the initial `(cwd, remote_host)` for an instant session from the
    /// active Space, falling back to the most recent folder or `$HOME`.
    fn initial_session_target(&self) -> (String, Option<String>) {
        if let Some(space_key) = self.spaces.active.as_deref() {
            if let Some(proj) = self.project_for_space(space_key) {
                if let Some(first_folder) = proj.folders.first() {
                    let host = proj.folder_hosts.first().and_then(|fh| {
                        if matches!(fh, crate::tree::FolderHost::Local) {
                            return None;
                        }
                        self.prefs
                            .as_ref()
                            .and_then(|p| self.sidebar_prefs(p).hosts.remote_of(fh))
                            .filter(|r| !r.starts_with("host:"))
                    });
                    return (first_folder.clone(), host);
                }
            }
        }
        let cwd = self
            .recent_folders_for(None)
            .into_iter()
            .next()
            .or_else(|| std::env::var("HOME").ok().filter(|h| !h.is_empty()))
            .unwrap_or_else(|| "/".into());
        (cwd, None)
    }

    fn default_mode_for_host(&self, host: Option<&str>) -> String {
        self.host_default_mode_for(host)
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| "default".into())
    }

    /// Inserts an instant in-memory placeholder, opens it immediately, and
    /// kicks off `POST /sessions` in the background. When `replace_id` is set,
    /// the placeholder takes its slot in split groups and removes it locally.
    fn spawn_instant_session(
        &mut self,
        cwd: String,
        host: Option<String>,
        provider: String,
        mode: String,
        replace_id: Option<&str>,
        cx: &mut Context<Self>,
    ) -> String {
        let pid = format!("{INSTANT_PREFIX}{}", new_message_id());
        let now = crate::app::now_ms();
        let placeholder: SessionInfo = serde_json::from_value(json!({
            "id": pid,
            "name": "New Session",
            "cwd": cwd,
            "status": "open",
            "runtime_status": "idle",
            "provider": provider,
            "permission_mode": mode,
            "created_at": now,
            "updated_at": now,
            "last_sent_at": now,
            "remoteId": host,
        }))
        .expect("instant placeholder session");

        if let Some(old_id) = replace_id {
            // What was typed in the session being replaced stays in the composer.
            self.transfer_pending_draft(old_id, &pid, cx);
            replace_id_in_splits(&mut self.spaces.split_groups, old_id, &pid);
            self.launch.deleting.insert(old_id.to_owned());
            self.remove_session_row(old_id);
            self.chats.remove(old_id);
            self.quotes.pending.remove(old_id);
        }

        let baseline = self.current_real_session_ids();
        self.launch.pending_baseline.insert(pid.clone(), baseline);
        self.launch.pending.push(placeholder);
        self.launch.instant.insert(pid.clone(), InstantCreate { generation: 1, ..Default::default() });
        let chat = self.chats.entry(pid.clone()).or_default();
        chat.loaded = true;
        self.refresh_session_rows();
        self.select_pending(&pid);
        self.refresh_git_branch(cx);
        self.spawn_instant_backend(pid.clone(), 1, cwd, host, provider, mode, cx);
        cx.notify();
        pid
    }

    fn spawn_instant_backend(
        &mut self,
        pid: String,
        generation: u64,
        cwd: String,
        host: Option<String>,
        provider: String,
        mode: String,
        cx: &mut Context<Self>,
    ) {
        let port = self.host_port(host.as_deref());
        let body = json!({
            "cwd": cwd,
            "provider": provider,
            "permissionMode": mode,
            "ungrouped": true,
            "defer_start": true,
        });
        cx.spawn(async move |this, cx| {
            let res = cx.background_executor().spawn(async move { api::create_session(port, &body) }).await;
            let _ = this.update(cx, |this, cx| {
                let is_current = this.launch.instant.get(&pid).is_some_and(|st| st.generation == generation);
                if !is_current {
                    // Stale creation (provider/folder switched or session deleted before POST finished):
                    // close & purge the created instance on the bridge so nothing leaks.
                    if let Ok(v) = res {
                        if let Some(stale_id) = v.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                            let stale_id = stale_id.to_owned();
                            this.launch.deleting.insert(stale_id.clone());
                            this.remove_session_row(&stale_id);
                            this.refresh_session_rows();
                            let cleanup_id = stale_id.clone();
                            cx.spawn(async move |this, cx| {
                                let _ = cx
                                    .background_executor()
                                    .spawn(async move {
                                        api::send_json(port, "POST", &format!("/sessions/{stale_id}/delete?purge=1"), &json!({}))
                                    })
                                    .await;
                                let _ = this.update(cx, |this, _| {
                                    this.launch.deleting.remove(&cleanup_id);
                                });
                            })
                            .detach();
                        }
                    }
                    return;
                }

                let state = this.launch.instant.remove(&pid).unwrap_or_default();
                this.launch.pending.retain(|s| s.id != pid);
                this.launch.pending_baseline.remove(&pid);
                match res {
                    Ok(v) => {
                        let real_id = v["id"].as_str().unwrap_or_default().to_owned();
                        if real_id.is_empty() {
                            this.chats.remove(&pid);
                            this.refresh_session_rows();
                            cx.notify();
                            return;
                        }
                        // Ensure any other concurrent pending creation knows `real_id`
                        // already belongs to this completed request and won't suppress it.
                        for set in this.launch.pending_baseline.values_mut() {
                            set.insert(real_id.clone());
                        }
                        // Upsert the real session locally so it never flickers out while
                        // waiting for the bridge's WS `sessions` broadcast.
                        if let Ok(mut real_sess) = serde_json::from_value::<SessionInfo>(v) {
                            if real_sess.remote_id.is_none() {
                                real_sess.remote_id = host.clone();
                            }
                            if let Some(m) = &state.pending_model {
                                real_sess.model = Some(m.clone()).filter(|s| !s.is_empty());
                            }
                            if let Some(e) = &state.pending_effort {
                                real_sess.effort = Some(e.clone()).filter(|s| !s.is_empty());
                            }
                            if let Some(pm) = &state.pending_mode {
                                real_sess.permission_mode = pm.clone();
                            }
                            this.upsert_session_row(host.as_deref(), real_sess);
                        }
                        this.note_session_host(&real_id, host.as_deref());
                        if let Some(from) = this.chats.remove(&pid) {
                            let chat = this.chats.entry(real_id.clone()).or_default();
                            if chat.messages.is_empty() && !from.messages.is_empty() {
                                chat.messages = from.messages;
                                chat.rev += 1;
                            }
                            if from.streaming {
                                chat.streaming = true;
                            }
                            chat.loaded = true;
                        } else {
                            this.chats.entry(real_id.clone()).or_default().loaded = true;
                        }
                        if let Some(q) = this.quotes.pending.remove(&pid) {
                            this.quotes.pending.insert(real_id.clone(), q);
                        }
                        this.transfer_pending_draft(&pid, &real_id, cx);
                        if replace_id_in_splits(&mut this.spaces.split_groups, &pid, &real_id) {
                            this.save_split_groups();
                        }
                        this.refresh_session_rows();

                        if this.active.as_deref() == Some(pid.as_str()) {
                            this.active = None;
                            this.select_session(real_id.clone(), cx);
                        } else {
                            this.client_for(&real_id).subscribe(&real_id);
                        }

                        // Apply settings changed while still in-memory.
                        let client = this.client_for(&real_id).clone();
                        if let Some(m) = state.pending_model {
                            client.send(json!({"type": "set_model", "sessionId": real_id, "model": m}));
                        }
                        if let Some(e) = state.pending_effort {
                            client.send(json!({"type": "set_effort", "sessionId": real_id, "effort": e}));
                        }
                        if let Some(pm) = state.pending_mode {
                            client.send(json!({"type": "set_permission_mode", "sessionId": real_id, "mode": pm}));
                            let sid_patch = real_id.clone();
                            cx.background_executor()
                                .spawn(async move {
                                    let _ = api::send_json(port, "POST", &format!("/sessions/{sid_patch}/update"), &json!({"permissionMode": pm}));
                                })
                                .detach();
                        }
                        // Flush any messages submitted before the bridge answered.
                        for send in state.queued_sends {
                            client.send_message_opts(&real_id, &send.text, send.images, Some(&send.msg_id), send.interrupt);
                        }
                    }
                    Err(e) => {
                        eprintln!("codiby: could not create instant session in {cwd}: {e}");
                        this.launch.error = Some(e);
                        this.chats.remove(&pid);
                        if crate::spaces::ungroup_from_split(&mut this.spaces.split_groups, &pid) {
                            this.save_split_groups();
                        }
                        if this.active.as_deref() == Some(pid.as_str()) {
                            this.active = None;
                        }
                        this.refresh_session_rows();
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Switches provider, folder, and/or host on a session that has no messages
    /// yet. Closes and deletes the previous instance on the bridge (or discards
    /// an in-flight creation) and spawns a fresh one in the background while
    /// updating the UI immediately.
    pub(crate) fn switch_empty_session(
        &mut self,
        sid: String,
        new_provider: Option<String>,
        new_cwd: Option<String>,
        new_host: Option<Option<String>>,
        cx: &mut Context<Self>,
    ) {
        if !self.is_session_empty(&sid) {
            return;
        }
        let Some(sess) = self.sessions.iter().find(|s| s.id == sid).cloned() else {
            return;
        };
        let cur_provider = if sess.provider.is_empty() { "claude".to_owned() } else { sess.provider.clone() };
        let target_provider = new_provider.unwrap_or_else(|| cur_provider.clone());
        let target_host = new_host.unwrap_or_else(|| sess.remote_id.clone());
        let host_changed = target_host != sess.remote_id;
        let target_cwd = match new_cwd {
            Some(c) => c,
            None if host_changed => self
                .recent_folders_for(target_host.as_deref())
                .into_iter()
                .next()
                .unwrap_or_else(|| sess.cwd.clone()),
            None => sess.cwd.clone(),
        };
        let provider_changed = target_provider != cur_provider;
        let cwd_changed = target_cwd != sess.cwd;
        if !provider_changed && !cwd_changed && !host_changed {
            return;
        }
        if provider_changed {
            self.layout.store(PROVIDER_KEY, &target_provider);
        }
        self.launch.worktree = None;
        let mode = if host_changed {
            self.default_mode_for_host(target_host.as_deref())
        } else if sess.permission_mode.is_empty() {
            self.default_mode_for_host(target_host.as_deref())
        } else {
            sess.permission_mode.clone()
        };

        if is_instant_pending(&sid) {
            let next_gen = {
                let st = self.launch.instant.entry(sid.clone()).or_default();
                st.generation += 1;
                if provider_changed {
                    st.pending_model = None;
                    st.pending_effort = None;
                }
                if host_changed {
                    st.pending_mode = Some(mode.clone());
                }
                st.generation
            };
            if let Some(p) = self.launch.pending.iter_mut().find(|s| s.id == sid) {
                p.provider = target_provider.clone();
                p.cwd = target_cwd.clone();
                p.remote_id = target_host.clone();
                p.permission_mode = mode.clone();
                if provider_changed {
                    p.model = None;
                    p.effort = None;
                }
            }
            let baseline = self.current_real_session_ids();
            self.launch.pending_baseline.insert(sid.clone(), baseline);
            self.refresh_session_rows();
            self.refresh_git_branch(cx);
            self.spawn_instant_backend(sid, next_gen, target_cwd, target_host, target_provider, mode, cx);
            cx.notify();
            return;
        }

        // Real empty session on the bridge: close & delete it in the background
        // and immediately present a fresh instant session for the new config.
        let old_port = self.port_for(&sid);
        self.activity_left(&sid);
        self.spawn_instant_session(target_cwd, target_host, target_provider, mode, Some(&sid), cx);
        let old_id = sid;
        let del_id = old_id.clone();
        cx.spawn(async move |this, cx| {
            let _ = cx
                .background_executor()
                .spawn(async move { api::send_json(old_port, "POST", &format!("/sessions/{del_id}/delete?purge=1"), &json!({})) })
                .await;
            let _ = this.update(cx, |this, _| {
                this.launch.deleting.remove(&old_id);
            });
        })
        .detach();
    }

    /// Queues a message submitted to an instant in-memory session while its
    /// background `POST /sessions` is still running, showing the user's bubble
    /// immediately.
    pub(crate) fn queue_instant_send(
        &mut self,
        pid: &str,
        msg_id: String,
        text: String,
        images: Value,
        wire_images: Vec<WireImage>,
    ) {
        let chat = self.chats.entry(pid.to_owned()).or_default();
        chat.push_local(local_user_message(&msg_id, &text, wire_images));
        chat.streaming = true;
        if let Some(st) = self.launch.instant.get_mut(pid) {
            st.queued_sends.push(PendingSend { msg_id, text, images, interrupt: None });
        }
        if self.active.as_deref() == Some(pid) {
            self.chat_follow();
        }
    }

    /// Applies model/effort/mode picks to a still-pending instant session and
    /// remembers them so they are forwarded once `POST /sessions` resolves.
    pub(crate) fn update_pending_settings(
        &mut self,
        pid: &str,
        model: Option<String>,
        effort: Option<String>,
        mode: Option<String>,
    ) {
        if let Some(p) = self.launch.pending.iter_mut().find(|s| s.id == pid) {
            if let Some(m) = &model {
                p.model = Some(m.clone()).filter(|s| !s.is_empty());
            }
            if let Some(e) = &effort {
                p.effort = Some(e.clone()).filter(|s| !s.is_empty());
            }
            if let Some(pm) = &mode {
                p.permission_mode = pm.clone();
            }
        }
        if let Some(st) = self.launch.instant.get_mut(pid) {
            if model.is_some() {
                st.pending_model = model;
            }
            if effort.is_some() {
                st.pending_effort = effort;
            }
            if mode.is_some() {
                st.pending_mode = mode;
            }
        }
        self.refresh_session_rows();
    }

    /// Discards an instant pending session deleted or closed from the sidebar
    /// before its background `POST /sessions` finishes.
    pub(crate) fn discard_pending_session(&mut self, pid: &str) {
        if let (Some(placeholder), Some(baseline)) = (
            self.launch.pending.iter().find(|s| s.id == pid),
            self.launch.pending_baseline.get(pid),
        ) {
            // If the bridge already broadcast the real session over WS while
            // POST /sessions was still running, keep it hidden until the stale
            // completion handler deletes it on the bridge.
            if let Some(real_id) = self.find_matching_real_session(placeholder, baseline) {
                self.launch.deleting.insert(real_id);
            }
        }
        self.launch.instant.remove(pid);
        self.launch.pending.retain(|s| s.id != pid);
        self.launch.pending_baseline.remove(pid);
    }

    // ── Sending ────────────────────────────────────────────────────────────

    /// `GroupComposer`'s submit: a folder creates the session there, no
    /// folder hands the message to a direct chat.
    pub(crate) fn submit_new(&mut self, text: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.launch.submitting {
            return;
        }
        self.launch.error = None;
        match self.draft.cwd.clone() {
            Some(cwd) => self.spawn_in_folder(cwd, text, window, cx),
            None => {
                let pasted = std::mem::take(&mut self.pasted_images);
                self.composer.update(cx, |s, cx| s.set_value("", window, cx));
                self.launch_direct(text, pasted, window, cx);
            }
        }
        cx.notify();
    }

    /// `handleSpawnHome`: the stage keeps the message (and reads "Creating
    /// session…") until the session exists; then it opens with the message
    /// sent. A refusal leaves everything in place with the reason.
    fn spawn_in_folder(&mut self, cwd: String, text: String, window: &mut Window, cx: &mut Context<Self>) {
        self.launch.submitting = true;
        let pasted = self.pasted_images.clone();
        let body = json!({
            "cwd": cwd,
            "model": self.draft.model,
            "effort": self.draft.effort,
            // Always explicit: an unset mode would fall back to the host default.
            "permissionMode": self.current_mode(),
            "provider": self.draft_provider(),
            "ungrouped": true,
        });
        // A remote session is created on the remote's own bridge, through its
        // tunnel; port 0 (tunnel down) fails, never local.
        let host = self.draft.host.clone();
        let port = self.host_port(host.as_deref());
        cx.spawn_in(window, async move |this, cx| {
            let res = cx.background_executor().spawn(async move { api::create_session(port, &body) }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.launch.submitting = false;
                match res {
                    Ok(v) => {
                        let id = v["id"].as_str().unwrap_or_default().to_owned();
                        // The stage's composer is the one that sent; if the
                        // user went elsewhere meanwhile, their text there stays.
                        if this.active.is_none() {
                            this.composer.update(cx, |s, cx| s.set_value("", window, cx));
                            this.pasted_images.clear();
                        }
                        this.draft = Draft::default();
                        this.launch.worktree = None;
                        this.note_session_host(&id, host.as_deref());
                        this.launch.expand_to = Some(id.clone());
                        this.select_session(id.clone(), cx);
                        let images = if pasted.is_empty() { Value::Null } else { PastedImage::wire(&pasted) };
                        let text = if text.is_empty() { " ".to_owned() } else { text };
                        this.send_to_session(&id, text, images, &pasted, false);
                        this.composer.update(cx, |s, cx| s.focus(window, cx));
                    }
                    Err(e) => {
                        eprintln!("codiby: could not create a session in {cwd}: {e}");
                        this.launch.error = Some(e);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// `handleDirectChat`: the row and the message with its "Working" now;
    /// the session, once the hosts have been read, takes both over.
    fn launch_direct(&mut self, text: String, pasted: Vec<PastedImage>, window: &mut Window, cx: &mut Context<Self>) {
        let provider = self.draft_provider();
        let host = if self.draft.host_picked { self.draft.host.clone() } else { None };
        let pid = format!("{DIRECT_PREFIX}{}", new_message_id());
        let placeholder: SessionInfo = serde_json::from_value(json!({
            "id": pid,
            "name": direct::DIRECT_SESSION_NAME,
            "cwd": "",
            "status": "open",
            "runtime_status": "starting",
            "provider": provider,
            "permission_mode": self.current_mode(),
            "created_at": crate::app::now_ms(),
            "updated_at": crate::app::now_ms(),
            "last_sent_at": crate::app::now_ms(),
            "remoteId": host,
            "disposable_ttl_ms": direct::DIRECT_TTL_MS,
        }))
        .expect("placeholder session");
        let baseline = self.current_real_session_ids();
        self.launch.pending_baseline.insert(pid.clone(), baseline);
        self.launch.pending.push(placeholder);
        self.refresh_session_rows();

        let msg_id = new_message_id();
        for (i, p) in pasted.iter().enumerate() {
            crate::images::remember(&crate::images::key(&msg_id, i), p.thumb.clone());
        }
        let wire: Vec<WireImage> = pasted.iter().map(|p| WireImage { media_type: p.media_type.to_owned(), data: p.data.clone() }).collect();
        let chat = self.chats.entry(pid.clone()).or_default();
        chat.push_local(local_user_message(&msg_id, &text, wire));
        chat.loaded = true;
        self.select_pending(&pid);

        let images = if pasted.is_empty() { Value::Null } else { PastedImage::wire(&pasted) };
        let mut hosts = vec![(String::new(), "Local".to_owned(), api::server_port())];
        hosts.extend(self.remotes.list.iter().map(|r| (r.id.clone(), if r.name.is_empty() { r.id.clone() } else { r.name.clone() }, r.port())));
        let job = DirectJob {
            hosts,
            sessions: self.sessions.iter().filter(|s| !is_pending(&s.id)).cloned().collect(),
            text: text.clone(),
            here: host.clone().unwrap_or_default(),
            body: json!({
                "name": direct::DIRECT_SESSION_NAME,
                "provider": provider,
                "model": self.draft.model,
                "permissionMode": self.current_mode(),
                "effort": self.draft.effort,
                "disposable_ttl_ms": direct::DIRECT_TTL_MS,
            }),
        };
        // The stage is gone (its choices with it, as the web's composer
        // unmounts); a failure brings back only the message.
        self.draft = Draft::default();
        self.launch.worktree = None;
        cx.spawn_in(window, async move |this, cx| {
            let res = cx.background_executor().spawn(async move { job.run() }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.launch.pending.retain(|s| s.id != pid);
                this.launch.pending_baseline.remove(&pid);
                let from = this.chats.remove(&pid);
                match res {
                    Ok((id, ctx, prompt)) => {
                        for set in this.launch.pending_baseline.values_mut() {
                            set.insert(id.clone());
                        }
                        let chat = this.chats.entry(id.clone()).or_default();
                        if let Some(from) = from {
                            chat.messages = from.messages;
                            chat.rev += 1;
                        }
                        chat.streaming = true;
                        this.launch.direct.insert(id.clone(), ctx);
                        this.note_session_host(&id, host.as_deref());
                        if this.active.as_deref() == Some(pid.as_str()) {
                            this.active = None;
                            this.select_session(id.clone(), cx);
                        } else {
                            this.client_for(&id).subscribe(&id);
                        }
                        this.client_for(&id).send_message_opts(&id, &prompt, images, Some(&msg_id), None);
                    }
                    Err(e) => {
                        // Nothing was created: back to the composer with the message in it.
                        eprintln!("codiby: direct chat: {e}");
                        if this.active.as_deref() == Some(pid.as_str()) {
                            this.active = None;
                            this.composer.update(cx, |s, cx| {
                                s.set_value(text.clone(), window, cx);
                                s.focus(window, cx);
                            });
                        }
                        this.launch.error = Some(e);
                    }
                }
                this.refresh_session_rows();
                cx.notify();
            });
        })
        .detach();
    }

    /// Focus a placeholder row: nothing to subscribe to on any bridge.
    pub(crate) fn select_pending(&mut self, id: &str) {
        if let Some(prev) = self.active.take() {
            if prev != id && !is_pending(&prev) && !self.keep_subscriptions {
                self.activity_left(&prev);
            }
        }
        self.active = Some(id.to_owned());
        self.nav = crate::model::NavView::Sessions;
    }

    /// Sessions list and sidebar again, with the placeholders folded in.
    pub(crate) fn refresh_session_rows(&mut self) {
        self.merge_sessions();
        self.rebuild_sections();
    }

    /// Unfold the folders down to a session created here, once the bridge
    /// has filed it (`ChatApp`'s auto-expand of the active session's group).
    pub(crate) fn expand_to_created(&mut self) {
        let Some(id) = self.launch.expand_to.clone() else { return };
        let Some(p) = &self.prefs else { return };
        let Some(mut cur) = p.map.get(&id).cloned() else { return };
        let mut chain = vec![cur.clone()];
        while let Some(parent) = p.groups.get(&cur).and_then(|g| g.parent_id.clone()) {
            chain.push(parent.clone());
            cur = parent;
        }
        self.expanded_groups.extend(chain);
        self.launch.expand_to = None;
    }

    // ── Direct chat routes ─────────────────────────────────────────────────

    /// Act on a direct chat's route as soon as the agent's turn ends.
    pub(crate) fn check_direct_routes(&mut self, cx: &mut Context<Self>) {
        if self.launch.routes_off {
            return;
        }
        let mut todo = Vec::new();
        for (id, ctx) in &self.launch.direct {
            let Some(chat) = self.chats.get(id) else { continue };
            if chat.streaming {
                continue;
            }
            let Some(last) = direct::last_reply(&chat.messages) else { continue };
            if self.launch.routed.contains(&last.id) {
                continue;
            }
            let Some(route) = last.content.as_str().and_then(|t| direct::parse_route(t, ctx)) else { continue };
            todo.push((id.clone(), last.id.clone(), route));
        }
        for (id, reply, route) in todo {
            self.launch.routed.insert(reply);
            self.deliver_route(id, route, cx);
        }
    }

    /// `deliverDirectRoute`. The direct chat is deleted once its request has
    /// landed elsewhere: everything it held travels with the handoff.
    fn deliver_route(&mut self, temp: String, route: Route, cx: &mut Context<Self>) {
        self.launch.direct.remove(&temp);
        let temp_port = self.port_for(&temp);
        if let Route::Here { title } = route {
            std::thread::spawn(move || {
                let _ = api::send_json(temp_port, "POST", &format!("/sessions/{temp}/update"), &json!({"disposable": false}));
                let _ = api::send_json(temp_port, "POST", &format!("/sessions/{temp}/update"), &json!({"name": title}));
            });
            return;
        }
        let (text, images) = self.chats.get(&temp).map(|c| direct::handoff(&c.messages)).unwrap_or_default();
        let provider = self.sessions.iter().find(|s| s.id == temp).map(|s| s.provider.clone()).unwrap_or_default();
        let (host, port, step): (Option<String>, u16, Box<dyn FnOnce(u16) -> Result<String, String> + Send>) = match route {
            Route::Continue { session_id, host, archived } => {
                let host = Some(host).filter(|h| !h.is_empty());
                let port = self.host_port(host.as_deref());
                (host, port, Box::new(move |port| {
                    if archived {
                        api::send_json(port, "POST", &format!("/sessions/{session_id}/update"), &json!({"status": "open"})).map_err(|e| e.to_string())?;
                    }
                    Ok(session_id)
                }))
            }
            Route::New { host, cwd, title } => {
                let host = Some(host).filter(|h| !h.is_empty());
                let port = self.host_port(host.as_deref());
                let body = json!({"cwd": cwd, "name": title, "provider": if provider.is_empty() { None } else { Some(provider) }, "ungrouped": true});
                (host, port, Box::new(move |port| Ok(api::create_session(port, &body)?["id"].as_str().unwrap_or_default().to_owned())))
            }
            Route::Here { .. } => unreachable!(),
        };
        cx.spawn(async move |this, cx| {
            let res = cx.background_executor().spawn(async move { step(port) }).await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(target) if !target.is_empty() => {
                        this.note_session_host(&target, host.as_deref());
                        this.select_session(target.clone(), cx);
                        let wire = Value::Array(images.iter().map(|i| json!({"media_type": i.media_type, "data": i.data})).collect());
                        let wire = if images.is_empty() { Value::Null } else { wire };
                        let text = if text.is_empty() { " ".to_owned() } else { text };
                        this.send_to_session_wire(&target, text, wire, images, false);
                        this.chats.remove(&temp);
                        std::thread::spawn(move || {
                            let _ = api::send_json(temp_port, "POST", &format!("/sessions/{temp}/delete"), &json!({}));
                        });
                    }
                    Ok(_) => {}
                    Err(e) => eprintln!("codiby: direct chat route failed: {e}"),
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ── Git and the Worktree form ──────────────────────────────────────────

    /// Folder shown on the centered stage: the active empty session's cwd, else the draft's.
    pub(crate) fn stage_cwd(&self) -> Option<String> {
        self.composer_session()
            .map(|s| s.cwd.clone())
            .filter(|c| !c.is_empty())
            .or_else(|| self.draft.cwd.clone())
    }

    /// Host shown on the centered stage: the active empty session's remote, else the draft's.
    pub(crate) fn stage_host(&self) -> Option<String> {
        match self.composer_session() {
            Some(s) => s.remote_id.clone(),
            None => self.draft.host.clone(),
        }
    }

    fn stage_git_key(&self) -> Option<String> {
        let cwd = self.stage_cwd()?;
        Some(format!("{}|{cwd}", self.stage_host().as_deref().unwrap_or("")))
    }

    pub(crate) fn stage_git(&self) -> Option<&GitInfo> {
        self.launch.git.get(&self.stage_git_key()?)?.as_ref()
    }

    /// Reads `/git/info` for the stage's folder, once per host and folder.
    pub(crate) fn ensure_stage_git(&mut self, cx: &mut Context<Self>) {
        let Some(key) = self.stage_git_key() else { return };
        if self.launch.git.contains_key(&key) {
            return;
        }
        self.launch.git.insert(key.clone(), None);
        let cwd = self.stage_cwd().unwrap_or_default();
        let port = self.host_port(self.stage_host().as_deref());
        cx.spawn(async move |this, cx| {
            let path = format!("/git/info?path={}", crate::app::urlencode(&cwd));
            let info = cx.background_executor().spawn(async move { api::get_json_within(port, &path, 6000) }).await;
            let _ = this.update(cx, |this, cx| {
                match info {
                    Ok(v) => {
                        this.launch.git.insert(key, Some(GitInfo::parse(&v)));
                    }
                    Err(e) => {
                        crate::shell::log_main(&format!("git info for {key}: {e}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle_worktree_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.launch.worktree.take().is_some() {
            return;
        }
        let branch = cx.new(|cx| InputState::new(window, cx).placeholder("new-branch-name"));
        let sub = cx.subscribe_in(&branch, window, |this, _, ev: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = ev {
                this.create_worktree(window, cx);
            }
        });
        branch.update(cx, |s, cx| s.focus(window, cx));
        self.launch.worktree = Some(WorktreeForm { branch, running: false, log: None, error: None, _sub: sub });
    }

    /// Point the draft (or active empty session) at a worktree of the repository.
    fn use_worktree(&mut self, path: String, cx: &mut Context<Self>) {
        if let Some(sid) = self.active.clone().filter(|id| self.is_session_empty(id)) {
            self.switch_empty_session(sid, None, Some(path), None, cx);
            return;
        }
        let main = self.stage_git().and_then(|g| g.worktrees.first().map(|w| w.0.clone()).or_else(|| g.top_level.clone()));
        self.draft.worktree_origin = main.filter(|m| *m != path);
        self.draft.cwd = Some(path);
        self.launch.worktree = None;
    }

    fn create_worktree(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(info) = self.stage_git().cloned() else { return };
        let Some(repo) = info.top_level.clone() else { return };
        let Some(form) = &mut self.launch.worktree else { return };
        let branch = form.branch.read(cx).value().trim().to_owned();
        if branch.is_empty() || form.running {
            return;
        }
        form.running = true;
        form.error = None;
        form.log = None;
        let pm = info.package_manager.clone().filter(|p| ["npm", "pnpm", "yarn", "bun"].contains(&p.as_str())).unwrap_or_else(|| "npm".into());
        let body = json!({
            "repo_path": repo,
            "branch": branch,
            "new_branch": true,
            "copy_env": info.has_env,
            "install_deps": false,
            "copy_node_modules": false,
            "link_node_modules": true,
            "package_manager": pm,
            "pull_source": false,
        });
        let port = self.host_port(self.stage_host().as_deref());
        let (tx, rx) = async_channel::unbounded::<Result<String, String>>();
        let (log_tx, log_rx) = async_channel::unbounded::<String>();
        std::thread::spawn(move || {
            let res = api::create_worktree(port, &body, |line| {
                let _ = log_tx.send_blocking(line);
            });
            let _ = tx.send_blocking(res);
        });
        cx.spawn_in(window, async move |this, cx| {
            while let Ok(line) = log_rx.recv().await {
                let _ = this.update(cx, |this, cx| {
                    if let Some(f) = &mut this.launch.worktree {
                        f.log = Some(line);
                        cx.notify();
                    }
                });
            }
            let res = rx.recv().await.unwrap_or_else(|_| Err("worktree creation stopped".into()));
            let _ = this.update_in(cx, |this, window, cx| {
                match res {
                    Ok(path) => {
                        if let Some(sid) = this.active.clone().filter(|id| this.is_session_empty(id)) {
                            this.switch_empty_session(sid, None, Some(path), None, cx);
                        } else {
                            this.draft.worktree_origin = Some(repo);
                            this.draft.cwd = Some(path);
                            this.launch.worktree = None;
                        }
                        this.composer.update(cx, |s, cx| s.focus(window, cx));
                    }
                    Err(e) => {
                        if let Some(f) = &mut this.launch.worktree {
                            f.running = false;
                            f.error = Some(e);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ── Rendering ──────────────────────────────────────────────────────────

    /// "with [Claude ▾]": the provider of the session about to be created (or active empty session).
    pub(crate) fn render_provider_select(&self, cx: &mut Context<Self>) -> AnyElement {
        let open = self.open_menu == Some(Menu::Provider);
        let provider = self.composer_provider();
        div()
            .relative()
            .child(
                div()
                    .id("new-provider")
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(6.))
                    .rounded(px(6.))
                    .text_color(theme::zinc_100())
                    .font_weight(FontWeight::SEMIBOLD)
                    .hover(|s| s.bg(theme::surface_light()))
                    .when(open, |d| d.bg(theme::surface_light()))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_menu(Menu::Provider);
                        cx.notify();
                    }))
                    .child(div().size(px(12.)).rounded(px(3.5)).bg(provider_color(&provider)))
                    .child(provider_label(&provider))
                    .child(icon(IconName::ChevronDown, 16., theme::zinc_600())),
            )
            .when(open, |d| d.child(self.render_menu(Menu::Provider, Anchor::TopLeft, cx)))
            .into_any_element()
    }

    /// The error or "Creating session…" line between the headline and the composer.
    pub(crate) fn render_stage_status(&self) -> Option<AnyElement> {
        let (text, color) = match (&self.launch.error, self.launch.submitting) {
            (Some(e), _) => (e.clone(), theme::red_400()),
            (None, true) => ("Creating session…".to_owned(), theme::zinc_400()),
            (None, false) => return None,
        };
        Some(div().id("stage-status").px(px(12.)).text_size(px(14.)).text_color(color).child(text).into_any_element())
    }

    /// Worktree toggle and current branch under the composer, and the form.
    pub(crate) fn render_stage_footer(&self, cx: &mut Context<Self>) -> AnyElement {
        let git = self.stage_git();
        let is_git = git.is_some_and(|g| g.is_git);
        let open = self.launch.worktree.is_some();
        let button = div()
            .id("stage-worktree")
            .flex()
            .items_center()
            .gap(px(6.))
            .px(px(8.))
            .py(px(4.))
            .rounded(px(4.))
            .text_size(px(12.))
            .text_color(if open { theme::zinc_200() } else { theme::zinc_500() })
            .when(open, |d| d.bg(theme::surface_light()))
            .when(!is_git, |d| d.opacity(0.4))
            .when(is_git, |d| {
                d.cursor_pointer().hover(|s| s.text_color(theme::zinc_300())).on_click(cx.listener(|this, _, window, cx| {
                    this.toggle_worktree_form(window, cx);
                    cx.notify();
                }))
            })
            .child(icon(IconName::GitFork, 12., theme::zinc_500()))
            .child("Worktree")
            .child(icon(IconName::ChevronDown, 12., theme::zinc_500()));
        let branch = git.filter(|g| g.is_git).and_then(|g| g.branch.clone()).map(|b| {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(8.))
                .py(px(4.))
                .text_size(px(12.))
                .text_color(theme::zinc_400())
                .child(icon(IconName::GitBranch, 12., theme::zinc_500()))
                .child(b)
        });
        let row = div().flex().justify_end().items_center().gap(px(4.)).pr(px(12.)).child(button).children(branch);
        let mut col = div().flex().flex_col().gap(px(8.)).child(row);
        if let (Some(form), Some(info)) = (&self.launch.worktree, git.filter(|g| g.is_git)) {
            col = col.child(self.render_worktree_form(form, info, cx));
        }
        col.into_any_element()
    }

    fn render_worktree_form(&self, form: &WorktreeForm, info: &GitInfo, cx: &mut Context<Self>) -> AnyElement {
        let mut list = div().flex().flex_col().gap(px(2.));
        for (i, (path, branch)) in info.worktrees.iter().skip(1).enumerate() {
            let p = path.clone();
            list = list.child(
                div()
                    .id(("stage-wt", i))
                    .h(px(28.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(12.))
                    .hover(|s| s.bg(theme::surface_light()))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.use_worktree(p.clone(), cx);
                        this.composer.update(cx, |s, cx| s.focus(window, cx));
                        cx.notify();
                    }))
                    .child(div().text_color(theme::green_400()).child(branch.clone()))
                    .child(div().flex_1().min_w_0().truncate().text_color(theme::zinc_600()).child(crate::format::short_cwd(path))),
            );
        }
        let create = div()
            .id("stage-wt-create")
            .h(px(28.))
            .px(px(12.))
            .rounded(px(6.))
            .flex()
            .items_center()
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(gpui_kit::white())
            .bg(theme::rgb(0x6d4ee0))
            .when(form.running, |d| d.opacity(0.6))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, window, cx| {
                this.create_worktree(window, cx);
                cx.notify();
            }))
            .child(if form.running { "Creating…" } else { "Create worktree" });
        div()
            .mx(px(12.))
            .p(px(14.))
            .rounded(px(12.))
            .border_1()
            .border_color(theme::border())
            .flex()
            .flex_col()
            .gap(px(10.))
            .when(info.worktrees.len() > 1, |d| {
                d.child(div().text_size(px(11.)).text_color(theme::zinc_500()).child("Existing worktrees")).child(list)
            })
            .child(div().text_size(px(11.)).text_color(theme::zinc_500()).child("New worktree on a new branch"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex_1()
                            .h(px(28.))
                            .px(px(8.))
                            .rounded(px(6.))
                            .bg(theme::surface_light())
                            .border_1()
                            .border_color(theme::border())
                            .flex()
                            .items_center()
                            .child(Input::new(&form.branch).appearance(false).text_size(px(12.)).text_color(theme::zinc_200())),
                    )
                    .child(create),
            )
            .when_some(form.log.clone().filter(|_| form.running), |d, l| {
                d.child(div().truncate().text_size(px(11.)).font_family("Menlo").text_color(theme::zinc_500()).child(l))
            })
            .when_some(form.error.clone(), |d, e| d.child(div().text_size(px(11.)).text_color(theme::red_400()).child(e)))
            .into_any_element()
    }
}

/// Pure emptiness predicate for a loaded chat thread: only true when loaded,
/// idle, nothing queued, and no user/assistant/tool messages exist yet.
pub(crate) fn chat_is_empty(loaded: bool, streaming: bool, has_queued: bool, messages: &[crate::api::ChatMessage]) -> bool {
    if !loaded || streaming || has_queued {
        return false;
    }
    !messages
        .iter()
        .any(|m| matches!(m.role.as_str(), "user" | "assistant") || m.tool_name.is_some())
}

/// Replaces `from` with `to` inside any Dia split group so an instant session
/// promoted to a real id (or replaced on provider switch) keeps its pane slot.
pub(crate) fn replace_id_in_splits(groups: &mut [Vec<String>], from: &str, to: &str) -> bool {
    let mut changed = false;
    for g in groups.iter_mut() {
        for slot in g.iter_mut() {
            if slot == from {
                *slot = to.to_owned();
                changed = true;
            }
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn placeholder_ids_are_pending() {
        assert!(is_pending(&format!("{DIRECT_PREFIX}x")));
        assert!(is_pending(&format!("{INSTANT_PREFIX}x")));
        assert!(is_instant_pending(&format!("{INSTANT_PREFIX}x")));
        assert!(!is_instant_pending(&format!("{DIRECT_PREFIX}x")));
        assert!(!is_pending("0b5f0c8e-1"));
    }

    #[::core::prelude::v1::test]
    fn chat_is_empty_blocks_unloaded_streaming_or_messaged_threads() {
        let sys: crate::api::ChatMessage = serde_json::from_value(json!({"id": "s1", "role": "system", "content": "Connected"})).unwrap();
        let usr: crate::api::ChatMessage = serde_json::from_value(json!({"id": "u1", "role": "user", "content": "hi"})).unwrap();
        assert!(!chat_is_empty(false, false, false, &[]));
        assert!(!chat_is_empty(true, true, false, &[]));
        assert!(!chat_is_empty(true, false, true, &[]));
        assert!(chat_is_empty(true, false, false, &[]));
        assert!(chat_is_empty(true, false, false, std::slice::from_ref(&sys)));
        assert!(!chat_is_empty(true, false, false, &[sys, usr]));
    }

    #[::core::prelude::v1::test]
    fn replace_id_in_splits_preserves_slot_position() {
        let mut groups = vec![vec!["a".to_owned(), "pending:instant:1".to_owned(), "c".to_owned()]];
        assert!(replace_id_in_splits(&mut groups, "pending:instant:1", "real-42"));
        assert_eq!(groups[0], vec!["a", "real-42", "c"]);
        assert!(!replace_id_in_splits(&mut groups, "missing", "x"));
    }

    #[::core::prelude::v1::test]
    fn git_info_reads_the_worktrees() {
        let g = GitInfo::parse(&json!({
            "is_git": true, "branch": "main", "top_level": "/r",
            "worktrees": [{"path": "/r", "branch": "main"}, {"path": "/r/.worktrees/x", "branch": "x"}],
            "has_env": true, "package_manager": "bun",
        }));
        assert!(g.is_git && g.has_env);
        assert_eq!(g.worktrees[1], ("/r/.worktrees/x".into(), "x".into()));
        assert!(!GitInfo::parse(&json!({"is_git": false})).is_git);
    }
}

/// `CODIBY_SNAPSHOT_NEWSEND='<folder>|<text>[|<image.png>]'` (empty folder:
/// a direct chat) sends from the new-session stage and draws the moment
/// after Enter (`<stem>-0.png`), half a second on (`-1`) and once the
/// session is up (`-2`), then deletes the session it created.
#[cfg(feature = "snapshot")]
pub(crate) mod snapshot {
    use std::time::Duration;

    use gpui_kit::*;

    use crate::app::CodibyApp;

    fn save(window: AnyWindowHandle, path: &str, cx: &mut AsyncApp) {
        let _ = cx.update_window(window, |_, window, _| window.refresh());
        match cx.update_window(window, |_, window, cx| crate::snapshot_frame(window, cx)) {
            Ok(Ok(img)) => match img.save(path) {
                Ok(()) => eprintln!("snapshot: wrote {path}"),
                Err(e) => eprintln!("snapshot: save failed: {e}"),
            },
            Ok(Err(e)) | Err(e) => eprintln!("snapshot: render failed: {e}"),
        }
    }

    pub(crate) fn run(view: Entity<CodibyApp>, window: AnyWindowHandle, path: String, spec: String, cx: &mut App) {
        let mut parts = spec.splitn(3, '|');
        let folder = parts.next().unwrap_or("").to_owned();
        let text = parts.next().unwrap_or("Reply with the single word: ok").to_owned();
        let image = parts.next().map(str::to_owned);
        let stem = path.trim_end_matches(".png").to_owned();
        cx.spawn(async move |cx| {
            cx.background_executor().timer(Duration::from_millis(3000)).await;
            let _ = cx.update_window(window, |_, window, cx| {
                view.update(cx, |app, cx| {
                    app.launch.routes_off = true;
                    app.active = None;
                    app.nav = crate::model::NavView::Sessions;
                    app.draft.cwd = Some(folder.clone()).filter(|f| !f.is_empty());
                    if let Some(p) = image.as_deref().and_then(|p| crate::composer::PastedImage::from_path(std::path::Path::new(p))) {
                        app.pasted_images.push(p);
                    }
                    app.composer.update(cx, |s, cx| {
                        s.set_value(text.clone(), window, cx);
                        s.focus(window, cx);
                    });
                    cx.notify();
                })
            });
            cx.background_executor().timer(Duration::from_millis(600)).await;
            save(window, &format!("{stem}-before.png"), cx);
            let _ = cx.update_window(window, |_, window, cx| view.update(cx, |app, cx| app.submit(window, cx)));
            cx.background_executor().timer(Duration::from_millis(50)).await;
            save(window, &format!("{stem}-0.png"), cx);
            cx.background_executor().timer(Duration::from_millis(500)).await;
            save(window, &format!("{stem}-1.png"), cx);
            // Until a real session is open (or ten seconds), then a moment more.
            for _ in 0..40 {
                let up = cx.update(|cx| view.read(cx).active.clone().is_some_and(|id| !super::is_pending(&id)));
                if up {
                    break;
                }
                cx.background_executor().timer(Duration::from_millis(250)).await;
            }
            cx.background_executor().timer(Duration::from_millis(2500)).await;
            save(window, &format!("{stem}-2.png"), cx);
            let (id, port, state) = cx
                .update(|cx| {
                    let app = view.read(cx);
                    let id = app.active.clone().filter(|id| !super::is_pending(id));
                    let port = id.as_deref().map(|id| app.port_for(id)).unwrap_or(0);
                    let state = id.as_deref().and_then(|id| app.chats.get(id)).map(|c| {
                        format!(
                            "messages={} streaming={} user={:?}",
                            c.messages.len(),
                            c.streaming,
                            c.messages.iter().filter(|m| m.role == "user").map(|m| (m.text(), m.images.len(), m.local)).collect::<Vec<_>>()
                        )
                    });
                    (id, port, state)
                });
            eprintln!("newsend: active={id:?} {}", state.unwrap_or_default());
            if let Some(id) = id {
                let res = crate::api::send_json(port, "POST", &format!("/sessions/{id}/delete"), &serde_json::json!({}));
                eprintln!("newsend: deleted {id}: {}", if res.is_ok() { "ok" } else { "failed" });
            }
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    }
}
