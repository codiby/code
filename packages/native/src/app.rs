//! The main window: titlebar, sidebar, workspace panel and statusbar, laid
//! out with the measurements of `ChatApp.tsx` / `TabBar.tsx` at 1440×900.

use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState};
use gpui_kit::component::text::{TextView, TextViewStyle};
use gpui_kit::*;
use gpui_kit::prelude::FluentBuilder as _;
use serde_json::Value;

use crate::api::{self, ChatMessage, Client, Event, SessionInfo};
use crate::model::NavView;
use crate::theme;
use crate::tree::{self, Node, Prefs, Section};
use crate::ui::{icon, icon_button, kbd, nav_chip, pill_badge};

#[derive(Default)]
struct Chat {
    messages: Vec<ChatMessage>,
    partial_text: String,
    partial_thinking: String,
    streaming: bool,
    loaded: bool,
}

pub struct CodibyApp {
    client: Client,
    connected: bool,
    sessions: Vec<SessionInfo>,
    prefs: Option<Prefs>,
    sections: Vec<Section>,
    expanded_groups: HashSet<String>,
    collapsed_projects: HashSet<String>,
    active: Option<String>,
    nav: NavView,
    chats: HashMap<String, Chat>,
    composer: Entity<TextareaState>,
    chat_scroll: ScrollHandle,
    /// Model id → label, from `/providers/claude/info`.
    model_labels: HashMap<String, String>,
    /// `prefs.defaultModels`: provider → model id new sessions default to.
    default_models: HashMap<String, String>,
    /// Keep every session subscribed when switching (the bench mode in
    /// `main.rs` uses it to hold as many chats in memory as Electron does).
    pub keep_subscriptions: bool,
    _tasks: Vec<Task<()>>,
    _subs: Vec<Subscription>,
}

fn now_ms() -> f64 {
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
            _tasks: vec![pump, tick, models],
            _subs: vec![sub],
        }
    }

    fn rebuild_sections(&mut self) {
        if let Some(p) = &self.prefs {
            self.sections = tree::sections(p, &self.sessions);
        }
    }

    fn on_event(&mut self, ev: Event, cx: &mut Context<Self>) {
        match ev {
            Event::Connected => self.connected = true,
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
                self.rebuild_sections();
            }
            Event::SessionState { session_id, messages, partial_text, streaming } => {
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
        }
        cx.notify();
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

    fn select_session(&mut self, id: String, cx: &mut Context<Self>) {
        if let Some(prev) = self.active.take() {
            if prev != id && !self.keep_subscriptions {
                self.client.unsubscribe(&prev);
            }
        }
        self.client.subscribe(&id);
        self.active = Some(id);
        self.nav = NavView::Sessions;
        cx.notify();
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.composer.read(cx).value().trim().to_string();
        if text.is_empty() {
            return;
        }
        let Some(id) = self.active.clone() else { return };
        self.client.send_message(&id, &text);
        self.composer.update(cx, |s, cx| s.set_value("", window, cx));
    }

    /// `defaultModelLabel` in `ChatComposer.tsx`: the server's label when it
    /// knows the id, otherwise a readable form of the raw id.
    fn model_label(&self, id: &str) -> String {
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

    fn active_session(&self) -> Option<&SessionInfo> {
        let id = self.active.as_ref()?;
        self.sessions.iter().find(|s| &s.id == id)
    }

    // ── Titlebar ───────────────────────────────────────────────────────────

    fn render_titlebar(&self, _cx: &mut Context<Self>) -> impl IntoElement {
        let session = self.active_session();
        let sep = || div().text_size(px(13.)).text_color(theme::zinc_700()).px(px(2.)).child("/");
        div()
            .id("titlebar")
            .h(px(38.))
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .pr(px(8.))
            .on_mouse_down(MouseButton::Left, |ev, window, _| {
                if ev.click_count == 2 {
                    window.titlebar_double_click();
                } else {
                    window.start_window_move();
                }
            })
            .child(
                div()
                    .flex_1()
                    .flex_basis(px(0.))
                    .min_w_0()
                    .flex()
                    .items_center()
                    .pl(px(80.))
                    .gap(px(4.))
                    .child(icon_button("toggle-sidebar", IconName::PanelLeft, false))
                    .child(sep())
                    .child(
                        div()
                            .id("project-switcher")
                            .h(px(28.))
                            .pl(px(4.))
                            .pr(px(6.))
                            .rounded(px(6.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .hover(|s| s.bg(theme::surface_light()))
                            .cursor_pointer()
                            .child(
                                div()
                                    .size(px(20.))
                                    .rounded(px(5.))
                                    .bg(theme::surface_lighter())
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icon(IconName::Layers, 12., theme::zinc_300())),
                            )
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::zinc_200())
                                    .child("All projects"),
                            )
                            .child(icon(IconName::ChevronsUpDown, 12., theme::zinc_500())),
                    )
                    .when_some(session, |d, s| {
                        d.child(sep())
                            .child(
                                div()
                                    .h(px(28.))
                                    .px(px(8.))
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .rounded(px(6.))
                                    .child(icon(IconName::GitBranch, 13., theme::zinc_500()))
                                    .child(
                                        div()
                                            .font_family(theme::FONT_MONO)
                                            .text_size(px(12.))
                                            .text_color(theme::zinc_300())
                                            .truncate()
                                            .child(short_cwd(&s.cwd)),
                                    ),
                            )
                            .child(sep())
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::zinc_200())
                                    .child(s.name.clone()),
                            )
                    }),
            )
            .child(
                div()
                    .id("search")
                    .h(px(28.))
                    .w(px(420.))
                    .flex_none()
                    .pl(px(10.))
                    .pr(px(6.))
                    .rounded(px(7.))
                    .bg(theme::surface_light())
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .cursor_pointer()
                    .child(icon(IconName::Search, 14., theme::zinc_600()))
                    .child(div().flex_1().text_size(px(13.)).text_color(theme::zinc_600()).child("Search"))
                    .child(kbd("⌘K")),
            )
            .child(
                div()
                    .flex_1()
                    .flex_basis(px(0.))
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(2.))
                    .child(icon_button("history", IconName::RotateCcwClock, false))
                    .child(icon_button("running", IconName::LoaderCircle, false))
                    .child(div().w(px(1.)).h(px(16.)).mx(px(6.)).bg(theme::border()))
                    .child(icon_button("theme", IconName::Sun, false))
                    .child(icon_button("terminal", IconName::Terminal, false))
                    .child(div().w(px(1.)).h(px(16.)).mx(px(6.)).bg(theme::border()))
                    .child(icon_button("layout-tabs", IconName::PanelsTopLeft, true))
                    .child(icon_button("layout-grid", IconName::LayoutGrid, false))
                    .child(icon_button("right-panel", IconName::PanelRight, false)),
            )
    }

    // ── Sidebar ────────────────────────────────────────────────────────────

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let now = now_ms();
        let mut tree = div().id("sidebar-tree").flex_1().min_h_0().overflow_y_scroll().px(px(8.)).pb(px(8.)).flex().flex_col();
        for (i, sec) in self.sections.iter().enumerate() {
            tree = tree.child(self.render_section(sec, i == 0, now, cx));
        }
        let nav =|id: &'static str, glyph, label: &'static str, view: NavView| {
            nav_chip(id, glyph, label, self.nav == view && self.active.is_none())
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.nav = view;
                    cx.notify();
                }))
        };
        let new_session = nav_chip("new-session", IconName::Plus, "New session", self.active.is_none() && self.nav == NavView::Sessions)
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(prev) = this.active.take() {
                    this.client.unsubscribe(&prev);
                }
                this.nav = NavView::Sessions;
                cx.notify();
            }));
        div()
            .w(px(208.))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .bg(theme::base())
            .child(
                div()
                    .h(px(28.))
                    .mt(px(4.))
                    .px(px(14.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(logo_mark())
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::zinc_100())
                            .child("Codiby"),
                    ),
            )
            .child(
                div()
                    .px(px(8.))
                    .pt(px(8.))
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(new_session)
                    .child(nav("nav-overview", IconName::LayoutGrid, "Overview", NavView::Overview))
                    .child(nav("nav-inbox", IconName::Inbox, "Inbox", NavView::Inbox).child(pill_badge("99+")))
                    .child(nav("nav-board", IconName::SquareKanban, "Board", NavView::Board))
                    .child(nav("nav-automations", IconName::Repeat, "Automations", NavView::Automations))
                    .child(nav("nav-agent", IconName::Bot, "Agent", NavView::Agent)),
            )
            .child(
                div()
                    .px(px(8.))
                    .child(
                        div()
                            .pt(px(16.))
                            .pr(px(2.))
                            .pb(px(4.))
                            .pl(px(8.))
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_size(px(11.5)).text_color(theme::zinc_600()).child("Sessions"))
                            .child(
                                div()
                                    .flex()
                                    .gap(px(8.))
                                    .child(icon(IconName::Ellipsis, 13., theme::zinc_600()))
                                    .child(icon(IconName::Plus, 13., theme::zinc_600())),
                            ),
                    ),
            )
            .child(tree)
            .child(
                div()
                    .mx(px(8.))
                    .mb(px(8.))
                    .pt(px(6.))
                    .border_t_1()
                    .border_color(theme::border())
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(nav_chip("memory", IconName::Brain, "Memory", false))
                    .child(nav_chip("skills", IconName::Sparkles, "Skills", false))
                    .child(nav_chip("usage", IconName::Gauge, "Usage", false).child(usage_meter(0.22)))
                    .child(nav_chip("settings", IconName::Settings, "Settings", false)),
            )
    }

    fn render_section(&self, sec: &Section, first: bool, now: f64, cx: &mut Context<Self>) -> impl IntoElement {
        let open = !self.collapsed_projects.contains(&sec.key);
        let hex = sec.color.as_deref().and_then(tree::group_hex);
        let key = sec.key.clone();
        let badge = if sec.key == "__none__" {
            div().size(px(14.)).rounded(px(4.)).border_1().border_dashed().border_color(theme::zinc_600())
        } else {
            div()
                .size(px(14.))
                .rounded(px(4.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .font_family(theme::FONT_MONO)
                .text_size(px(9.))
                .font_weight(FontWeight::SEMIBOLD)
                .bg(hex.map(|h| Hsla::from(rgb(h))).unwrap_or_else(|| theme::surface_lighter().into()))
                .text_color(if hex.is_some() { theme::base() } else { theme::zinc_300() })
                .child(sec.name.trim().chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default())
        };
        let header = div()
            .id(SharedString::from(format!("proj-{}", sec.key)))
            .w_full()
            .h(px(26.))
            .px(px(8.))
            .rounded(px(6.))
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(px(11.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme::zinc_500())
            .hover(|s| s.text_color(theme::zinc_300()))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.collapsed_projects.remove(&key) {
                    this.collapsed_projects.insert(key.clone());
                }
                cx.notify();
            }))
            .child(badge)
            .child(div().flex_1().truncate().child(sec.name.to_uppercase()))
            .child(div().text_color(theme::zinc_600()).font_weight(FontWeight::NORMAL).child(sec.count.to_string()))
            .child(chevron(open));
        let mut body = div().flex().flex_col().gap(px(1.)).when(!first, |d| d.mt(px(8.))).child(header);
        if open {
            let mut rail = rail(0);
            if sec.nodes.is_empty() {
                rail = rail.child(div().px(px(8.)).py(px(4.)).text_size(px(12.)).text_color(theme::zinc_600()).child("No open sessions"));
            }
            for node in &sec.nodes {
                rail = rail.child(self.render_node(node, now, cx));
            }
            body = body.child(rail);
        }
        body
    }

    fn render_node(&self, node: &Node, now: f64, cx: &mut Context<Self>) -> AnyElement {
        match node {
            Node::Session { session, pinned, .. } => self.render_session_row(session, *pinned, now, cx).into_any_element(),
            Node::Group { group, depth, children, count } => {
                let expanded = self.expanded_groups.contains(&group.id);
                let gid = group.id.clone();
                let row = div()
                    .id(SharedString::from(format!("grp-{}", group.id)))
                    .w_full()
                    .h(px(30.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .text_size(px(13.))
                    .text_color(theme::zinc_300())
                    .hover(|s| s.bg(theme::surface_light()))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.expanded_groups.remove(&gid) {
                            this.expanded_groups.insert(gid.clone());
                        }
                        cx.notify();
                    }))
                    .child(icon(if expanded { IconName::FolderOpen } else { IconName::Folder }, 15., theme::zinc_500()))
                    .child(div().flex_1().min_w_0().truncate().child(group.name.clone()))
                    .child(div().text_size(px(11.)).text_color(theme::zinc_600()).child(count.to_string()))
                    .child(chevron(expanded));
                let mut col = div().flex().flex_col().gap(px(2.)).child(row);
                if expanded {
                    let mut r = rail(depth + 1);
                    for child in children {
                        r = r.child(self.render_node(child, now, cx));
                    }
                    col = col.child(r);
                }
                col.into_any_element()
            }
        }
    }

    fn render_session_row(&self, s: &SessionInfo, pinned: bool, now: f64, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.active.as_deref() == Some(s.id.as_str());
        let streaming = self.chats.get(&s.id).is_some_and(|c| c.streaming);
        let id = s.id.clone();
        let age = tree::format_age(if s.last_sent_at > 0.0 { s.last_sent_at } else { s.updated_at }, now);
        let dot_color = if streaming { theme::dot_run() } else { theme::dot_idle() };
        div()
            .id(SharedString::from(format!("tab-{}", s.id)))
            .group("tab")
            .w_full()
            .h(px(30.))
            .px(px(8.))
            .rounded(px(6.))
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(px(13.))
            .text_color(if active { theme::zinc_100() } else { theme::zinc_400() })
            .when(active, |d| d.bg(theme::surface_light()).border_1().border_color(theme::border()))
            .hover(|st| st.bg(theme::surface_light()).text_color(theme::zinc_200()))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.select_session(id.clone(), cx)))
            .child(
                div()
                    .size(px(7.))
                    .flex_none()
                    .rounded_full()
                    .border_1()
                    .border_color(dot_color)
                    .when(streaming, |d| d.bg(dot_color)),
            )
            .child(div().flex_1().min_w_0().truncate().child(s.name.clone()))
            .when(pinned && !active, |d| d.child(icon(IconName::Pin, 11., theme::zinc_500())))
            .when(active, |d| d.child(icon(IconName::X, 14., theme::zinc_400())))
            .when(!active, |d| d.child(div().text_size(px(11.)).text_color(theme::zinc_600()).child(age)))
    }

    // ── Workspace ──────────────────────────────────────────────────────────

    fn render_workspace(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match (&self.active, self.nav) {
            (Some(id), _) => self.render_chat(id, window, cx).into_any_element(),
            (None, NavView::Sessions) => self.render_new_session_stage(cx).into_any_element(),
            (None, view) => placeholder_view(view).into_any_element(),
        };
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .pr(px(8.))
            .child(
                div()
                    .size_full()
                    .rounded(px(8.))
                    .overflow_hidden()
                    .bg(theme::surface())
                    .border_1()
                    .border_color(theme::border())
                    .child(content),
            )
    }

    fn render_new_session_stage(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let chip = |label: &'static str| {
            div()
                .h(px(22.))
                .px(px(8.))
                .rounded(px(6.))
                .border_1()
                .border_color(theme::border_light())
                .flex()
                .items_center()
                .gap(px(4.))
                .text_size(px(10.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::zinc_400())
                .child(div().size(px(6.)).rounded_full().border_1().border_color(theme::zinc_500()))
                .child(label)
                .child(icon(IconName::ChevronDown, 11., theme::zinc_500()))
        };
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(720.))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(
                        div()
                            .px(px(12.))
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_x(px(8.))
                            .text_size(px(22.))
                            .font_weight(FontWeight::LIGHT)
                            .text_color(theme::zinc_400())
                            .child("New session in")
                            .child(chip("HOST"))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .text_color(theme::zinc_500())
                                    .child(icon(IconName::FolderClosed, 18., theme::zinc_500()))
                                    .child("folder")
                                    .child(icon(IconName::ChevronDown, 14., theme::zinc_500())),
                            )
                            .child("with")
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .text_size(px(14.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::zinc_200())
                                    .child(icon(IconName::Bot, 16., theme::zinc_400()))
                                    .child("Claude")
                                    .child(icon(IconName::ChevronDown, 14., theme::zinc_500())),
                            ),
                    )
                    .child(self.render_composer(false, cx))
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .pr(px(12.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .px(px(8.))
                                    .py(px(4.))
                                    .text_size(px(12.))
                                    .text_color(theme::zinc_500())
                                    .child(icon(IconName::GitFork, 12., theme::zinc_500()))
                                    .child("Worktree")
                                    .child(icon(IconName::ChevronDown, 12., theme::zinc_500())),
                            ),
                    ),
            )
    }

    fn render_composer(&self, in_session: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let session = self.active_session();
        let streaming = self.active.as_ref().and_then(|id| self.chats.get(id)).is_some_and(|c| c.streaming);
        let select = |id: &'static str, label: String, danger: bool| {
            div()
                .id(id)
                .h(px(28.))
                .pl(px(10.))
                .pr(px(8.))
                .rounded(px(9.))
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if danger { theme::rose_300() } else { theme::zinc_400() })
                .when(danger, |d| d.bg(theme::red_500_10()))
                .hover(|s| s.bg(theme::surface_lighter()))
                .cursor_pointer()
                .child(label)
                .child(icon(IconName::ChevronDown, 12., if danger { theme::rose_300() } else { theme::zinc_500() }))
        };
        let model_label = match session.and_then(|s| s.model.clone()).filter(|m| !m.is_empty()) {
            Some(m) => self.model_label(&m),
            None => {
                let provider = session.map(|s| s.provider.as_str()).filter(|p| !p.is_empty()).unwrap_or("claude");
                let id = self
                    .default_models
                    .get(provider)
                    .cloned()
                    .or_else(|| session.and_then(|s| s.provider_default_model.clone()));
                match id {
                    Some(id) => format!("Default ({})", self.model_label(&id)),
                    None => "Default".into(),
                }
            }
        };
        let effort = session.and_then(|s| s.effort.clone()).filter(|e| !e.is_empty()).map(|e| capitalize(&e)).unwrap_or_else(|| "Effort".into());
        let mode = session.map(|s| s.permission_mode.as_str()).unwrap_or("bypassPermissions");
        let (mode_label, danger) = match mode {
            "acceptEdits" => ("Accept Edits", false),
            "plan" => ("Plan", false),
            "default" => ("Ask", false),
            _ => ("Bypass All", true),
        };
        let send_active = streaming || !self.composer.read(cx).value().trim().is_empty();
        div()
            .w_full()
            .rounded(px(18.))
            .bg(theme::composer_frame())
            .shadow(vec![
                BoxShadow { color: hsla(0., 0., 1., 0.12), offset: point(px(0.), px(1.)), blur_radius: px(0.), spread_radius: px(0.), inset: true },
                BoxShadow { color: hsla(0., 0., 0., 0.28), offset: point(px(0.), px(8.)), blur_radius: px(22.), spread_radius: px(0.), inset: false },
                BoxShadow { color: hsla(0., 0., 1., 0.06), offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(1.), inset: false },
            ])
            .child(
                div().pt(px(14.)).px(px(16.)).child(
                    Textarea::new(&self.composer)
                        .appearance(false)
                        .text_size(px(14.))
                        .text_color(theme::zinc_200()),
                ),
            )
            .child(
                div()
                    .px(px(8.))
                    .pb(px(8.))
                    .pt(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        div()
                            .size(px(28.))
                            .rounded_full()
                            .border_1()
                            .border_color(theme::border_light())
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(IconName::Plus, 14., theme::zinc_400())),
                    )
                    .when(in_session, |d| {
                        d.child(
                            div()
                                .h(px(28.))
                                .px(px(8.))
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::zinc_400())
                                .child(div().size(px(10.)).rounded(px(3.)).bg(rgb(0xd97757)))
                                .child(capitalize(session.map(|s| s.provider.as_str()).unwrap_or("claude")))
                                .child(icon(IconName::ChevronDown, 12., theme::zinc_500())),
                        )
                    })
                    .child(select("model", model_label, false))
                    .child(select("effort", effort, false))
                    .child(select("mode", mode_label.into(), danger))
                    .child(div().flex_1())
                    .child(icon(IconName::Mic, 15., theme::zinc_500()))
                    .child(
                        div()
                            .id("send")
                            .ml(px(8.))
                            .size(px(30.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(if send_active { rgb(0x6d4ee0) } else { theme::surface_light() })
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if streaming {
                                    if let Some(id) = &this.active {
                                        this.client.interrupt(id);
                                    }
                                } else {
                                    this.submit(window, cx);
                                }
                            }))
                            .child(if streaming {
                                div().size(px(10.)).rounded(px(2.)).bg(gpui_kit::white()).into_any_element()
                            } else {
                                icon(IconName::Send, 14., if send_active { gpui_kit::white().into() } else { Hsla::from(theme::zinc_600()) })
                                    .into_any_element()
                            }),
                    ),
            )
    }

    fn render_chat(&self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let chat = self.chats.get(id);
        let mut thread = div().w_full().max_w(px(864.)).mx_auto().px(px(16.)).py(px(16.)).flex().flex_col().gap(px(4.));
        match chat {
            Some(c) if c.loaded => {
                for m in c.messages.iter().filter(|m| m.parent_tool_use_id.is_none()) {
                    if let Some(el) = render_message(m, window) {
                        thread = thread.child(el);
                    }
                }
                if !c.partial_thinking.is_empty() {
                    thread = thread.child(thought_row(&c.partial_thinking));
                }
                if !c.partial_text.is_empty() {
                    thread = thread.child(assistant_text("partial", &c.partial_text));
                } else if c.streaming {
                    thread = thread.child(
                        div().py(px(6.)).text_size(px(12.)).text_color(theme::zinc_500()).child("Working…"),
                    );
                }
            }
            _ => {
                thread = thread.child(div().py(px(40.)).flex().justify_center().text_size(px(12.)).text_color(theme::zinc_600()).child("Loading…"));
            }
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(32.))
                    .flex_none()
                    .border_b_1()
                    .border_color(theme::border())
                    .flex()
                    .items_center()
                    .justify_end()
                    .px(px(8.))
                    .gap(px(2.))
                    .child(panel_tab(IconName::LayoutGrid, "Resources"))
                    .child(panel_tab(IconName::Bot, "Agents")),
            )
            .child(
                div()
                    .id("chat-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.chat_scroll)
                    .child(thread),
            )
            .child(div().flex_none().w_full().max_w(px(896.)).mx_auto().px(px(0.)).pb(px(12.)).child(self.render_composer(true, cx)))
    }

    fn render_statusbar(&self) -> impl IntoElement {
        let session = self.active_session();
        div()
            .h(px(22.))
            .w_full()
            .flex_none()
            .px(px(12.))
            .flex()
            .items_center()
            .justify_between()
            .bg(theme::base())
            .border_t_1()
            .border_color(theme::border())
            .text_size(px(11.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .when_some(session, |d, s| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .text_color(theme::zinc_400())
                                .child(icon(IconName::GitBranch, 11., theme::zinc_500()))
                                .child(short_cwd(&s.cwd)),
                        )
                        .child(div().font_family(theme::FONT_MONO).text_color(theme::zinc_600()).child(home_relative(&s.cwd)))
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .text_color(theme::zinc_500())
                            .child(div().size(px(6.)).rounded_full().bg(if self.connected { theme::dot_run() } else { theme::zinc_600() }))
                            .child(if self.connected { "connected" } else { "disconnected" }),
                    )
                    .when_some(session.filter(|s| s.permission_mode == "bypassPermissions"), |d, _| {
                        d.child(
                            div()
                                .px(px(4.))
                                .rounded(px(4.))
                                .bg(theme::amber_300_10())
                                .text_color(theme::amber_300())
                                .child("bypassPermissions"),
                        )
                    }),
            )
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

// ── Pieces ─────────────────────────────────────────────────────────────────

fn logo_mark() -> impl IntoElement {
    div()
        .size(px(20.))
        .rounded(px(5.))
        .bg(gpui_kit::white())
        .flex()
        .items_center()
        .justify_center()
        .child(div().size(px(8.)).rounded(px(2.)).bg(theme::base()))
}

fn chevron(open: bool) -> impl IntoElement {
    icon(if open { IconName::ChevronDown } else { IconName::ChevronRight }, 12., theme::zinc_600())
}

/// `.tree-rail`: indent plus a hairline on the left, tighter past depth 3.
fn rail(depth: usize) -> Div {
    let d = div().flex().flex_col().gap(px(1.)).border_l_1().border_color(theme::border());
    if depth >= 3 { d.pl(px(6.)).ml(px(6.)) } else { d.pl(px(10.)).ml(px(15.)) }
}

fn usage_meter(frac: f32) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(
            div()
                .w(px(26.))
                .h(px(3.))
                .rounded_full()
                .bg(theme::surface_lighter())
                .child(div().h_full().w(px(26. * frac)).rounded_full().bg(rgb(0x7c5cff))),
        )
        .child(div().text_size(px(10.5)).text_color(theme::zinc_500()).child(format!("{}%", (frac * 100.) as i32)))
}

fn panel_tab(glyph: IconName, label: &'static str) -> impl IntoElement {
    div()
        .h(px(22.))
        .pl(px(6.))
        .pr(px(8.))
        .rounded(px(6.))
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme::zinc_400())
        .hover(|s| s.bg(theme::surface_light()))
        .child(icon(glyph, 12., theme::zinc_400()))
        .child(label)
}

fn placeholder_view(view: NavView) -> impl IntoElement {
    let label = match view {
        NavView::Overview => "Overview",
        NavView::Inbox => "Inbox",
        NavView::Board => "Board",
        NavView::Automations => "Automations",
        NavView::Agent => "Agent",
        NavView::Sessions => "Sessions",
    };
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(13.))
        .text_color(theme::zinc_600())
        .child(format!("{label} — not ported yet"))
}

fn render_message(m: &ChatMessage, _window: &mut Window) -> Option<AnyElement> {
    if m.is_tool_result {
        return None;
    }
    let text = m.text();
    Some(match m.role.as_str() {
        "user" => div()
            .w_full()
            .flex()
            .justify_end()
            .py(px(6.))
            .child(
                div()
                    .max_w(relative(0.75))
                    .px(px(14.))
                    .py(px(8.))
                    .rounded(px(16.))
                    .rounded_br(px(4.))
                    .bg(theme::user_bubble())
                    .text_size(px(13.))
                    .line_height(relative(1.625))
                    .text_color(theme::zinc_300())
                    .child(text),
            )
            .into_any_element(),
        "system" => div()
            .w_full()
            .py(px(4.))
            .flex()
            .justify_center()
            .text_size(px(11.))
            .text_color(theme::zinc_500())
            .child(text)
            .into_any_element(),
        _ if m.is_thinking => thought_row(&text).into_any_element(),
        _ if m.tool_name.is_some() => tool_row(m).into_any_element(),
        _ => assistant_text(m.id.clone(), &text).into_any_element(),
    })
}

fn assistant_text(id: impl Into<SharedString>, text: &str) -> impl IntoElement {
    let id: SharedString = id.into();
    div()
        .w_full()
        .py(px(4.))
        .pr(px(32.))
        .text_size(px(13.))
        .line_height(relative(1.625))
        .text_color(theme::zinc_300())
        .child(
            TextView::markdown(ElementId::Name(format!("md-{id}").into()), text.to_owned())
                .style(markdown_style())
                .selectable(true),
        )
}

fn markdown_style() -> TextViewStyle {
    TextViewStyle {
        heading_base_font_size: px(13.),
        heading_font_size: Some(std::sync::Arc::new(|level, _| match level {
            1 => px(18.),
            2 => px(16.),
            3 => px(14.),
            _ => px(13.),
        })),
        ..TextViewStyle::default()
    }
}

fn thought_row(text: &str) -> impl IntoElement {
    let first = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_owned();
    div()
        .w_full()
        .py(px(4.))
        .flex()
        .items_start()
        .gap(px(6.))
        .text_size(px(12.))
        .child(icon(IconName::ChevronRight, 12., theme::zinc_500()))
        .child(icon(IconName::Sparkles, 12., theme::zinc_500()))
        .child(div().text_size(px(10.)).font_weight(FontWeight::MEDIUM).text_color(theme::zinc_500()).child("THOUGHT"))
        .child(div().flex_1().min_w_0().truncate().italic().text_color(Hsla::from(theme::zinc_500()).opacity(0.8)).child(first))
}

fn tool_row(m: &ChatMessage) -> impl IntoElement {
    let name = m.tool_name.clone().unwrap_or_default();
    let detail = m
        .tool_input
        .as_ref()
        .and_then(|v| {
            ["file_path", "command", "pattern", "path", "url", "description", "query"]
                .iter()
                .find_map(|k| v.get(*k).and_then(Value::as_str).map(str::to_owned))
        })
        .unwrap_or_default();
    div()
        .w_full()
        .py(px(3.))
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(px(12.))
        .child(icon(IconName::ChevronRight, 12., theme::zinc_600()))
        .child(div().font_weight(FontWeight::MEDIUM).text_color(theme::zinc_400()).child(name))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_family(theme::FONT_MONO)
                .text_size(px(11.5))
                .text_color(theme::zinc_500())
                .child(detail),
        )
}

fn short_cwd(cwd: &str) -> String {
    cwd.rsplit('/').find(|p| !p.is_empty()).unwrap_or(cwd).to_owned()
}

fn home_relative(cwd: &str) -> String {
    match std::env::var("HOME") {
        Ok(h) if cwd.starts_with(&h) => cwd[h.len()..].trim_start_matches('/').to_owned(),
        _ => cwd.to_owned(),
    }
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// `claude-opus-5-5` → `Opus 5.5`; anything unrecognised passes through.
fn model_name(id: &str) -> String {
    let lower = id.to_lowercase();
    for fam in ["opus", "sonnet", "haiku", "fable"] {
        if let Some(pos) = lower.find(fam) {
            let rest: Vec<&str> = lower[pos + fam.len()..].split(['-', '[']).filter(|p| p.chars().all(|c| c.is_ascii_digit()) && !p.is_empty()).take(2).collect();
            let ver = rest.join(".");
            return if ver.is_empty() { capitalize(fam) } else { format!("{} {}", capitalize(fam), ver) };
        }
    }
    id.to_owned()
}
