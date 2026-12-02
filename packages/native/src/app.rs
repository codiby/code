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

#[derive(Default)]
pub(crate) struct Chat {
    pub(crate) messages: Vec<ChatMessage>,
    pub(crate) partial_text: String,
    pub(crate) partial_thinking: String,
    pub(crate) streaming: bool,
    pub(crate) loaded: bool,
    pub(crate) perm_request: Option<crate::permission::PermRequest>,
    /// Bumped whenever `messages` changes in place.
    pub(crate) rev: u64,
}

pub struct CodibyApp {
    pub(crate) client: Client,
    pub(crate) connected: bool,
    pub(crate) sessions: Vec<SessionInfo>,
    pub(crate) prefs: Option<Prefs>,
    pub(crate) sections: Vec<Section>,
    pub(crate) expanded_groups: HashSet<String>,
    pub(crate) collapsed_projects: HashSet<String>,
    pub(crate) active: Option<String>,
    pub(crate) nav: NavView,
    pub(crate) chats: HashMap<String, Chat>,
    pub(crate) composer: Entity<TextareaState>,
    /// The active thread's virtualized list and the rows it shows.
    pub(crate) chat_list: ListState,
    pub(crate) thread: std::cell::RefCell<crate::chat::ThreadCache>,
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
    pub(crate) pasted_images: Vec<crate::composer::PastedImage>,
    pub(crate) palette: Option<crate::palette::Palette>,
    /// cwd → git branch (`/git-info`), `None` outside a repository.
    pub(crate) git_branches: HashMap<String, Option<String>>,
    /// Keep every session subscribed when switching (the bench mode in
    /// `main.rs` uses it to hold as many chats in memory as Electron does).
    pub keep_subscriptions: bool,
    #[cfg(target_os = "macos")]
    pub(crate) browsers: crate::browser::Browsers,
    #[cfg(target_os = "macos")]
    pub(crate) browser_tick: Option<Task<()>>,
    pub(crate) board: crate::views::board::BoardState,
    pub(crate) automations: crate::views::automations::AutomationsState,
    pub(crate) agent: crate::views::agent::AgentState,
    pub(crate) activity: crate::views::activity::Activity,
    pub(crate) avatars: crate::views::avatars::Avatars,
    pub(crate) inbox: crate::views::inbox::InboxState,
    pub(crate) overview: crate::views::overview::OverviewState,
    pub(crate) terminals: crate::terminal::Terminals,
    pub(crate) overlays: crate::overlays::Overlays,
    pub(crate) remotes: crate::remotes::Remotes,
    /// Pane sizes and the drag resizing one (`layout.rs`).
    pub(crate) layout: crate::layout::Layout,
    pub(crate) _tasks: Vec<Task<()>>,
    pub(crate) _subs: Vec<Subscription>,
}

fn urlencode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

pub(crate) fn now_ms() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as f64).unwrap_or(0.0)
}

impl CodibyApp {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (client, events) = api::connect(api::server_port());
        let composer = cx.new(|cx| {
            TextareaState::new(window, cx).placeholder("Send a message…").auto_grow(1, 10)
        });
        let sub = cx.subscribe_in(&composer, window, |this, _, ev: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { shift: false, secondary: false } = ev {
                this.submit(window, cx);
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
        let (inbox, inbox_sub) = crate::views::inbox::InboxState::new(window, cx);
        Self {
            client,
            connected: false,
            sessions: Vec::new(),
            prefs: None,
            sections: Vec::new(),
            expanded_groups: HashSet::new(),
            collapsed_projects: HashSet::new(),
            active: None,
            nav: NavView::Sessions,
            chats: HashMap::new(),
            composer,
            chat_list: crate::chat::new_chat_list(),
            thread: Default::default(),
            #[cfg(feature = "snapshot")]
            perf_last_scroll: std::cell::Cell::new(-1.),
            right: Default::default(),
            model_labels: HashMap::new(),
            default_models: HashMap::new(),
            model_choices: Vec::new(),
            default_permission_mode: None,
            open_menu: None,
            pasted_images: Vec::new(),
            draft: Default::default(),
            palette: None,
            git_branches: HashMap::new(),
            keep_subscriptions: false,
            #[cfg(target_os = "macos")]
            browsers: crate::browser::Browsers { parent: crate::browser::content_view(window), ..Default::default() },
            #[cfg(target_os = "macos")]
            browser_tick: None,
            board: crate::views::board::BoardState::new(window, cx),
            automations: Default::default(),
            agent: Default::default(),
            activity: Default::default(),
            avatars: Default::default(),
            inbox,
            overview: Default::default(),
            terminals: Default::default(),
            overlays: Default::default(),
            remotes: Default::default(),
            layout: crate::layout::Layout::load(),
            _tasks: vec![pump, tick, models],
            _subs: vec![sub, inbox_sub],
        }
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
            }
            Event::Disconnected => self.connected = false,
            Event::Sessions(s) => {
                self.set_local_sessions(s);
                self.rebuild_sections();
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
                self.views_on_prefs(&p);
                self.overlays_on_prefs(&p);
                self.rebuild_sections();
            }
            Event::SessionState { session_id, messages, partial_text, streaming, perm_request, interrupted } => {
                self.activity_snapshot(&session_id, perm_request.is_some(), interrupted);
                let chat = self.chats.entry(session_id.clone()).or_default();
                chat.messages = messages;
                chat.rev += 1;
                chat.partial_text = partial_text;
                chat.streaming = streaming;
                chat.loaded = true;
                chat.perm_request = perm_request.as_ref().and_then(crate::permission::PermRequest::parse);
                // A (re)loaded history opens at its end; new messages and
                // streamed text then follow it while the reader stays there.
                if self.active.as_deref() == Some(session_id.as_str()) {
                    self.chat_follow();
                }
            }
            Event::Message { session_id, message } => {
                let chat = self.chats.entry(session_id.clone()).or_default();
                if let Some(slot) = chat.messages.iter_mut().rev().find(|m| m.id == message.id) {
                    *slot = message;
                } else {
                    chat.messages.push(message);
                }
                chat.rev += 1;
            }
            Event::PartialText { session_id, text } => {
                self.chats.entry(session_id.clone()).or_default().partial_text = text;
            }
            Event::PartialThinking { session_id, text } => {
                self.chats.entry(session_id).or_default().partial_thinking = text;
            }
            Event::Status { session_id, status } => {
                self.activity_status(&session_id, &status, cx);
                let chat = self.chats.entry(session_id).or_default();
                match status.as_str() {
                    "streaming" => chat.streaming = true,
                    "turn_complete" | "interrupted" | "disconnected" => {
                        chat.streaming = false;
                        chat.perm_request = None;
                        chat.partial_text.clear();
                        chat.partial_thinking.clear();
                    }
                    _ => {}
                }
            }
            Event::SessionName { session_id, name } => {
                if let Some(s) = self.sessions.iter_mut().find(|s| s.id == session_id) {
                    s.name = name;
                }
                self.rebuild_sections();
            }
            // Terminal output repaints its own view; the app around it is unchanged.
            Event::Raw { kind, frame } if kind == "terminal_data" => {
                self.on_terminal_frame(&kind, &frame, cx);
                return;
            }
            Event::Raw { kind, frame } => self.on_raw_frame(&kind, &frame, cx),
        }
        self.views_sync(cx);
        cx.notify();
    }

    /// Frames without a typed event. Each feature module claims its own kinds here.
    pub(crate) fn on_raw_frame(&mut self, kind: &str, frame: &Value, cx: &mut Context<Self>) {
        #[cfg(target_os = "macos")]
        if self.on_browser_frame(kind, frame, cx) {
            return;
        }
        if self.on_permission_frame(kind, frame) || self.on_terminal_frame(kind, frame, cx) {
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
        self.select_session(id, cx);
    }

    pub(crate) fn select_session(&mut self, id: String, cx: &mut Context<Self>) {
        if let Some(prev) = self.active.take() {
            if prev != id && !self.keep_subscriptions {
                self.activity_left(&prev);
            }
        }
        self.client_for(&id).subscribe(&id);
        self.active = Some(id);
        self.refresh_git_branch(cx);
        self.nav = NavView::Sessions;
        cx.notify();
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
            let _ = api::send_json(port, "PUT", "/preferences", &body);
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
                .spawn(async move { api::get_json(port, &format!("/git-info?path={}", urlencode(&path))) })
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
        let text = self.composer.read(cx).value().trim().to_string();
        if text.is_empty() && self.pasted_images.is_empty() {
            return;
        }
        let images = std::mem::take(&mut self.pasted_images);
        let images = if images.is_empty() { Value::Null } else { crate::composer::PastedImage::wire(&images) };
        self.composer.update(cx, |s, cx| s.set_value("", window, cx));
        match self.composer_target() {
            Some(id) => self.client_for(&id).send_message_with_images(&id, &text, images),
            None => self.create_session_and_send(text, images, cx),
        }
        cx.notify();
    }

    /// The session the composer sends to: the open chat, or the session the
    /// Inbox shows inline.
    pub(crate) fn composer_target(&self) -> Option<String> {
        self.inbox_composer_target().or_else(|| self.active.clone())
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
}

impl Render for CodibyApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        #[cfg(feature = "snapshot")]
        let _timer = crate::perf::RenderTimer::start();
        #[cfg(target_os = "macos")]
        self.sync_browser_visibility();
        let palette = self.render_palette(cx);
        let overlays = self.render_overlays(window, cx);
        let drag_capture = self.render_drag_capture(cx);
        // Native `cx-html` views sit above the window's content: keep them
        // out of the way of anything drawn over the chat.
        #[cfg(target_os = "macos")]
        crate::markdown::begin_frame(palette.is_some() || self.open_menu.is_some() || !overlays.is_empty());
        self.sync_right_panel(window, cx);
        div()
            .size_full()
            .relative()
            .on_action(cx.listener(|this, _: &crate::palette::TogglePalette, window, cx| {
                this.toggle_palette(window, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &crate::palette::ToggleSidebar, _, cx| this.toggle_sidebar(cx)))
            .flex()
            .flex_col()
            .bg(theme::base())
            .font_family(theme::FONT_SANS)
            .text_color(theme::zinc_100())
            .child(self.render_titlebar(cx))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(self.render_sidebar(cx))
                    .when(!self.layout.sidebar_collapsed, |d| d.child(div().w(px(2.))))
                    .child(self.render_workspace(window, cx)),
            )
            .child(self.render_statusbar())
            .children(palette)
            .children(overlays)
            .children(drag_capture)
    }
}

