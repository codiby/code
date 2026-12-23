//! The main window: titlebar, sidebar, workspace panel and statusbar, laid
//! out with the measurements of `ChatApp.tsx` / `TabBar.tsx` at 1440×900.

use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

use gpui_kit::component::input::{InputEvent, TextareaState};
use gpui_kit::*;
use gpui_kit::prelude::FluentBuilder as _;
use serde_json::Value;

use crate::api::{self, ChatMessage, Client, Event, SessionInfo};
use crate::format::model_name;
use crate::model::NavView;
use crate::theme;
use crate::tree::{self, Prefs, Section};

pub(crate) use crate::chat_state::Chat;

pub struct CodibyApp {
    pub(crate) client: Client,
    pub(crate) connected: bool,
    pub(crate) sessions: Vec<SessionInfo>,
    pub(crate) prefs: Option<Prefs>,
    pub(crate) sections: Vec<Section>,
    pub(crate) expanded_groups: HashSet<String>,
    pub(crate) active: Option<String>,
    pub(crate) nav: NavView,
    pub(crate) chats: HashMap<String, Chat>,
    pub(crate) composer: Entity<TextareaState>,
    /// The active thread's virtualized list and the rows it shows.
    pub(crate) chat_list: ListState,
    pub(crate) thread: std::cell::RefCell<crate::chat::ThreadCache>,
    /// Extra virtualized list slots for the 2nd and 3rd panes in a Dia split group.
    pub(crate) split_lists: [ListState; 2],
    pub(crate) split_threads: [std::cell::RefCell<crate::chat::ThreadCache>; 2],
    #[cfg(feature = "snapshot")]
    pub(crate) perf_last_scroll: std::cell::Cell<f32>,
    pub(crate) right: crate::right_panel::RightPanel,
    /// Model id → label, from `/providers/claude/info`.
    pub(crate) model_labels: HashMap<String, String>,
    /// `prefs.defaultModels`: provider → model id new sessions default to.
    pub(crate) default_models: HashMap<String, String>,
    /// `/providers/claude/info` models, in the server's order.
    pub(crate) model_choices: Vec<api::ModelChoice>,
    /// `prefs.defaultPermissionMode`: the mode new sessions start in.
    pub(crate) default_permission_mode: Option<String>,
    pub(crate) open_menu: Option<crate::menus::Menu>,
    pub(crate) draft: crate::menus::Draft,
    /// The new-session stage's sends in flight, direct chats, placeholders.
    pub(crate) launch: crate::new_session::Launch,
    pub(crate) pasted_images: Vec<crate::composer::PastedImage>,
    pub(crate) attached_files: Vec<crate::composer::AttachedFile>,
    pub(crate) composer_extras: crate::composer_extras::ComposerExtras,
    /// Per-session composer drafts (keyed by session id, or `"__new__"`).
    pub(crate) drafts: HashMap<String, crate::composer::SessionDraft>,
    /// Which draft key currently owns `self.composer`, `pasted_images`, `attached_files`.
    pub(crate) draft_owner: String,
    /// Set when `session_state` delivers a saved `uiState.input` for the active empty composer.
    pub(crate) draft_reload_needed: bool,
    /// Composer voice dictation (button next to the mic icon).
    pub(crate) dictation: crate::dictation::Dictation,
    /// Bumped per dictation so late events from a finished one are ignored.
    pub(crate) dictation_generation: u64,
    /// When set, shows `BypassWarningModal` before applying `bypassPermissions`.
    pub(crate) pending_bypass: Option<Option<String>>,
    /// Per-session SDK-reported slash commands from `initInfo.slashCommands`.
    pub(crate) session_slash_commands: HashMap<String, Vec<String>>,
    pub(crate) palette: Option<crate::palette::Palette>,
    pub(crate) chat_find: Option<crate::chat::ChatFind>,
    pub(crate) image_viewer: Option<crate::images::Viewer>,
    /// cwd → git branch (`/git/info`), `None` outside a repository.
    pub(crate) git_branches: HashMap<String, Option<String>>,
    /// Keep every session subscribed when switching (the bench mode in
    /// `main.rs` uses it to hold as many chats in memory as Electron does).
    pub keep_subscriptions: bool,
    /// Session notebooks (notebook/): their views and which sessions have the tab open.
    pub(crate) notebooks: crate::notebook::Notebooks,
    #[cfg(target_os = "macos")]
    pub(crate) browsers: crate::browser::Browsers,
    #[cfg(target_os = "macos")]
    pub(crate) browser_tick: Option<Task<()>>,
    /// Main app window handle so popped-out windows can jump back to a session.
    pub(crate) main_window: AnyWindowHandle,
    pub(crate) board: crate::views::board::BoardState,
    pub(crate) archived: crate::views::archived::ArchivedState,
    pub(crate) automations: crate::views::automations::AutomationsState,
    pub(crate) activity: crate::views::activity::Activity,
    pub(crate) overview: crate::views::overview::OverviewState,
    pub(crate) terminals: crate::terminal::Terminals,
    pub(crate) overlays: crate::overlays::Overlays,
    pub(crate) remotes: crate::remotes::Remotes,
    /// Pane sizes and the drag resizing one (`layout.rs`).
    pub(crate) layout: crate::layout::Layout,
    pub(crate) dock: crate::dock::Dock,
    /// Arc Spaces state (active Space, tints, popovers, Clear undo toast).
    pub(crate) spaces: crate::spaces::SpacesState,
    /// Tab Groups CRUD, DnD, folder dialog, auto-group, delete modal, close-undo toast.
    pub(crate) groups_ui: crate::groups_ui::GroupsUiState,
    /// Native GitHub Releases auto-updater state (`updater.rs`).
    pub(crate) updater: crate::updater::UpdaterState,
    /// Global UI zoom factor (`Cmd+` / `Cmd-` / `Cmd+0`), persisted in `native-layout.json`.
    pub(crate) ui_zoom: f32,
    /// General right-click context menu position (Copy / Paste / Select All / Zoom / Logs).
    pub(crate) general_menu: Option<Point<Pixels>>,
    /// Where the composer's text field was last laid out (self-tests click it).
    pub(crate) composer_bounds: std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>,
    /// The selection bar and the quotes waiting in composers (`quote_ui.rs`).
    pub(crate) quotes: crate::quote_ui::Quotes,
    /// The agent checklist strip: which sessions show it expanded, and the
    /// "Add a step" input (`checklist_ui.rs`).
    pub(crate) checklist: crate::checklist_ui::ChecklistUi,
    /// The agent's archive / new-session suggestions (`suggestions_ui.rs`).
    pub(crate) suggestions: crate::suggestions_ui::SuggestionsUi,
    /// The folder menu's filter and the "Open folder" picker (`folder_picker.rs`).
    pub(crate) folder_ui: crate::folder_picker::FolderUi,
    /// Root focus handle so window-wide shortcuts (⌘B, ⌘K, ⌃1–9) always work
    /// even when neither the composer nor thread holds focus.
    pub(crate) root_focus: FocusHandle,
    /// Focused by a press in the thread, so keys reach the thread (the
    /// selection bar's R / C) instead of the composer.
    pub(crate) thread_focus: FocusHandle,
    /// When the first Escape of a double-Escape interrupt was pressed.
    pub(crate) esc_armed: Option<std::time::Instant>,
    /// Walking the composer's history: (index, newest first; the draft it left).
    pub(crate) history: Option<(isize, String)>,
    pub(crate) _tasks: Vec<Task<()>>,
    pub(crate) _subs: Vec<Subscription>,
}

pub(crate) fn urlencode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// A v4-shaped random id, as `crypto.randomUUID()` gives the web's echoes.
pub(crate) fn new_message_id() -> String {
    use std::hash::{BuildHasher, Hasher};
    let mut bytes = [0u8; 16];
    for chunk in bytes.chunks_mut(8) {
        let mut h = std::collections::hash_map::RandomState::new().build_hasher();
        h.write_u128(SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0));
        chunk.copy_from_slice(&h.finish().to_le_bytes());
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &hex[0..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..32])
}

pub(crate) fn local_user_message(id: &str, text: &str, images: Vec<api::WireImage>) -> ChatMessage {
    let mut m: ChatMessage = serde_json::from_value(serde_json::json!({"id": id, "role": "user", "content": text, "timestamp": now_ms()}))
        .expect("user message");
    m.images = images;
    m
}

pub(crate) fn now_ms() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as f64).unwrap_or(0.0)
}

impl CodibyApp {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (client, events) = api::connect(api::server_port());
        let composer = cx.new(|cx| {
            // Enter sends and Shift+Enter breaks the line, as in the web composer;
            // a plain Enter must not leave a newline behind in an empty draft.
            TextareaState::new(window, cx).placeholder("Send a message…").auto_grow(1, 10).submit_on_enter(true)
        });
        let sub = cx.subscribe_in(&composer, window, |this, _, ev: &InputEvent, window, cx| {
            match ev {
                InputEvent::PressEnter { shift: false, secondary: false } => {
                    if !this.composer_on_enter(window, cx) {
                        this.submit(window, cx);
                    }
                }
                InputEvent::Change => {
                    this.persist_active_draft(cx);
                    this.retokenize_composer(cx);
                    this.composer_on_change(cx);
                }
                _ => {}
            }
        });
        let pump = cx.spawn(async move |this, cx| {
            while let Ok(ev) = events.recv().await {
                if this.update(cx, |this, cx| this.on_event(ev, cx)).is_err() {
                    break;
                }
            }
        });
        // Ages in the sidebar tick over without any server traffic.
        let tick = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(std::time::Duration::from_secs(30)).await;
            if this.update(cx, |_, cx| cx.notify()).is_err() {
                break;
            }
        });
        let port = api::server_port();
        let models = cx.spawn(async move |this, cx| {
            let res = cx.background_executor().spawn(async move { api::fetch_models(port, "claude") }).await;
            match res {
                Ok(list) => {
                    let _ = this.update(cx, |this, cx| {
                        this.model_labels = list.iter().map(|m| (m.id.clone(), m.label.clone())).collect();
                        this.model_choices = list;
                        cx.notify();
                    });
                }
                Err(e) => eprintln!("codiby: model list: {e}"),
            }
        });
        let mut app = Self {
            client,
            connected: false,
            sessions: Vec::new(),
            prefs: None,
            sections: Vec::new(),
            expanded_groups: HashSet::new(),
            active: None,
            nav: NavView::Sessions,
            chats: HashMap::new(),
            composer,
            chat_list: crate::chat::new_chat_list(),
            thread: Default::default(),
            split_lists: [crate::chat::new_chat_list(), crate::chat::new_chat_list()],
            split_threads: [Default::default(), Default::default()],
            #[cfg(feature = "snapshot")]
            perf_last_scroll: std::cell::Cell::new(-1.),
            right: Default::default(),
            model_labels: HashMap::new(),
            default_models: HashMap::new(),
            model_choices: Vec::new(),
            default_permission_mode: None,
            open_menu: None,
            pasted_images: Vec::new(),
            attached_files: Vec::new(),
            composer_extras: Default::default(),
            drafts: {
                let loaded = crate::composer::load_persisted_drafts();
                loaded
            },
            draft_owner: "__new__".to_owned(),
            draft_reload_needed: true,
            dictation: Default::default(),
            dictation_generation: 0,
            pending_bypass: None,
            session_slash_commands: HashMap::new(),
            draft: Default::default(),
            launch: Default::default(),
            palette: None,
            chat_find: None,
            image_viewer: None,
            git_branches: HashMap::new(),
            keep_subscriptions: false,
            notebooks: Default::default(),
            #[cfg(target_os = "macos")]
            browsers: crate::browser::Browsers { parent: crate::browser::content_view(window), ..Default::default() },
            #[cfg(target_os = "macos")]
            browser_tick: None,
            main_window: window.window_handle(),
            board: crate::views::board::BoardState::new(window, cx),
            archived: crate::views::archived::ArchivedState::new(window, cx),
            automations: Default::default(),
            activity: Default::default(),
            overview: Default::default(),
            terminals: Default::default(),
            overlays: Default::default(),
            remotes: Default::default(),
            layout: crate::layout::Layout::load(),
            dock: Default::default(),
            spaces: Default::default(),
            groups_ui: Default::default(),
            updater: Default::default(),
            ui_zoom: 1.0,
            general_menu: None,
            composer_bounds: Default::default(),
            quotes: Default::default(),
            checklist: Default::default(),
            suggestions: crate::suggestions_ui::SuggestionsUi::load(),
            folder_ui: Default::default(),
            root_focus: cx.focus_handle(),
            thread_focus: cx.focus_handle(),
            esc_armed: None,
            history: None,
            _tasks: vec![pump, tick, models],
            _subs: vec![sub],
        };
        app.load_spaces_state();
        if let Some(z) = app.layout.stored("ui-zoom").and_then(|s| s.parse::<f32>().ok()) {
            app.ui_zoom = z.clamp(0.75, 1.5);
            window.set_rem_size(px(16. * app.ui_zoom));
        }
        app.start_update_checks(cx);
        crate::layout::sync_traffic_lights(window, app.layout.sidebar_collapsed);
        window.focus(&app.root_focus, cx);
        app
    }

    pub(crate) fn rebuild_sections(&mut self) {
        if let Some(p) = &self.prefs {
            self.sections = tree::sections(&self.sidebar_prefs(p), &self.sessions);
        }
    }

    pub(crate) fn on_event(&mut self, ev: Event, cx: &mut Context<Self>) {
        match ev {
            Event::Connected => {
                self.connected = true;
                self.terminals_on_connected(cx);
                self.views_on_connected(cx);
                self.overlays_on_connected(cx);
                self.remotes_on_local_connected(cx);
                self.load_provider_info(cx);
            }
            Event::Disconnected => self.connected = false,
            Event::Sessions(s) => {
                self.set_local_sessions(s);
                self.prune_splits();
                self.rebuild_sections();
                self.expand_to_created();
            }
            Event::Preferences(p) => {
                self.default_models = p
                    .get("defaultModels")
                    .and_then(Value::as_object)
                    .map(|m| m.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned()))).collect())
                    .unwrap_or_default();
                self.default_permission_mode = p.get("defaultPermissionMode").and_then(Value::as_str).map(str::to_owned);
                self.board.on_prefs(&p);
                // `CODIBY_THEME` pins the theme (snapshots); otherwise follow the preference.
                if let Some(t) = p.get("theme").and_then(Value::as_str).filter(|_| std::env::var_os("CODIBY_THEME").is_none()) {
                    self.apply_theme(t == "light", cx);
                }
                self.prefs = Some(Prefs::parse(&p));
                self.overlays_on_prefs(&p);
                self.rebuild_sections();
                self.expand_to_created();
            }
            Event::SessionState {
                session_id,
                messages,
                total_messages,
                partial_text,
                partial_thinking,
                streaming,
                perm_request,
                interrupted,
                queued,
                draft_input,
                slash_commands,
                todos,
            } => {
                self.activity_snapshot(&session_id, perm_request.is_some(), interrupted);
                if !slash_commands.is_empty() {
                    self.session_slash_commands.insert(session_id.clone(), slash_commands);
                }
                if let Some(saved) = draft_input.filter(|s| !s.is_empty()) {
                    let entry = self.drafts.entry(session_id.clone()).or_default();
                    if entry.text.is_empty() {
                        entry.text = saved;
                        if self.draft_owner == session_id {
                            self.draft_reload_needed = true;
                        }
                    }
                }
                let chat = self.chats.entry(session_id.clone()).or_default();
                chat.apply_state(messages, total_messages, partial_text, partial_thinking, streaming, queued);
                chat.todos = todos;
                let parsed_perm = perm_request.as_ref().and_then(crate::permission::PermRequest::parse);
                if let Some(ref req) = parsed_perm {
                    let sname = self
                        .sessions
                        .iter()
                        .find(|s| s.id == session_id)
                        .map(|s| s.name.as_str())
                        .unwrap_or("Session");
                    crate::shell::notify_permission_request(&req.request_id, sname, &req.tool_name);
                }
                chat.perm_request = parsed_perm;
                // A (re)loaded history opens at its end; new messages and
                // streamed text then follow it while the reader stays there.
                let mut visible = false;
                if let Some(group) = self.active_split_group() {
                    if let Some(slot) = group.iter().position(|sid| sid == &session_id) {
                        self.pane_list(slot).set_follow_mode(FollowMode::Tail);
                        visible = true;
                    }
                } else if self.active.as_deref() == Some(session_id.as_str()) {
                    self.chat_follow();
                    visible = true;
                }
                if visible {
                    self.maybe_backfill_history(&session_id, cx);
                }
            }
            Event::Message { session_id, message } => {
                self.chats.entry(session_id).or_default().apply_message(message);
                self.check_direct_routes(cx);
            }
            Event::PartialText { session_id, text } => {
                self.chats.entry(session_id).or_default().apply_partial_text(text);
            }
            Event::PartialThinking { session_id, text } => {
                self.chats.entry(session_id).or_default().partial_thinking = text;
            }
            Event::Status { session_id, status, has_queued } => {
                self.activity_status(&session_id, &status, cx);
                self.chats.entry(session_id).or_default().apply_status(&status, has_queued);
                self.check_direct_routes(cx);
            }
            Event::Queue { session_id, queue } => {
                self.chats.entry(session_id).or_default().apply_queue(queue);
            }
            Event::SessionName { session_id, name } => {
                if let Some(s) = self.sessions.iter_mut().find(|s| s.id == session_id) {
                    s.name = name;
                }
                self.rebuild_sections();
            }
            Event::Todos { session_id, todos } => {
                self.chats.entry(session_id).or_default().todos = todos;
            }
            // Terminal output repaints its own view; the app around it is unchanged.
            Event::Raw { kind, frame } if kind == "terminal_data" => {
                self.on_terminal_frame(&kind, &frame, cx);
                return;
            }
            Event::Raw { kind, frame } => self.on_raw_frame(&kind, &frame, cx),
        }
        self.views_sync();
        cx.notify();
    }

    /// `supported_models`: a Claude runtime reported the SDK's live model
    /// list (after a start or a /restart). It replaces the list for that
    /// session's host, as `/providers/claude/info` would on the next read.
    fn on_supported_models(&mut self, frame: &Value) {
        let Some(sid) = frame.get("sessionId").and_then(Value::as_str) else { return };
        let Some(session) = self.sessions.iter().find(|s| s.id == sid) else { return };
        let provider = if session.provider.is_empty() { "claude" } else { session.provider.as_str() };
        if provider != "claude" {
            return;
        }
        let host = session.remote_id.clone();
        let Some(list) = frame.get("models").and_then(|m| serde_json::from_value::<Vec<api::ModelChoice>>(m.clone()).ok()) else {
            return;
        };
        if list.is_empty() {
            return;
        }
        for m in &list {
            self.model_labels.insert(m.id.clone(), m.label.clone());
        }
        self.launch.host_models.entry(host.clone()).or_default().insert("claude".to_owned(), list.clone());
        if host.is_none() {
            self.model_choices = list;
        }
    }

    /// Frames without a typed event. Each feature module claims its own kinds here.
    pub(crate) fn on_raw_frame(&mut self, kind: &str, frame: &Value, cx: &mut Context<Self>) {
        #[cfg(target_os = "macos")]
        if self.on_browser_frame(kind, frame, cx) {
            return;
        }
        if kind == "supported_models" {
            self.on_supported_models(frame);
            return;
        }
        if kind == "permission_request" {
            if let (Some(sid), Some(req)) = (
                frame.get("sessionId").and_then(Value::as_str),
                frame.get("request").and_then(crate::permission::PermRequest::parse),
            ) {
                let sname = self.sessions.iter().find(|s| s.id == sid).map(|s| s.name.as_str()).unwrap_or("Session");
                crate::shell::notify_permission_request(&req.request_id, sname, &req.tool_name);
            }
        }
        if kind == "plugin_oauth_login" {
            #[cfg(target_os = "macos")]
            if let Some(spec) = frame
                .get("spec")
                .or(Some(frame))
                .and_then(|v| serde_json::from_value::<crate::shell::PluginOAuthSpec>(v.clone()).ok())
            {
                crate::shell::open_plugin_oauth_window(spec, cx);
            }
            return;
        }
        if self.on_notebook_frame(kind, frame, cx) {
            return;
        }
        if self.on_permission_frame(kind, frame) || self.on_terminal_frame(kind, frame, cx) {
            return;
        }
        if kind == "keybindings" {
            if let Some(obj) = frame.get("overrides").and_then(Value::as_object) {
                crate::shortcuts::reload_keybindings(obj, cx);
            }
            return;
        }
        if self.on_remotes_frame(kind, frame, cx) {
            return;
        }
        self.board_on_frame(kind, frame);
        self.views_raw_frame(kind, frame, cx);
        self.right_panel_frame(kind, frame, cx);
    }

    #[allow(dead_code)]
    pub fn open_session(&mut self, id: String, cx: &mut Context<Self>) {
        // Unfold the folders on the way so the active row shows, as the web UI does.
        if let Some(p) = &self.prefs {
            let mut cur = p.map.get(&id).cloned();
            while let Some(g) = cur {
                cur = p.groups.get(&g).and_then(|g| g.parent_id.clone());
                self.expanded_groups.insert(g);
            }
        }
        self.sync_space_for_session(&id);
        self.select_session(id, cx);
    }

    /// Opens `id` in the main window and brings that window to the front.
    pub(crate) fn focus_session_window(&mut self, id: String, cx: &mut Context<Self>) {
        self.open_session(id, cx);
        let main = self.main_window;
        cx.defer(move |cx| {
            let _ = main.update(cx, |_, window, _| window.activate_window());
        });
    }

    pub(crate) fn select_session(&mut self, id: String, cx: &mut Context<Self>) {
        let prev_visible: Vec<String> = self
            .active_split_group()
            .unwrap_or_else(|| self.active.clone().into_iter().collect());
        let next_visible: Vec<String> = self
            .split_group_of(&id)
            .map(|g| g.to_vec())
            .unwrap_or_else(|| vec![id.clone()]);

        if !self.keep_subscriptions {
            for prev in &prev_visible {
                if !next_visible.iter().any(|n| n == prev) {
                    self.activity_left(prev);
                }
            }
        }
        for sid in &next_visible {
            if !crate::new_session::is_pending(sid) {
                self.client_for(sid).subscribe(sid);
                self.maybe_backfill_history(sid, cx);
            }
        }
        self.active = Some(id);
        self.refresh_git_branch(cx);
        self.nav = NavView::Sessions;
        cx.notify();
    }

    pub(crate) fn adjust_zoom(&mut self, delta: f32, window: &mut Window, cx: &mut Context<Self>) {
        self.set_zoom(self.ui_zoom + delta, window, cx);
    }

    pub(crate) fn set_zoom(&mut self, next: f32, window: &mut Window, cx: &mut Context<Self>) {
        let clamped = (next * 10.).round() / 10.;
        self.ui_zoom = clamped.clamp(0.75, 1.5);
        self.layout.store("ui-zoom", &format!("{:.2}", self.ui_zoom));
        window.set_rem_size(px(16. * self.ui_zoom));
        cx.notify();
    }

    fn render_general_context_menu(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pos = self.general_menu?;
        let term_link = self.terminal_link_at(pos, cx);
        let vp = window.viewport_size();
        let w = 176.;
        let h = if term_link.is_some() { 224. } else { 160. };
        let x = f32::from(pos.x).clamp(8., (f32::from(vp.width) - w - 8.).max(8.));
        let y = f32::from(pos.y).clamp(8., (f32::from(vp.height) - h - 8.).max(8.));
        let item = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .h(px(26.))
                .px(px(10.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .text_size(px(12.))
                .text_color(theme::zinc_200())
                .hover(|s| s.bg(theme::surface_lighter()))
                .cursor_pointer()
                .child(label)
        };
        let mut panel = div()
            .id("general-context-menu")
            .occlude()
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(w))
            .p(px(5.))
            .rounded(px(10.))
            .bg(theme::rgb(0x1c1d22))
            .border_1()
            .border_color(theme::border_light())
            .shadow_lg()
            .flex()
            .flex_col()
            .gap(px(2.))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation());
        if let Some(url) = term_link {
            let url_open = url.clone();
            panel = panel
                .child(item("gmenu-open-link", "Open Link").on_click(cx.listener(move |this, _, _, cx| {
                    this.general_menu = None;
                    cx.open_url(&url_open);
                    cx.notify();
                })))
                .child(item("gmenu-copy-link", "Copy Link").on_click(cx.listener(move |this, _, _, cx| {
                    this.general_menu = None;
                    cx.write_to_clipboard(ClipboardItem::new_string(url.clone()));
                    cx.notify();
                })))
                .child(div().h(px(1.)).my(px(2.)).mx(px(4.)).bg(theme::border()));
        }
        let panel = panel
            .child(item("gmenu-copy", "Copy").on_click(cx.listener(|this, _, window, cx| {
                this.general_menu = None;
                window.dispatch_action(Box::new(gpui_kit::component::input::Copy), cx);
                cx.notify();
            })))
            .child(item("gmenu-paste", "Paste").on_click(cx.listener(|this, _, window, cx| {
                this.general_menu = None;
                window.dispatch_action(Box::new(gpui_kit::component::input::Paste), cx);
                cx.notify();
            })))
            .child(item("gmenu-selall", "Select All").on_click(cx.listener(|this, _, window, cx| {
                this.general_menu = None;
                window.dispatch_action(Box::new(gpui_kit::component::input::SelectAll), cx);
                cx.notify();
            })))
            .child(div().h(px(1.)).my(px(2.)).mx(px(4.)).bg(theme::border()))
            .child(item("gmenu-zoom", "Actual Size (100%)").on_click(cx.listener(|this, _, window, cx| {
                this.general_menu = None;
                this.set_zoom(1.0, window, cx);
            })))
            .child(item("gmenu-updates", "Check for Updates…").on_click(cx.listener(|this, _, _, cx| {
                this.general_menu = None;
                this.check_for_updates(true, cx);
            })));
        Some(
            div()
                .id("general-menu-scrim")
                .absolute()
                .inset_0()
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    this.general_menu = None;
                    cx.notify();
                }))
                .on_mouse_down(MouseButton::Right, cx.listener(|this, _, _, cx| {
                    this.general_menu = None;
                    cx.notify();
                }))
                .child(panel)
                .into_any_element(),
        )
    }

    /// Light or dark everywhere: our tokens and gpui-component's inputs.
    pub(crate) fn apply_theme(&mut self, light: bool, cx: &mut Context<Self>) {
        if light == theme::is_light() {
            return;
        }
        theme::set_light(light);
        let mode = if light { gpui_kit::component::ThemeMode::Light } else { gpui_kit::component::ThemeMode::Dark };
        gpui_kit::component::Theme::change(mode, None, cx);
        self.terminals_on_theme(cx);
        cx.refresh_windows();
    }

    /// The titlebar's sun/moon: flips the theme and saves it as the web does
    /// (`prefs.theme`), so both apps follow.
    pub(crate) fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        let light = !theme::is_light();
        self.apply_theme(light, cx);
        let port = api::server_port();
        let body = serde_json::json!({"theme": if light { "light" } else { "dark" }});
        std::thread::spawn(move || {
            let _ = api::send_json(port, "POST", "/preferences/update", &body);
        });
    }

    /// Looks up the active session's branch once per folder.
    pub(crate) fn refresh_git_branch(&mut self, cx: &mut Context<Self>) {
        let Some(cwd) = self.active_session().map(|s| s.cwd.clone()).filter(|c| !c.is_empty()) else { return };
        if self.git_branches.contains_key(&cwd) {
            return;
        }
        self.git_branches.insert(cwd.clone(), None);
        let port = self.active_port();
        cx.spawn(async move |this, cx| {
            let path = cwd.clone();
            let info = cx
                .background_executor()
                .spawn(async move { api::get_json(port, &format!("/git/info?path={}", urlencode(&path))) })
                .await;
            let branch = info.ok().filter(|v| v["is_git"] == true).and_then(|v| v["branch"].as_str().map(str::to_owned));
            let _ = this.update(cx, |this, cx| {
                this.git_branches.insert(cwd, branch);
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.submit_with(false, window, cx);
    }

    /// Sends the draft; `queue` (⌘↵ / ⌥↵) waits for a running turn instead
    /// of interrupting it, whatever `interruptOnSend` says.
    pub(crate) fn submit_with(&mut self, queue: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.history = None;
        // Otherwise a transcript arriving after the send refills the composer.
        self.cancel_dictation();
        let raw_input = self.composer.read(cx).value().to_string();
        if self.try_exec_slash_or_terminal(&raw_input, window, cx) {
            return;
        }
        let mut text = raw_input.trim().to_string();
        let target = self.composer_target();
        // The new-session stage: the session is created first (`new_session.rs`).
        if target.is_none() {
            if !text.is_empty() || !self.pasted_images.is_empty() || !self.attached_files.is_empty() {
                let attached = std::mem::take(&mut self.attached_files);
                if !attached.is_empty() {
                    let prefix = attached.iter().map(|f| f.badge.as_str()).collect::<Vec<_>>().join(" ");
                    text = if text.is_empty() { prefix } else { format!("{prefix}\n\n{text}") };
                }
                self.drafts.remove("__new__");
                crate::composer::save_persisted_drafts(&self.drafts);
                self.submit_new(text, window, cx);
            }
            return;
        }
        // Direct-chat placeholders aren't ready for follow-up sends, whereas
        // instant in-memory sessions buffer messages until POST /sessions returns.
        if target
            .as_deref()
            .is_some_and(|id| crate::new_session::is_pending(id) && !crate::new_session::is_instant_pending(id))
        {
            return;
        }
        let replies = target.as_deref().map(|id| self.pending_replies(id, cx)).unwrap_or_default();
        // Quotes with notes are a message on their own, even with an empty composer.
        let has_notes = replies.iter().any(|r| r.note.is_some());
        if text.is_empty() && self.pasted_images.is_empty() && self.attached_files.is_empty() && !has_notes {
            return;
        }
        let attached = std::mem::take(&mut self.attached_files);
        if !attached.is_empty() {
            let badges: Vec<&str> = attached.iter().map(|f| f.badge.as_str()).collect();
            let prefix = badges.join(" ");
            text = if text.is_empty() { prefix } else { format!("{prefix}\n\n{text}") };
        }
        if !replies.is_empty() {
            text = crate::reply::with_replies(if text.is_empty() { " " } else { &text }, &replies);
            if let Some(id) = &target {
                self.quotes.pending.remove(id);
                self.quotes.hot = None;
            }
        }
        let pasted = std::mem::take(&mut self.pasted_images);
        let images = if pasted.is_empty() { Value::Null } else { crate::composer::PastedImage::wire(&pasted) };
        self.composer.update(cx, |s, cx| s.set_value("", window, cx));
        let key = Self::draft_key_for(target.as_deref());
        self.drafts.remove(&key);
        crate::composer::save_persisted_drafts(&self.drafts);
        if let Some(id) = target {
            if !crate::new_session::is_pending(&id) {
                self.client_for(&id).update_ui_state(&id, serde_json::json!({ "input": "" }));
            }
            if crate::new_session::is_instant_pending(&id) {
                let msg_id = new_message_id();
                for (i, p) in pasted.iter().enumerate() {
                    crate::images::remember(&crate::images::key(&msg_id, i), p.thumb.clone());
                }
                let wire_images: Vec<api::WireImage> = pasted
                    .iter()
                    .map(|p| api::WireImage { media_type: p.media_type.to_owned(), data: p.data.clone() })
                    .collect();
                self.queue_instant_send(&id, msg_id, text, images, wire_images);
            } else {
                self.send_to_session(&id, text, images, &pasted, queue);
            }
        }
        cx.notify();
    }

    /// `handleSend` for an existing session: the message shows at once, as
    /// a bubble when the session is idle, as queued while a turn runs (or as
    /// a bubble that stops the turn, with barge-in on).
    pub(crate) fn send_to_session(&mut self, id: &str, text: String, images: Value, pasted: &[crate::composer::PastedImage], queue: bool) {
        let msg_id = new_message_id();
        // The bubble shows the pasted pictures without decoding them again.
        for (i, p) in pasted.iter().enumerate() {
            crate::images::remember(&crate::images::key(&msg_id, i), p.thumb.clone());
        }
        let wire_images: Vec<api::WireImage> = pasted
            .iter()
            .map(|p| api::WireImage { media_type: p.media_type.to_owned(), data: p.data.clone() })
            .collect();
        self.send_to_session_wire_as(id, &msg_id, text, images, wire_images, queue);
    }

    /// `send_to_session` with pictures that are already on the wire (a
    /// direct chat's handoff).
    pub(crate) fn send_to_session_wire(&mut self, id: &str, text: String, images: Value, wire_images: Vec<api::WireImage>, queue: bool) {
        let msg_id = new_message_id();
        self.send_to_session_wire_as(id, &msg_id, text, images, wire_images, queue);
    }

    fn send_to_session_wire_as(&mut self, id: &str, msg_id: &str, text: String, images: Value, wire_images: Vec<api::WireImage>, queue: bool) {
        let msg_id = msg_id.to_owned();
        let interrupt_on_send = !queue && self.overlays.prefs.get("interruptOnSend").and_then(Value::as_bool) != Some(false);
        let chat = self.chats.entry(id.to_owned()).or_default();
        let interrupt = if chat.streaming && !interrupt_on_send {
            chat.push_queued(api::QueuedMessage { id: msg_id.clone(), content: text.clone(), images: wire_images });
            Some(false)
        } else {
            let barge_in = chat.streaming;
            chat.partial_text.clear();
            chat.partial_thinking.clear();
            chat.queued.clear();
            chat.push_local(local_user_message(&msg_id, &text, wire_images));
            barge_in.then_some(true)
        };
        if self.active.as_deref() == Some(id) {
            self.chat_follow();
        }
        if crate::shortcuts::is_fixture(id) {
            crate::shortcuts::fired(&format!("send {text:?} interrupt={interrupt:?}"));
            return;
        }
        self.client_for(id).send_message_opts(id, &text, images, Some(&msg_id), interrupt);
    }

    /// The `×` on a queued bubble: drop it here and from the bridge's queue.
    pub(crate) fn cancel_queued(&mut self, session_id: &str, message_id: &str, cx: &mut Context<Self>) {
        if let Some(chat) = self.chats.get_mut(session_id) {
            chat.cancel_queued(message_id);
        }
        self.client_for(session_id).cancel_queued_message(session_id, message_id);
        cx.notify();
    }

    /// The session the composer sends to: the open chat.
    pub(crate) fn composer_target(&self) -> Option<String> {
        self.active.clone()
    }

    /// `defaultModelLabel` in `ChatComposer.tsx`: the server's label when it
    /// knows the id, otherwise a readable form of the raw id.
    pub(crate) fn model_label(&self, id: &str) -> String {
        self.model_labels.get(id).cloned().unwrap_or_else(|| model_name(id))
    }

    /// Open sessions, newest first.
    #[allow(dead_code)]
    pub fn open_session_ids(&self) -> Vec<String> {
        let mut v: Vec<&SessionInfo> = self.sessions.iter().filter(|s| s.status != "archived").collect();
        v.sort_by(|a, b| b.last_sent_at.total_cmp(&a.last_sent_at));
        v.into_iter().map(|s| s.id.clone()).collect()
    }

    #[allow(dead_code)]
    pub fn loaded_message_count(&self) -> usize {
        self.chats.values().map(|c| c.messages.len()).sum()
    }

    pub(crate) fn active_session(&self) -> Option<&SessionInfo> {
        let id = self.active.as_ref()?;
        self.sessions.iter().find(|s| &s.id == id)
    }
    /// Custom client-side window titlebar on Windows/Linux: full drag strip
    /// in the outer Space shell gradient + native-proportioned Min/Max/Close
    /// controls wired to `WindowControlArea` (Windows 11 Snap Layouts & Aero Snap).
    #[cfg(not(target_os = "macos"))]
    fn render_window_titlebar(&self, window: &Window, _cx: &mut Context<Self>) -> Stateful<Div> {
        use gpui_kit::assets::IconName;
        use gpui_kit::component::Icon;
        let pal = self.active_space_palette();
        let is_windows = cfg!(target_os = "windows");
        let maximized = window.is_maximized();

        let ctrl_btn = |id: &'static str, glyph: IconName, area: WindowControlArea, close: bool| {
            let hover_bg = if close { rgb(0xe81123).into() } else { pal.row_hover };
            let hover_fg = if close { rgb(0xffffff).into() } else { theme::zinc_100() };
            div()
                .id(id)
                .w(px(46.))
                .h_full()
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .text_color(theme::zinc_300())
                .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
                .cursor_default()
                .when(is_windows, |d| d.window_control_area(area))
                .when(!is_windows, |d| {
                    d.on_mouse_down(MouseButton::Left, |_, window, cx| {
                        window.prevent_default();
                        cx.stop_propagation();
                    })
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        match area {
                            WindowControlArea::Min => window.minimize_window(),
                            WindowControlArea::Max => window.zoom_window(),
                            WindowControlArea::Close => window.remove_window(),
                            _ => {}
                        }
                    })
                })
                .child(Icon::new(glyph).size(px(12.)))
        };

        div()
            .id("window-titlebar")
            .h(px(32.))
            .w_full()
            .flex_none()
            .flex()
            .flex_row()
            .items_center()
            .child(
                div()
                    .id("window-titlebar-drag")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .pl(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .window_control_area(WindowControlArea::Drag)
                    .when(!is_windows, |d| {
                        d.on_mouse_down(MouseButton::Left, |ev, window, _| {
                            if ev.click_count == 2 {
                                window.titlebar_double_click();
                            } else {
                                window.start_window_move();
                            }
                        })
                    })
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::zinc_400())
                            .child("Codiby Code"),
                    ),
            )
            .child(
                div()
                    .h_full()
                    .flex_none()
                    .flex()
                    .flex_row()
                    .items_center()
                    .child(ctrl_btn("win-min", IconName::WindowMinimize, WindowControlArea::Min, false))
                    .child(ctrl_btn(
                        "win-max",
                        if maximized { IconName::WindowRestore } else { IconName::WindowMaximize },
                        WindowControlArea::Max,
                        false,
                    ))
                    .child(ctrl_btn("win-close", IconName::WindowClose, WindowControlArea::Close, true)),
            )
    }

}

impl Render for CodibyApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(feature = "snapshot")]
        let _timer = crate::perf::RenderTimer::start();
        #[cfg(target_os = "macos")]
        {
            let _ = self.drag_active(cx);
            self.sync_browser_visibility();
        }
        crate::selection::begin_frame();
        self.sync_quote_marks(cx);
        self.sync_composer_draft(window, cx);
        for p in crate::shell::take_pending_open_files() {
            self.right.collapsed = false;
            self.nav = NavView::Sessions;
            self.open_file(p.to_string_lossy().into_owned(), cx);
        }
        let selection_bar = self.render_selection_bar(cx);
        let palette = self.render_palette(cx);
        let overlays = self.render_overlays(window, cx);
        let bypass_modal = self.render_bypass_warning_modal(cx);
        let space_overlays = self.render_space_overlays(window, cx);
        let group_overlays = self.render_groups_overlays(window, cx);
        let general_menu = self.render_general_context_menu(window, cx);
        let drag_capture = self.render_drag_capture(cx);
        let animating_dock = self.sync_dock(window, cx);
        let spotlight = self.render_spotlight(cx);
        let side_rail = self.render_side_rail(cx);
        let viewer = self.render_image_viewer(window, cx);
        // Native `cx-html` views sit above the window's content: keep them
        // out of the way of anything drawn over the chat.
        let in_split = self.nav == NavView::Sessions && self.active_split_group().is_some();
        let drawer_sheet_open = in_split && self.right.drawer.is_some();
        #[cfg(target_os = "macos")]
        crate::markdown::begin_frame(
            palette.is_some()
                || self.open_menu.is_some()
                || !overlays.is_empty()
                || bypass_modal.is_some()
                || self.space_popover_open()
                || self.groups_overlay_open()
                || general_menu.is_some()
                || spotlight.is_some()
                || self.dock.menu_open
                || drawer_sheet_open
                || viewer.is_some(),
        );
        self.sync_right_panel(window, cx);
        let active_sheet = if in_split {
            match self.right.drawer {
                Some(crate::right_panel::Drawer::Resources) => Some("resources"),
                Some(crate::right_panel::Drawer::Agents) => Some("agents"),
                None => None,
            }
        } else {
            None
        };
        let animating_sidebar = self.layout.tick_sidebar_anim();
        let animating_sheet = self.layout.tick_sheet_anim(active_sheet);
        let sidebar_open = self.layout.sidebar_anim;
        crate::layout::sync_traffic_lights(window, self.layout.sidebar_collapsed);
        if animating_sidebar || animating_sheet || animating_dock {
            let entity = cx.entity().downgrade();
            window.on_next_frame(move |_window, cx| {
                let _ = entity.update(cx, |_, cx| cx.notify());
            });
            window.request_animation_frame();
        }
        // Keep root in the focus chain whenever no inner control has focus so
        // ⌘B, ⌘K, and ⌃1–9 always reach the window handlers.
        if window.focused(cx).is_none() {
            window.focus(&self.root_focus, cx);
        }
        let space_pal = self.active_space_palette();
        theme::set_space_accent(space_pal.is_tinted.then_some(space_pal.accent_hex));
        let left_pad = (1. - sidebar_open) * 8.;
        let root = self.shortcut_handlers(div(), cx);
        root
            .size_full()
            .relative()
            .track_focus(&self.root_focus)
            .capture_action(cx.listener(|this, _: &crate::palette::ToggleSidebar, _, cx| {
                cx.stop_propagation();
                this.toggle_sidebar(cx);
            }))
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, _window, cx| {
                if ev.keystroke.key == "escape" {
                    if this.general_menu.is_some() {
                        this.general_menu = None;
                        cx.stop_propagation();
                        cx.notify();
                    } else if this.pending_bypass.is_some() {
                        this.pending_bypass = None;
                        cx.stop_propagation();
                        cx.notify();
                    } else if this.groups_overlay_open() {
                        this.close_groups_overlays();
                        cx.stop_propagation();
                        cx.notify();
                    } else if this.space_popover_open() {
                        this.close_space_popovers();
                        cx.stop_propagation();
                        cx.notify();
                    } else if this.right.drawer.is_some() {
                        this.right.drawer = None;
                        cx.stop_propagation();
                        cx.notify();
                    }
                }
            }))
            .on_action(cx.listener(|this, _: &crate::palette::TogglePalette, window, cx| {
                this.close_space_popovers();
                this.toggle_palette(window, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::quote_ui::ReplyToSelection, window, cx| this.reply_to_selection(window, cx)))
            .on_action(cx.listener(|this, _: &crate::quote_ui::CommentOnSelection, window, cx| this.comment_on_selection(window, cx)))
            .on_action(cx.listener(|this, _: &crate::quote_ui::CopySelection, window, cx| this.copy_selection(window, cx)))
            .on_action(cx.listener(|this, _: &crate::quote_ui::DismissSelection, window, cx| {
                crate::shortcuts::fired("DismissSelection");
                gpui_kit::base::TextSelection::clear(window, cx);
                this.dismiss_selection_bar(cx);
            }))
            // A press anywhere but the bar takes it away; the end of one
            // places it again over whatever is selected then.
            .on_any_mouse_down(cx.listener(|this, _, _, cx| this.dismiss_selection_bar(cx)))
            .capture_any_mouse_down(|_, _window, _| {
                #[cfg(target_os = "macos")]
                crate::browser::reclaim_keyboard(_window);
            })
            .on_mouse_down(MouseButton::Right, cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                this.general_menu = Some(ev.position);
                cx.notify();
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, window, cx| this.selection_maybe_ended(window, cx)))
            // Single-pass outer spatial shell gradient (zero translucent overdraw layers).
            .bg(linear_gradient(
                155.,
                linear_color_stop(space_pal.shell_bg_1, 0.),
                linear_color_stop(space_pal.shell_bg_2, 1.),
            ))
            .font_family(theme::FONT_SANS)
            .text_color(theme::zinc_100())
            .flex()
            .flex_col()
            .children({
                #[cfg(not(target_os = "macos"))]
                {
                    Some(self.render_window_titlebar(window, cx))
                }
                #[cfg(target_os = "macos")]
                {
                    None::<Stateful<Div>>
                }
            })
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_row()
                    .pt(px(if cfg!(target_os = "macos") { 8. } else { 0. }))
                    .pr(px(if side_rail.is_some() { 0. } else { 8. }))
                    .pb(px(8.))
                    .pl(px(left_pad))
                    .when(sidebar_open > 0.005, |d| d.child(self.render_sidebar(cx)))
                    .child(self.render_workspace(window, cx))
                    .children(side_rail),
            )
            .children(palette)
            .children(overlays)
            .children(bypass_modal)
            .children(space_overlays)
            .children(group_overlays)
            .children(general_menu)
            .children(spotlight)
            .children(drag_capture)
            .children(viewer)
            .children(selection_bar)
    }
}

