//! The main window: titlebar, sidebar, workspace panel and statusbar, laid
//! out with the measurements of `ChatApp.tsx` / `TabBar.tsx` at 1440×900.

use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

use gpui_kit::component::input::{InputEvent, TextareaState};
use gpui_kit::*;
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
    pub(crate) chat_scroll: ScrollHandle,
    /// Model id → label, from `/providers/claude/info`.
    pub(crate) model_labels: HashMap<String, String>,
    /// `prefs.defaultModels`: provider → model id new sessions default to.
    pub(crate) default_models: HashMap<String, String>,
    /// Keep every session subscribed when switching (the bench mode in
    /// `main.rs` uses it to hold as many chats in memory as Electron does).
    pub keep_subscriptions: bool,
    pub(crate) activity: crate::views::activity::Activity,
    pub(crate) avatars: crate::views::avatars::Avatars,
    pub(crate) inbox: crate::views::inbox::InboxState,
    pub(crate) overview: crate::views::overview::OverviewState,
    pub(crate) _tasks: Vec<Task<()>>,
    pub(crate) _subs: Vec<Subscription>,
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
                        this.model_labels = list.into_iter().map(|m| (m.id, m.label)).collect();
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
            chat_scroll: ScrollHandle::new(),
            model_labels: HashMap::new(),
            default_models: HashMap::new(),
            keep_subscriptions: false,
            activity: Default::default(),
            avatars: Default::default(),
            inbox,
            overview: Default::default(),
            _tasks: vec![pump, tick, models],
            _subs: vec![sub, inbox_sub],
        }
    }

    pub(crate) fn rebuild_sections(&mut self) {
        if let Some(p) = &self.prefs {
            self.sections = tree::sections(p, &self.sessions);
        }
    }

    pub(crate) fn on_event(&mut self, ev: Event, cx: &mut Context<Self>) {
        match ev {
            Event::Connected => {
                self.connected = true;
                self.views_on_connected(cx);
            }
            Event::Disconnected => self.connected = false,
            Event::Sessions(s) => {
                self.sessions = s;
                self.rebuild_sections();
            }
            Event::Preferences(p) => {
                self.default_models = p
                    .get("defaultModels")
                    .and_then(Value::as_object)
                    .map(|m| m.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned()))).collect())
                    .unwrap_or_default();
                self.prefs = Some(Prefs::parse(&p));
                self.views_on_prefs(&p);
                self.rebuild_sections();
            }
            Event::SessionState { session_id, messages, partial_text, streaming, perm_request, interrupted } => {
                self.activity_snapshot(&session_id, perm_request, interrupted);
                let chat = self.chats.entry(session_id.clone()).or_default();
                chat.messages = messages;
                chat.partial_text = partial_text;
                chat.streaming = streaming;
                chat.loaded = true;
                if self.active.as_deref() == Some(session_id.as_str()) {
                    self.chat_scroll.scroll_to_bottom();
                }
            }
            Event::Message { session_id, message } => {
                let chat = self.chats.entry(session_id.clone()).or_default();
                if let Some(slot) = chat.messages.iter_mut().find(|m| m.id == message.id) {
                    *slot = message;
                } else {
                    chat.messages.push(message);
                }
                if self.active.as_deref() == Some(session_id.as_str()) {
                    self.chat_scroll.scroll_to_bottom();
                }
            }
            Event::PartialText { session_id, text } => {
                self.chats.entry(session_id.clone()).or_default().partial_text = text;
                if self.active.as_deref() == Some(session_id.as_str()) {
                    self.chat_scroll.scroll_to_bottom();
                }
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
            Event::Raw { kind, frame } => self.on_raw_frame(&kind, &frame, cx),
        }
        self.views_sync(cx);
        cx.notify();
    }

    /// Frames without a typed event. Each feature module claims its own kinds here.
    pub(crate) fn on_raw_frame(&mut self, kind: &str, frame: &Value, cx: &mut Context<Self>) {
        self.views_raw_frame(kind, frame, cx);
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
        self.client.subscribe(&id);
        self.active = Some(id);
        self.nav = NavView::Sessions;
        cx.notify();
    }

    pub(crate) fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.composer.read(cx).value().trim().to_string();
        if text.is_empty() {
            return;
        }
        let Some(id) = self.composer_target() else { return };
        self.client.send_message(&id, &text);
        self.composer.update(cx, |s, cx| s.set_value("", window, cx));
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
        div()
            .size_full()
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
                    .child(div().w(px(2.)))
                    .child(self.render_workspace(window, cx)),
            )
            .child(self.render_statusbar())
    }
}

