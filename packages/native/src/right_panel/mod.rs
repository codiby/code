//! Right side panel (`FileExplorer.tsx` docked right of the chat) plus the
//! chat-header drawers (`ResourcesPanel.tsx`, `AgentsPanel.tsx`) and the
//! read-only file preview that opens when a file is clicked.
//!
//! State lives in `CodibyApp::right`; each area renders from its own file:
//! `explorer.rs` (panel, icon rail, file tree), `changes.rs` (git changes),
//! `search.rs`, `cards.rs` (notes, MCP servers), `drawers.rs`, `preview.rs`.

// Notes and Tools & MCP are off the side rail for now; their cards stay for a later slot.
#[allow(dead_code)]
mod cards;
mod changes;
mod drawers;
mod explorer;
mod preview;
mod search;

use std::collections::{HashMap, HashSet};

use gpui_kit::component::input::{InputEvent, InputState, TextareaState};
use gpui_kit::*;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::api;
use crate::app::CodibyApp;

pub(crate) use preview::Preview;

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct FileEntry {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub path: String,
}

impl FileEntry {
    pub fn is_dir(&self) -> bool {
        self.kind == "dir"
    }
}

/// `GitModifiedState` in `FileExplorer.tsx`.
#[derive(Default)]
pub(crate) struct GitState {
    pub staged: HashSet<String>,
    pub unstaged: HashSet<String>,
    pub untracked: HashSet<String>,
    pub stats: HashMap<String, (u64, u64)>,
}

impl GitState {
    pub fn count(&self) -> usize {
        self.staged.union(&self.unstaged).count()
    }
}

#[derive(Deserialize)]
struct GitEntry {
    path: String,
    #[serde(default)]
    staged: bool,
    #[serde(default)]
    untracked: bool,
    additions: Option<u64>,
    deletions: Option<u64>,
}

/// The rail's card tabs, in `DEFAULT_CARD_ORDER`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Card {
    #[allow(dead_code)]
    Notes,
    Files,
    Changes,
    ToolsMcp,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Compare {
    Uncommitted,
    Branch,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Drawer {
    Resources,
    Agents,
}

/// An image resource fetched for its card and the viewer.
#[derive(Clone)]
pub(crate) enum ResPic {
    Loading,
    Ready { thumb: crate::images::Picture, bytes: std::sync::Arc<Vec<u8>> },
    Failed,
}

pub(crate) fn res_key(sid: &str, rid: &str) -> String {
    format!("{sid}/{rid}")
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct Resource {
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub ext: String,
    #[serde(default)]
    pub size: f64,
    #[serde(default, rename = "createdAt")]
    pub created_at: f64,
}

/// `SubagentTask` in `claude-client.ts`.
#[derive(Clone, Debug, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Task {
    pub task_id: String,
    pub tool_use_id: Option<String>,
    pub task_type: String,
    pub description: String,
    pub subagent_type: Option<String>,
    pub workflow_name: Option<String>,
    pub status: String,
    pub spawn_depth: f64,
    pub started_at: f64,
    pub ended_at: Option<f64>,
    pub total_tokens: f64,
    pub tool_uses: f64,
    pub duration_ms: f64,
    pub last_tool_name: Option<String>,
    pub progress: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[allow(dead_code)]
pub(crate) struct McpServer {
    pub name: String,
    #[serde(default, rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub command: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct SearchHit {
    pub file: String,
    pub line: u64,
    pub text: String,
}

#[derive(Clone, Debug, Deserialize, Default)]
pub(crate) struct Notes {
    #[serde(default)]
    pub content: String,
    #[serde(default)]
    pub revision: f64,
}

pub(crate) struct RightPanel {
    /// Titlebar Show/Hide file explorer toggle (`explorerCollapsed`).
    pub collapsed: bool,
    pub tab: Card,
    pub search_active: bool,
    pub session: Option<String>,
    pub root: Option<String>,
    /// Directory listings by path (the web's `filesCache`).
    pub dirs: HashMap<String, Vec<FileEntry>>,
    pub expanded: HashSet<String>,
    pub loading: HashSet<String>,
    pub files_open: bool,
    pub git: GitState,
    pub compare: Compare,
    pub base_branch: Option<String>,
    pub changes_open: bool,
    pub mcp: Vec<McpServer>,
    #[allow(dead_code)]
    pub mcp_open: bool,
    pub notes: Option<Notes>,
    pub notes_input: Option<Entity<TextareaState>>,
    pub notes_saving: bool,
    pub search_input: Option<Entity<InputState>>,
    pub ignore_input: Option<Entity<InputState>>,
    pub case_sensitive: bool,
    pub search_query: String,
    pub search_results: Vec<SearchHit>,
    pub searching: bool,
    pub search_seq: u64,
    pub search_collapsed: HashSet<String>,
    pub drawer: Option<Drawer>,
    pub resources: Vec<Resource>,
    pub resources_loading: bool,
    /// Image resources' thumbnails and bytes, by `<session>/<resource id>`.
    pub resource_pics: std::collections::HashMap<String, ResPic>,
    pub resource_filter: &'static str,
    pub agent_filter: &'static str,
    pub selected_task: Option<String>,
    /// Session id → task id → task, from `session_state` and `task_update`.
    pub tasks: HashMap<String, HashMap<String, Task>>,
    pub preview: Option<Preview>,
    pub tree_scroll: UniformListScrollHandle,
}

impl Default for RightPanel {
    fn default() -> Self {
        Self {
            collapsed: false,
            tab: Card::Files,
            search_active: false,
            session: None,
            root: None,
            dirs: HashMap::new(),
            expanded: HashSet::new(),
            loading: HashSet::new(),
            files_open: true,
            git: GitState::default(),
            compare: Compare::Branch,
            base_branch: None,
            changes_open: true,
            mcp: Vec::new(),
            mcp_open: false,
            notes: None,
            notes_input: None,
            notes_saving: false,
            search_input: None,
            ignore_input: None,
            case_sensitive: false,
            search_query: String::new(),
            search_results: Vec::new(),
            searching: false,
            search_seq: 0,
            search_collapsed: HashSet::new(),
            drawer: None,
            resources: Vec::new(),
            resources_loading: false,
            resource_pics: Default::default(),
            resource_filter: "all",
            agent_filter: "all",
            selected_task: None,
            tasks: HashMap::new(),
            preview: None,
            tree_scroll: UniformListScrollHandle::new(),
        }
    }
}

/// Percent-encodes a query value (`encodeURIComponent`).
pub(crate) fn enc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub(crate) fn dirname(p: &str) -> String {
    match p.rfind('/') {
        Some(0) | None => "/".into(),
        Some(i) => p[..i].to_owned(),
    }
}

impl CodibyApp {
    /// `GET <path>` off the UI thread, then `done` back on it.
    pub(crate) fn rp_get<T>(
        &mut self,
        path: String,
        cx: &mut Context<Self>,
        done: impl FnOnce(&mut Self, anyhow::Result<T>, &mut Context<Self>) + 'static,
    ) where
        T: DeserializeOwned + Send + 'static,
    {
        let port = self.active_port();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { api::get_json(port, &path).and_then(|v| Ok(serde_json::from_value::<T>(v)?)) })
                .await;
            let _ = this.update(cx, |this, cx| {
                done(this, res, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Called from `render`: follows the active session (its cwd is the tree
    /// root) and creates the text inputs the panel needs once a window exists.
    pub(crate) fn sync_right_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.right.search_input.is_none() {
            self.create_panel_inputs(window, cx);
        }
        if let Some(p) = self.right.preview.as_mut() {
            p.ensure_editor(window, cx);
        }
        let (sid, cwd) = match self.active_session() {
            Some(s) => (Some(s.id.clone()), Some(s.cwd.clone()).filter(|c| !c.is_empty())),
            None => (None, None),
        };
        if sid != self.right.session {
            self.right.session = sid.clone();
            self.right.preview = None;
            self.right.notes = None;
            self.right.resources.clear();
            self.right.selected_task = None;
            if let Some(id) = sid {
                self.load_notes(&id, window, cx);
                self.load_resources(&id, cx);
            }
        }
        if cwd != self.right.root {
            self.right.root = cwd.clone();
            self.right.expanded.clear();
            self.right.git = GitState::default();
            self.right.base_branch = None;
            self.right.search_results.clear();
            if let Some(root) = cwd {
                self.load_dir(root.clone(), cx);
                self.load_base_branch(root.clone(), cx);
                self.refresh_git(cx);
                self.load_mcp(root, cx);
            }
            #[cfg(feature = "snapshot")]
            self.apply_snapshot_state(window, cx);
        }
    }

    /// `CODIBY_SNAPSHOT_RIGHT="tab=changes;drawer=agents;expand=<dir>;open=<file>;search=<q>;collapsed"`
    /// puts the panel in a given state for an offscreen snapshot.
    #[cfg(feature = "snapshot")]
    fn apply_snapshot_state(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(spec) = std::env::var("CODIBY_SNAPSHOT_RIGHT") else { return };
        for part in spec.split(';').map(str::trim).filter(|p| !p.is_empty()) {
            let (k, v) = part.split_once('=').unwrap_or((part, ""));
            match k {
                "tab" => {
                    self.right.tab = match v {
                        "notes" => Card::Notes,
                        "changes" => Card::Changes,
                        "mcp" => Card::ToolsMcp,
                        _ => Card::Files,
                    }
                }
                "mcp_open" => self.right.mcp_open = true,
                "compare" => self.right.compare = if v == "uncommitted" { Compare::Uncommitted } else { Compare::Branch },
                "drawer" => self.right.drawer = Some(if v == "agents" { Drawer::Agents } else { Drawer::Resources }),
                "expand" => {
                    self.right.expanded.insert(v.to_owned());
                    self.load_dir(v.to_owned(), cx);
                }
                "open" => self.open_file(v.to_owned(), cx),
                "collapsed" => self.right.collapsed = true,
                "search" => {
                    self.right.search_active = true;
                    if let Some(i) = self.right.search_input.clone() {
                        let q = v.to_owned();
                        i.update(cx, |s, cx| s.set_value(q, window, cx));
                    }
                    self.run_search(cx);
                }
                _ => {}
            }
        }
    }

    fn create_panel_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search in files..."));
        let ignore = cx.new(|cx| InputState::new(window, cx).placeholder("files to exclude (e.g. *.lock, dist/**)"));
        let notes = cx.new(|cx| TextareaState::new(window, cx).placeholder("Notes, decisions and follow-ups…"));
        self._subs.push(cx.subscribe(&search, |this, _, ev: &InputEvent, cx| {
            if let InputEvent::Change = ev {
                this.run_search(cx);
            }
        }));
        self._subs.push(cx.subscribe(&ignore, |this, _, ev: &InputEvent, cx| {
            if let InputEvent::Change = ev {
                this.run_search(cx);
            }
        }));
        self._subs.push(cx.subscribe(&notes, |_, _, ev: &InputEvent, cx| {
            if let InputEvent::Change = ev {
                cx.notify();
            }
        }));
        self.right.search_input = Some(search);
        self.right.ignore_input = Some(ignore);
        self.right.notes_input = Some(notes);
    }

    pub(crate) fn load_dir(&mut self, path: String, cx: &mut Context<Self>) {
        self.right.loading.insert(path.clone());
        let key = path.clone();
        self.rp_get::<Vec<FileEntry>>(format!("/files?path={}", enc(&path)), cx, move |this, res, _| {
            this.right.loading.remove(&key);
            this.right.dirs.insert(key, res.unwrap_or_default());
        });
    }

    /// Expands or collapses a folder; a cached listing shows at once and is
    /// refreshed behind it, as `DirNode.toggle` does.
    pub(crate) fn toggle_dir(&mut self, path: String, cx: &mut Context<Self>) {
        if !self.right.expanded.remove(&path) {
            self.right.expanded.insert(path.clone());
            self.load_dir(path, cx);
        }
        cx.notify();
    }

    pub(crate) fn refresh_git(&mut self, cx: &mut Context<Self>) {
        let Some(root) = self.right.root.clone() else { return };
        let base = match self.right.compare {
            Compare::Branch => self.right.base_branch.clone(),
            Compare::Uncommitted => None,
        };
        // Branch mode waits for the base branch so the first paint isn't the
        // wrong list.
        if self.right.compare == Compare::Branch && base.is_none() {
            return;
        }
        let mut path = format!("/git/changes?root={}", enc(&root));
        if let Some(b) = &base {
            path.push_str(&format!("&base={}", enc(b)));
        }
        self.rp_get::<Vec<GitEntry>>(path, cx, move |this, res, _| {
            if this.right.root.as_deref() != Some(root.as_str()) {
                return;
            }
            let mut git = GitState::default();
            for e in res.unwrap_or_default() {
                if e.staged {
                    git.staged.insert(e.path.clone());
                } else {
                    git.unstaged.insert(e.path.clone());
                }
                if e.untracked {
                    git.untracked.insert(e.path.clone());
                }
                if e.additions.is_some() || e.deletions.is_some() {
                    git.stats.insert(e.path, (e.additions.unwrap_or(0), e.deletions.unwrap_or(0)));
                }
            }
            this.right.git = git;
        });
    }

    /// The "vs base" ref: the branch this one was cut from, else a trunk name.
    fn load_base_branch(&mut self, root: String, cx: &mut Context<Self>) {
        #[derive(Deserialize)]
        struct Info {
            parent_branch: Option<String>,
        }
        #[derive(Deserialize)]
        struct Branches {
            #[serde(default)]
            local: Vec<String>,
            #[serde(default)]
            remote: Vec<String>,
        }
        let port = self.active_port();
        let r = root.clone();
        cx.spawn(async move |this, cx| {
            let pick = cx
                .background_executor()
                .spawn(async move {
                    let info: Option<Info> =
                        api::get_json(port, &format!("/git/info?path={}", enc(&r))).ok().and_then(|v| serde_json::from_value(v).ok());
                    let br: Branches = api::get_json(port, &format!("/git/branches?cwd={}", enc(&r)))
                        .ok()
                        .and_then(|v| serde_json::from_value(v).ok())
                        .unwrap_or(Branches { local: vec![], remote: vec![] });
                    let all: Vec<&String> = br.local.iter().chain(br.remote.iter()).collect();
                    info.and_then(|i| i.parent_branch)
                        .or_else(|| ["main", "master", "develop", "trunk"].iter().find(|b| all.iter().any(|a| a == *b)).map(|s| s.to_string()))
                        .or_else(|| br.local.first().cloned())
                        .unwrap_or_else(|| "main".into())
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.right.root.as_deref() == Some(root.as_str()) {
                    this.right.base_branch = Some(pick);
                    this.refresh_git(cx);
                }
            });
        })
        .detach();
    }

    fn load_mcp(&mut self, root: String, cx: &mut Context<Self>) {
        self.rp_get::<Vec<McpServer>>(format!("/mcp-servers?cwd={}", enc(&root)), cx, |this, res, _| {
            this.right.mcp = res.unwrap_or_default();
        });
    }

    pub(crate) fn load_resources(&mut self, sid: &str, cx: &mut Context<Self>) {
        if crate::new_session::is_pending(sid) {
            self.right.resources.clear();
            self.right.resources_loading = false;
            return;
        }
        self.right.resources_loading = true;
        let sid_owned = sid.to_owned();
        self.rp_get::<Vec<Resource>>(format!("/sessions/{}/resources", enc(sid)), cx, move |this, res, cx| {
            if this.right.session.as_deref() == Some(sid_owned.as_str()) {
                this.right.resources = res.unwrap_or_default();
                this.right.resources_loading = false;
                this.load_resource_pics(&sid_owned, cx);
            }
        });
    }

    /// Fetches the image resources not fetched yet (one after another, off
    /// the main thread) and makes each card's thumbnail as it arrives.
    pub(crate) fn load_resource_pics(&mut self, sid: &str, cx: &mut Context<Self>) {
        // Only the shown session's pictures stay: their bytes back the viewer.
        let prefix = format!("{sid}/");
        self.right.resource_pics.retain(|k, _| k.starts_with(&prefix));
        let todo: Vec<String> = self
            .right
            .resources
            .iter()
            .filter(|r| r.kind == "image" && !r.id.is_empty())
            .filter(|r| !self.right.resource_pics.contains_key(&res_key(sid, &r.id)))
            .map(|r| r.id.clone())
            .collect();
        if todo.is_empty() {
            return;
        }
        for rid in &todo {
            self.right.resource_pics.insert(res_key(sid, rid), ResPic::Loading);
        }
        let port = self.port_for(sid);
        let sid = sid.to_owned();
        cx.spawn(async move |this, cx| {
            for rid in todo {
                let path = format!("/sessions/{}/resources/{}/raw", enc(&sid), enc(&rid));
                let pic = cx
                    .background_executor()
                    .spawn(async move {
                        let bytes = crate::api::get_bytes(port, &path).ok()?;
                        let thumb = crate::images::thumbnail(&bytes, 392, 240)?;
                        Some(ResPic::Ready { thumb, bytes: std::sync::Arc::new(bytes) })
                    })
                    .await
                    .unwrap_or(ResPic::Failed);
                let key = res_key(&sid, &rid);
                if this.update(cx, |this, cx| {
                    this.right.resource_pics.insert(key, pic);
                    cx.notify();
                }).is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    /// Opens the viewer on image resource `rid`, with the session's other
    /// fetched images beside it.
    pub(crate) fn open_resource_image(&mut self, sid: &str, rid: &str, window: &mut Window, cx: &mut Context<Self>) {
        let mut items = Vec::new();
        let mut index = 0;
        for r in self.right.resources.iter().filter(|r| r.kind == "image") {
            let Some(ResPic::Ready { bytes, .. }) = self.right.resource_pics.get(&res_key(sid, &r.id)) else { continue };
            let Some(full) = crate::images::decode_bytes(bytes.as_ref().clone()) else { continue };
            if r.id == rid {
                index = items.len();
            }
            items.push(full);
        }
        self.open_pictures(items, index, window, cx);
    }

    fn load_notes(&mut self, sid: &str, _window: &mut Window, cx: &mut Context<Self>) {
        if crate::new_session::is_pending(sid) {
            self.right.notes = None;
            return;
        }
        let sid_owned = sid.to_owned();
        let port = self.active_port();
        let path = format!("/sessions/{}/notes", enc(sid));
        let Some(input) = self.right.notes_input.clone() else { return };
        let window_handle = _window.window_handle();
        cx.spawn(async move |this, cx| {
            let res = cx.background_executor().spawn(async move { api::get_json(port, &path) }).await;
            let notes: Notes = res.ok().and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
            let _ = cx.update_window(window_handle, |_, window, cx| {
                input.update(cx, |s, cx| s.set_value(notes.content.clone(), window, cx));
            });
            let _ = this.update(cx, |this, cx| {
                if this.right.session.as_deref() == Some(sid_owned.as_str()) {
                    this.right.notes = Some(notes);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(crate) fn save_notes(&mut self, cx: &mut Context<Self>) {
        let (Some(sid), Some(input), Some(notes)) =
            (self.right.session.clone(), self.right.notes_input.clone(), self.right.notes.clone())
        else {
            return;
        };
        let content = input.read(cx).value().to_string();
        self.right.notes_saving = true;
        let port = self.active_port();
        cx.spawn(async move |this, cx| {
            let body = serde_json::json!({"content": content, "revision": notes.revision});
            let res = cx
                .background_executor()
                .spawn(async move { api::send_json(port, "POST", &format!("/sessions/{}/notes/update", enc(&sid)), &body) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.right.notes_saving = false;
                if let Some(n) = res.ok().and_then(|v| serde_json::from_value::<Notes>(v).ok()) {
                    this.right.notes = Some(n);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Raw WS frames the panel consumes.
    pub(crate) fn right_panel_frame(&mut self, kind: &str, frame: &Value, cx: &mut Context<Self>) {
        let sid = frame.get("sessionId").and_then(Value::as_str).unwrap_or_default().to_owned();
        match kind {
            "open_file" => {
                if self.active.as_deref() != Some(sid.as_str()) {
                    return;
                }
                let Some(raw) = frame.get("path").and_then(Value::as_str).filter(|p| !p.is_empty()) else {
                    return;
                };
                let path = if raw.starts_with('/') {
                    raw.to_owned()
                } else if let Some(cwd) = self.active_session().map(|s| s.cwd.as_str()).filter(|c| !c.is_empty()) {
                    format!("{}/{}", cwd.trim_end_matches('/'), raw.trim_start_matches("./"))
                } else {
                    raw.to_owned()
                };
                self.open_file(path, cx);
            }
            "session_tasks" => {
                let tasks: HashMap<String, Task> =
                    frame.get("tasks").and_then(|t| serde_json::from_value(t.clone()).ok()).unwrap_or_default();
                self.right.tasks.insert(sid, tasks);
            }
            "task_update" => {
                if let Some(t) = frame.get("task").and_then(|t| serde_json::from_value::<Task>(t.clone()).ok()) {
                    self.right.tasks.entry(sid).or_default().insert(t.task_id.clone(), t);
                }
            }
            "file_changes" => {
                if self.right.session.as_deref() != Some(sid.as_str()) {
                    return;
                }
                let Some(root) = self.right.root.clone() else { return };
                if let Some(r) = frame.get("root").and_then(Value::as_str) {
                    if r != root {
                        return;
                    }
                }
                let mut dirs = HashSet::new();
                for c in frame.get("changes").and_then(Value::as_array).into_iter().flatten() {
                    if c.get("kind").and_then(Value::as_str) == Some("change") {
                        continue;
                    }
                    let Some(p) = c.get("path").and_then(Value::as_str) else { continue };
                    let abs = if root.ends_with('/') { format!("{root}{p}") } else { format!("{root}/{p}") };
                    dirs.insert(dirname(&abs));
                }
                if dirs.is_empty() {
                    return;
                }
                for d in dirs {
                    if d == root || self.right.expanded.contains(&d) {
                        self.load_dir(d, cx);
                    } else {
                        self.right.dirs.remove(&d);
                    }
                }
                self.refresh_git(cx);
            }
            _ => {}
        }
    }
}
