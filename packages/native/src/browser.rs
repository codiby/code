//! Embedded browser previews: the native side of the agent's `browser_*`
//! tools. Mirrors `packages/desktop/browser_preview.ts` + `cdp.ts` and the
//! renderer glue in `lib/browser-cdp-bridge.ts`:
//!
//! - `open_browser` creates the view hidden right away (requests may arrive
//!   before its panel is ever shown), `close_browser` drops it,
//!   `focus_browser` brings its tab forward.
//! - `browser_request` frames are answered with `browser_response`, using the
//!   result shapes the bridge expects (`provider/browser-cdp.ts`). A request
//!   for a view this client does not have gets no reply, so another client's
//!   answer can win the race.
//! - A session's browser (all its tabs) pops out into a window of its own and
//!   docks back (`browser_window.rs`); the web views move between windows
//!   live, so the agent keeps driving the same pages throughout.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::rc::Rc;
use std::time::Duration;

use base64::Engine as _;
use codiby_webview::{DialogKind, MouseButton, NetworkRequest, Rect, WebView, parse_key_combo};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};

use crate::app::CodibyApp;
use crate::theme;
use crate::ui::icon;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum NetFilter {
    #[default]
    All,
    Fetch,
    Doc,
    Js,
    Css,
    Img,
    Errors,
}

impl NetFilter {
    const ALL: [Self; 7] = [Self::All, Self::Fetch, Self::Doc, Self::Js, Self::Css, Self::Img, Self::Errors];

    fn label(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::Fetch => "Fetch/XHR",
            Self::Doc => "Doc",
            Self::Js => "JS",
            Self::Css => "CSS",
            Self::Img => "Img",
            Self::Errors => "Errors",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum NetTab {
    #[default]
    Headers,
    Payload,
    Preview,
    Response,
    Timing,
}

impl NetTab {
    const ALL: [Self; 5] = [Self::Headers, Self::Payload, Self::Preview, Self::Response, Self::Timing];

    fn label(self) -> &'static str {
        match self {
            Self::Headers => "Headers",
            Self::Payload => "Payload",
            Self::Preview => "Preview",
            Self::Response => "Response",
            Self::Timing => "Timing",
        }
    }
}

#[derive(Default)]
pub(crate) struct BrowserNetworkState {
    pub open: bool,
    pub filter: NetFilter,
    pub tab: NetTab,
    pub filter_input: Option<(AnyWindowHandle, Entity<InputState>)>,
    pub selected_id: Option<u64>,
    pub last_fingerprint: (usize, usize),
    _filter_sub: Option<Subscription>,
}

pub(crate) struct BrowserTab {
    pub session_id: String,
    pub name: String,
    pub title: String,
    /// HTML mockup rendered via `open_mockup` (no URL bar / navigation toolbar).
    pub is_mockup: bool,
    /// Last HTML loaded into a mockup tab so Reload can re-mount it cleanly
    /// (`WKWebView::reload` on `loadHTMLString` reloads `about:blank`).
    pub mockup_html: Option<String>,
    pub view: Rc<WebView>,
    /// The URL bar, made in the window that shows the tab (an input belongs
    /// to one window, so popping out or docking makes a new one).
    url_input: Option<(AnyWindowHandle, Entity<InputState>)>,
    last_url: String,
    /// Chrome-style Network DevTools drawer state for this tab.
    pub network: BrowserNetworkState,
    /// Where the host last placed the view, in its window: for snapshots
    /// and for docking back at the old size.
    pub host: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// Size the agent pinned the page to (`browser_resize`), in points. The
    /// view takes exactly this inside its area when it fits, else fills it.
    pub viewport: Rc<Cell<Option<(f32, f32)>>>,
    /// The space the panel or window gives the view, whatever its size.
    pub area: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// GPUI's handle on the web view, once a window has painted it: GPUI then
    /// composites the view beneath its own content, so menus, popovers,
    /// dialogs and tooltips drawn over the panel cover the page (like
    /// Electron's occlusion fix, without hiding the view). One window at a
    /// time; another window's host takes it over.
    pub native: RefCell<Option<(WindowId, NativeView)>>,
    _sub: Option<Subscription>,
}

pub(crate) const MOCKUP_TAB_PREFIX: &str = "mockup:";

pub(crate) fn mockup_tab_name(name: &str) -> String {
    format!("{MOCKUP_TAB_PREFIX}{name}")
}

impl BrowserTab {
    fn label(&self) -> String {
        format!("browser-{}-{}", self.session_id, self.name)
    }

    pub(crate) fn reload(&self) {
        if self.is_mockup {
            if let Some(html) = self.mockup_html.as_deref() {
                let _ = self.view.load_html(html);
                return;
            }
        }
        self.view.reload();
    }
}

#[derive(Default)]
pub(crate) struct Browsers {
    /// The main window's content `NSView`, parent of every docked web view.
    pub parent: Option<NonNull<c_void>>,
    pub tabs: Vec<BrowserTab>,
    /// Session id → name of the browser tab in front.
    pub active: HashMap<String, String>,
    /// Session ids whose browser panel is open.
    pub open_panels: std::collections::HashSet<String>,
    /// Session id → the window its browser is popped out into.
    pub detached: HashMap<String, crate::browser_window::DetachedBrowser>,
    /// Sessions whose window is about to open.
    pub popping: std::collections::HashSet<String>,
}

impl Browsers {
    pub(crate) fn find(&self, session_id: &str, name: &str) -> Option<usize> {
        self.tabs.iter().position(|t| t.session_id == session_id && t.name == name)
    }

    /// The `NSView` a session's web views live in: its window's when popped out.
    pub(crate) fn parent_for(&self, session_id: &str) -> Option<NonNull<c_void>> {
        self.detached.get(session_id).map(|d| d.parent).or(self.parent)
    }

    pub(crate) fn tabs_for_mut<'a>(&'a mut self, session_id: &'a str) -> impl Iterator<Item = &'a mut BrowserTab> + 'a {
        self.tabs.iter_mut().filter(move |t| t.session_id == session_id)
    }

    /// The session's tab in front.
    pub(crate) fn active_tab(&self, session_id: &str) -> Option<&BrowserTab> {
        let name = self.active.get(session_id)?;
        self.tabs.iter().find(|t| t.session_id == session_id && &t.name == name)
    }

    pub fn tabs_for<'a>(&'a self, session_id: &'a str) -> impl Iterator<Item = &'a BrowserTab> + 'a {
        self.tabs.iter().filter(move |t| t.session_id == session_id)
    }
}

fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or_default().to_owned()
}

pub(crate) fn normalize_url(input: &str) -> String {
    let t = input.trim();
    if t.contains("://") || t.starts_with("about:") {
        t.to_owned()
    } else if t.starts_with("localhost") || t.starts_with("127.0.0.1") {
        format!("http://{t}")
    } else {
        format!("https://{t}")
    }
}

impl CodibyApp {
    /// WebSocket frames this module owns. Returns whether it claimed `kind`.
    pub(crate) fn on_browser_frame(&mut self, kind: &str, frame: &Value, cx: &mut Context<Self>) -> bool {
        let sid = s(frame, "sessionId");
        let name = s(frame, "name");
        match kind {
            "open_mockup" => {
                let html = s(frame, "html");
                if !name.is_empty() {
                    self.open_mockup(&sid, &name, &html, cx);
                }
                true
            }
            "open_browser" => {
                let url = s(frame, "url");
                if let Some(i) = self.browsers.find(&sid, &name) {
                    let _ = self.browsers.tabs[i].view.navigate(&url);
                } else if let Some(parent) = self.browsers.parent_for(&sid) {
                    let jar = frame.get("cookieJar").and_then(Value::as_str);
                    let frame_rect = Rect { x: 0., y: 0., width: 1024., height: 768. };
                    match unsafe { WebView::with_jar(parent, frame_rect, jar) } {
                        Ok(view) => {
                            view.set_visible(false);
                            let _ = view.navigate(&url);
                            self.browsers.tabs.push(BrowserTab {
                                session_id: sid.clone(),
                                name: name.clone(),
                                title: frame.get("title").and_then(Value::as_str).unwrap_or(&name).to_owned(),
                                is_mockup: false,
                                mockup_html: None,
                                view: Rc::new(view),
                                url_input: None,
                                last_url: url,
                                network: BrowserNetworkState::default(),
                                host: Rc::default(),
                                viewport: Rc::default(),
                                area: Rc::default(),
                                native: RefCell::default(),
                                _sub: None,
                            });
                        }
                        Err(e) => eprintln!("codiby: browser {name}: {e}"),
                    }
                }
                self.browsers.active.insert(sid.clone(), name);
                self.browsers.open_panels.insert(sid);
                self.reveal_panel(cx);
                self.ensure_browser_tick(cx);
                true
            }
            "close_browser" => {
                if let Some(i) = self.browsers.find(&sid, &name) {
                    self.browsers.tabs.remove(i);
                }
                // The last tab takes its window with it.
                if self.browsers.tabs_for(&sid).next().is_none() {
                    self.close_browser_window(&sid, cx);
                }
                if self.browsers.active.get(&sid) == Some(&name) {
                    let next = self.browsers.tabs_for(&sid).next().map(|t| t.name.clone());
                    match next {
                        Some(next) => {
                            self.browsers.active.insert(sid, next);
                        }
                        None => {
                            self.browsers.active.remove(&sid);
                            self.browsers.open_panels.remove(&sid);
                        }
                    }
                }
                true
            }
            "focus_browser" => {
                if self.browsers.find(&sid, &name).is_some() {
                    self.browsers.active.insert(sid.clone(), name);
                    self.browsers.open_panels.insert(sid.clone());
                    self.raise_browser_window(&sid, cx);
                    cx.notify();
                }
                true
            }
            "browser_request" => {
                let Some(i) = self.browsers.find(&sid, &name) else { return true };
                let view = self.browsers.tabs[i].view.clone();
                let request_id = s(frame, "requestId");
                let action = s(frame, "action");
                let args = frame.get("args").cloned().unwrap_or(Value::Null);
                if action == "resize" {
                    self.browser_resize(&sid, &name, &args, request_id, cx);
                    return true;
                }
                let executor = cx.background_executor().clone();
                cx.spawn(async move |this, cx| {
                    let out = handle(&view, &action, &args, &executor).await;
                    let mut reply = json!({"type": "browser_response", "sessionId": sid, "requestId": request_id});
                    match out {
                        Ok(v) => reply["result"] = v,
                        Err(e) => reply["error"] = Value::from(if e.is_empty() { "browser action failed".into() } else { e }),
                    }
                    let _ = this.update(cx, |this, cx| {
                        this.client_for(&sid).send(reply);
                        cx.notify();
                    });
                })
                .detach();
                true
            }
            _ => false,
        }
    }

    /// Opens or live-reloads an HTML mockup inside the embedded browser panel
    /// without a URL bar. Called by `open_mockup` WS frames (`ui_mockup_write` /
    /// `ui_mockup_edit`) and when reopening a mockup from chat or Resources.
    pub(crate) fn open_mockup(&mut self, session_id: &str, name: &str, html: &str, cx: &mut Context<Self>) {
        let tab_key = mockup_tab_name(name);
        if let Some(i) = self.browsers.find(session_id, &tab_key) {
            let tab = &mut self.browsers.tabs[i];
            tab.title = name.to_owned();
            tab.mockup_html = Some(html.to_owned());
            let _ = tab.view.load_html(html);
        } else if let Some(parent) = self.browsers.parent_for(session_id) {
            let frame_rect = Rect { x: 0., y: 0., width: 1024., height: 768. };
            match unsafe { WebView::with_jar(parent, frame_rect, Some("mockups")) } {
                Ok(view) => {
                    view.set_visible(false);
                    let _ = view.load_html(html);
                    self.browsers.tabs.push(BrowserTab {
                        session_id: session_id.to_owned(),
                        name: tab_key.clone(),
                        title: name.to_owned(),
                        is_mockup: true,
                        mockup_html: Some(html.to_owned()),
                        view: Rc::new(view),
                        url_input: None,
                        last_url: String::new(),
                        network: BrowserNetworkState::default(),
                        host: Rc::default(),
                        viewport: Rc::default(),
                        area: Rc::default(),
                        native: RefCell::default(),
                        _sub: None,
                    });
                }
                Err(e) => eprintln!("codiby: mockup {name}: {e}"),
            }
        }
        self.browsers.active.insert(session_id.to_owned(), tab_key);
        self.browsers.open_panels.insert(session_id.to_owned());
        self.reveal_panel(cx);
        if self.active.as_deref() == Some(session_id) {
            // Reveal the mockup panel if a file preview was covering the side pane.
            self.right.preview = None;
        }
        if self.right.session.as_deref() == Some(session_id) {
            self.load_resources(session_id, cx);
        }
        self.ensure_browser_tick(cx);
        cx.notify();
    }

    /// Keeps tab titles and URL bars in step with the pages while any exist.
    fn ensure_browser_tick(&mut self, cx: &mut Context<Self>) {
        if self.browser_tick.is_some() {
            return;
        }
        self.browser_tick = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(500)).await;
            let alive = this
                .update(cx, |this, cx| {
                    let mut changed = false;
                    for t in &mut this.browsers.tabs {
                        if t.is_mockup {
                            continue;
                        }
                        if let Some(title) = t.view.title().filter(|t| !t.is_empty()) {
                            if title != t.title {
                                t.title = title;
                                changed = true;
                            }
                        }
                        if let Some(url) = t.view.url() {
                            if url != t.last_url {
                                t.last_url = url;
                                changed = true;
                            }
                        }
                        if t.network.open {
                            let fp = t.view.network_fingerprint();
                            if fp != t.network.last_fingerprint {
                                t.network.last_fingerprint = fp;
                                changed = true;
                            }
                        }
                    }
                    if changed {
                        cx.notify();
                    }
                    !this.browsers.tabs.is_empty()
                })
                .unwrap_or(false);
            if !alive {
                let _ = this.update(cx, |this, _| this.browser_tick = None);
                break;
            }
        }));
    }

    pub(crate) fn session_has_browser(&self, session_id: &str) -> bool {
        self.browsers.open_panels.contains(session_id) && self.browsers.tabs_for(session_id).next().is_some()
    }

    /// True when the session has a browser panel docked inside the main window.
    pub(crate) fn session_has_docked_browser(&self, session_id: &str) -> bool {
        self.session_has_browser(session_id) && !self.browsers.detached.contains_key(session_id)
    }

    /// Returns `(session_id, tab_name)` when a browser tab's URL input currently holds focus.
    pub(crate) fn focused_browser_tab(&self, window: &Window, cx: &App) -> Option<(String, String)> {
        for t in &self.browsers.tabs {
            if t.url_input.as_ref().is_some_and(|(_, i)| i.read(cx).focus_handle(cx).is_focused(window)) {
                return Some((t.session_id.clone(), t.name.clone()));
            }
        }
        None
    }

    /// Compact header pill shown while the active session's browser/mockup is
    /// popped out in an external window — frees the side pane back to the chat.
    pub(crate) fn render_detached_browser_chip(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.nav != crate::model::NavView::Sessions {
            return None;
        }
        let sid = self.active.as_deref()?;
        if !self.session_has_browser(sid) || !self.browsers.detached.contains_key(sid) {
            return None;
        }
        let tab = self.browsers.active_tab(sid)?;
        let title = if tab.title.is_empty() {
            if tab.is_mockup { "Preview".to_owned() } else { "Browser".to_owned() }
        } else {
            tab.title.clone()
        };
        let is_mockup = tab.is_mockup;
        let pal = self.active_space_palette();
        let accent = if is_mockup { theme::rgb(0xa78bfa) } else { pal.accent };
        let soft = if is_mockup { theme::alpha(accent, 0.14) } else { pal.accent_soft };
        let border = if is_mockup { theme::alpha(accent, 0.34) } else { pal.accent_border };
        let (sid_show, sid_dock) = (sid.to_owned(), sid.to_owned());
        Some(
            div()
                .flex_none()
                .h(px(26.))
                .rounded(px(7.))
                .border_1()
                .border_color(border)
                .bg(soft)
                .flex()
                .items_center()
                .overflow_hidden()
                .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .id("canvas-ext-browser")
                        .h_full()
                        .pl(px(8.))
                        .pr(px(7.))
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .hover(|s| s.bg(theme::surface_lighter()))
                        .cursor_pointer()
                        .tooltip(|window, cx| Tooltip::new("Show external window").build(window, cx))
                        .on_click(cx.listener(move |this, _, _, cx| this.detach_browser(&sid_show, cx)))
                        .child(icon(if is_mockup { IconName::LayoutGrid } else { IconName::Globe }, 12., accent))
                        .child(
                            div()
                                .max_w(px(140.))
                                .truncate()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::zinc_200())
                                .child(title),
                        )
                        .child(icon(IconName::SquareArrowOutUpRight, 11.5, accent)),
                )
                .child(div().w(px(1.)).h(px(14.)).bg(border))
                .child(
                    div()
                        .id("canvas-ext-browser-dock")
                        .h_full()
                        .px(px(6.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .hover(|s| s.bg(theme::surface_lighter()))
                        .cursor_pointer()
                        .tooltip(|window, cx| Tooltip::new("Dock here").build(window, cx))
                        .on_click(cx.listener(move |this, _, _, cx| this.dock_browser(&sid_dock, cx)))
                        .child(icon(IconName::ArrowDownToLine, 12., theme::zinc_400())),
                )
                .into_any_element(),
        )
    }

    /// Shows only the web views that are on screen (those GPUI doesn't
    /// composite: a fallback, see `browser_host`); everything else stays
    /// hidden (but alive, so the agent can keep driving it). A popped-out
    /// browser shows its front tab whatever the main window is doing.
    pub(crate) fn sync_browser_visibility(&self) {
        let docked = self
            .active
            .as_ref()
            .filter(|_| {
                self.nav == crate::model::NavView::Sessions
                    && self.palette.is_none()
                    && self.overlays.modal.is_none()
                    && self.dock.spotlight.is_none()
                    && !self.dock.menu_open
                    && self.dock.drag_kind.get() == crate::dock::DragKind::None
            })
            .filter(|sid| self.session_has_browser(sid) && !self.browsers.detached.contains_key(*sid));
        let panel_shown = self.dock.mode != crate::dock::PanelMode::Hidden;
        let below_shown = true;
        // A composited view is shown exactly where a frame paints it, under
        // whatever is painted later: GPUI hides it, nothing to do here.
        for t in self.browsers.tabs.iter().filter(|t| !t.is_composited()) {
            let on = if self.browsers.detached.contains_key(&t.session_id) {
                self.browsers.active.get(&t.session_id) == Some(&t.name)
            } else if docked == Some(&t.session_id) {
                self.is_pane_tab_visible(
                    &t.session_id,
                    &crate::dock_panes::PaneTab::Browser(t.name.clone()),
                    panel_shown,
                    below_shown,
                )
            } else {
                false
            };
            t.view.set_visible(on);
        }
    }

    /// URL bars for the session's web tabs, made in `window` (lazily: they need
    /// one) and kept in step with the pages while they are not being edited.
    fn ensure_url_inputs(&mut self, session_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let here = window.window_handle();
        for t in self.browsers.tabs.iter_mut().filter(|t| t.session_id == session_id && !t.is_mockup) {
            if t.url_input.as_ref().is_none_or(|(w, _)| *w != here) {
                let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search or enter URL"));
                let view = t.view.clone();
                let sub = cx.subscribe_in(&input, window, move |_, input, ev: &InputEvent, _, cx| {
                    if let InputEvent::PressEnter { .. } = ev {
                        let url = normalize_url(&input.read(cx).value());
                        let _ = view.navigate(&url);
                    }
                });
                t.url_input = Some((here, input));
                t._sub = Some(sub);
            }
            if let Some((_, input)) = &t.url_input {
                let focused = input.read(cx).focus_handle(cx).is_focused(window);
                if !focused && input.read(cx).value() != t.last_url.as_str() {
                    let url = t.last_url.clone();
                    input.update(cx, |s, cx| s.set_value(url, window, cx));
                }
            }
            if t.network.open && t.network.filter_input.as_ref().is_none_or(|(w, _)| *w != here) {
                let input = cx.new(|cx| InputState::new(window, cx).placeholder("Filter URL, method, status…"));
                let sub = cx.subscribe(&input, |_, _, ev: &InputEvent, cx| {
                    if matches!(ev, InputEvent::Change) {
                        cx.notify();
                    }
                });
                t.network.filter_input = Some((here, input));
                t.network._filter_sub = Some(sub);
            }
        }
    }

    /// Drops the session's URL bars: they are remade in the window that
    /// shows the tabs next.
    pub(crate) fn drop_url_inputs(&mut self, session_id: &str) {
        for t in self.browsers.tabs_for_mut(session_id) {
            t.url_input = None;
            t.network.filter_input = None;
            t.network._filter_sub = None;
            t._sub = None;
        }
    }

    /// Renders just the body of a browser/mockup tab (optional URL nav bar for
    /// web tabs + rounded WKWebView host) so unified mixed panes can embed it
    /// alongside terminals, file previews, and tools.
    pub(crate) fn render_browser_body(
        &mut self,
        session_id: &str,
        active_name: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        self.ensure_url_inputs(session_id, window, cx);
        let tab = &self.browsers.tabs[self.browsers.find(session_id, active_name)?];
        let is_mockup = tab.is_mockup;
        let net_open = tab.network.open;
        let has_net_errors = !is_mockup && tab.view.network_requests().iter().any(net_is_error);
        let nav = (!is_mockup).then(|| {
            let view = tab.view.clone();
            let (v1, v2, v3) = (view.clone(), view.clone(), view.clone());
            let url_pill = div()
                .flex_1()
                .min_w_0()
                .h(px(28.))
                .mx(px(4.))
                .px(px(10.))
                .rounded_full()
                .bg(theme::card_surface())
                .border_1()
                .border_color(theme::card_line())
                .flex()
                .items_center()
                .gap(px(7.))
                .text_size(px(12.))
                .text_color(theme::ink_2())
                .child(icon(IconName::Globe, 12., theme::ink_muted()))
                .when_some(tab.url_input.as_ref(), |d, (_, input)| {
                    d.child(div().flex_1().min_w_0().child(Input::new(input).appearance(false).text_size(px(12.))))
                });
            let (sid_net, name_net) = (session_id.to_owned(), active_name.to_owned());
            let net_btn = div()
                .id(SharedString::from(format!("bcard-net-{active_name}")))
                .relative()
                .size(px(26.))
                .flex_none()
                .rounded(px(6.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .when(net_open, |d| d.bg(theme::card_surface_2()))
                .hover(|s| s.bg(theme::card_surface_2()))
                .tooltip(|window, cx| Tooltip::new("Network requests").build(window, cx))
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_browser_network(&sid_net, &name_net, cx)))
                .child(icon(IconName::Activity, 13.5, if net_open { theme::amber() } else { theme::ink_muted() }))
                .when(has_net_errors, |d| {
                    d.child(div().absolute().top(px(4.)).right(px(4.)).size(px(5.5)).rounded_full().bg(theme::card_red()))
                });
            let sid_pop = session_id.to_owned();
            let popout = crate::ui::bar_icon_button(SharedString::from(format!("bcard-external-{active_name}")), IconName::SquareArrowOutUpRight, true)
                .tooltip(|window, cx| Tooltip::new("Open in new window").build(window, cx))
                .on_click(cx.listener(move |this, _, _, cx| this.detach_browser(&sid_pop, cx)));
            div()
                .h(px(38.))
                .flex_none()
                .px(px(9.))
                .flex()
                .items_center()
                .gap(px(2.))
                .child(crate::ui::bar_icon_button(SharedString::from(format!("bcard-back-{active_name}")), IconName::ArrowLeft, view.can_go_back()).on_click(move |_, _, _| v1.go_back()))
                .child(crate::ui::bar_icon_button(SharedString::from(format!("bcard-fwd-{active_name}")), IconName::ArrowRight, view.can_go_forward()).on_click(move |_, _, _| v2.go_forward()))
                .child(crate::ui::bar_icon_button(SharedString::from(format!("bcard-reload-{active_name}")), IconName::RotateCw, true).on_click(move |_, _, _| v3.reload()))
                .child(url_pill)
                .child(net_btn)
                .child(popout)
        });
        let host = browser_host(tab, window, cx);
        let net_drawer = (!is_mockup && net_open).then(|| self.render_network_panel(session_id, active_name, cx));
        Some(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .children(nav)
                .child(div().flex_1().min_h_0().px(px(8.)).pb(px(if net_drawer.is_some() { 4. } else { 8. })).pt(px(2.)).flex().flex_col().child(host.rounded(px(8.))))
                .children(net_drawer)
                .into_any_element(),
        )
    }

    /// The browser / mockup card of the session view: pill tabs, the
    /// navigation row with the URL in a pill, and the page inset in its own
    /// rounded frame. `None` while the session has no docked browser.
    #[allow(dead_code)]
    pub(crate) fn render_browser_card(&mut self, session_id: &str, slot: crate::dock::Slot, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        use crate::dock::{BrowserDrag, CardDrag, CardKind, DragGhost, DragKind, Slot};
        if !self.session_has_docked_browser(session_id) {
            return None;
        }
        let active_name = self.browser_slot_active(session_id, slot)?;
        self.ensure_url_inputs(session_id, window, cx);
        let tab = &self.browsers.tabs[self.browsers.find(session_id, &active_name)?];
        let is_mockup = tab.is_mockup;
        let names = self.browser_slot_names(session_id, slot);

        let mut strip = div().id(SharedString::from(format!("bcard-tabs-{slot:?}"))).flex_1().min_w_0().h_full().flex().items_center().gap(px(2.)).overflow_x_scroll();
        for t in self.browsers.tabs_for(session_id).filter(|t| names.contains(&t.name)) {
            let active = t.name == active_name;
            let (sid, name) = (t.session_id.clone(), t.name.clone());
            let (csid, cname) = (sid.clone(), name.clone());
            let (dsid, dname) = (sid.clone(), name.clone());
            let group = SharedString::from(format!("bcard-tab-{}", t.label()));
            let fav = if t.is_mockup { theme::card_violet() } else { theme::card_blue() };
            let title = if t.title.is_empty() { if t.is_mockup { "Mockup".to_owned() } else { "New tab".to_owned() } } else { t.title.clone() };
            let drag = BrowserDrag { sid: sid.clone(), name: name.clone(), label: title.clone() };
            let flag = self.dock.drag_kind.clone();
            strip = strip.child(
                crate::ui::pill_tab(SharedString::from(format!("bcard-{}", t.label())), active)
                    .group(group.clone())
                    .max_w(px(200.))
                    .pr(px(6.))
                    .on_click(cx.listener(move |this, _, _, cx| this.activate_browser_tab(&sid, &name, slot, cx)))
                    .on_drag(drag, move |d, _, _, cx| {
                        flag.set(DragKind::Browser);
                        let label = d.label.clone();
                        cx.new(move |_| DragGhost { label, dot: fav })
                    })
                    .drag_over::<BrowserDrag>(|s, _, _, _| s.border_color(theme::amber_edge()))
                    .on_drop(cx.listener(move |this, d: &BrowserDrag, _, cx| {
                        cx.stop_propagation();
                        if d.sid == dsid && d.name != dname {
                            this.move_browser_tab(&d.sid, &d.name, slot, Some(&dname), cx);
                        }
                    }))
                    .child(
                        div()
                            .size(px(14.))
                            .flex_none()
                            .rounded(px(4.))
                            .bg(theme::alpha(fav, 0.18))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(if t.is_mockup { IconName::LayoutGrid } else { IconName::Globe }, 10., fav)),
                    )
                    .child(div().min_w_0().truncate().child(title))
                    .child(
                        div()
                            .id(SharedString::from(format!("bcard-x-{}", t.label())))
                            .size(px(16.))
                            .flex_none()
                            .rounded(px(5.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .invisible()
                            .group_hover(group, |s| s.visible())
                            .when(active, |d| d.visible())
                            .hover(|s| s.bg(theme::card_surface_2()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                let frame = json!({"sessionId": csid, "name": cname});
                                this.on_browser_frame("close_browser", &frame, cx);
                                cx.notify();
                            }))
                            .child(icon(IconName::X, 11., theme::ink_muted())),
                    ),
            );
        }
        // Dropping a tab on the bar's empty part moves it to the end of this card;
        // dragging the bar itself relocates the entire Browser/Mockup card freely.
        let sid_drop = session_id.to_owned();
        let sid_pop_bar = session_id.to_owned();
        let sid_reload = session_id.to_owned();
        let name_reload = active_name.clone();
        let card_drag = CardDrag {
            sid: session_id.to_owned(),
            kind: CardKind::Browser,
            from: Some(slot),
            label: if is_mockup { "Mockup".to_owned() } else { "Browser".to_owned() },
            dot: if is_mockup { theme::card_violet() } else { theme::card_blue() },
        };
        let bar_flag = self.dock.drag_kind.clone();
        let bar = div()
            .id(SharedString::from(format!("bcard-bar-{slot:?}")))
            .h(px(crate::ui::CARD_BAR_H))
            .flex_none()
            .px(px(9.))
            .flex()
            .items_center()
            .gap(px(4.))
            .cursor_grab()
            .on_drag(card_drag, move |d, _, _, cx| {
                bar_flag.set(DragKind::Card(CardKind::Browser));
                let (label, dot) = (d.label.clone(), d.dot);
                cx.new(move |_| DragGhost { label, dot })
            })
            .drag_over::<BrowserDrag>(|s, _, _, _| s.bg(theme::alpha(theme::amber(), 0.06)))
            .on_drop(cx.listener(move |this, d: &BrowserDrag, _, cx| {
                if d.sid == sid_drop {
                    this.move_browser_tab(&d.sid, &d.name, slot, None, cx);
                }
            }))
            .child(strip)
            .when(is_mockup, |d| {
                d.child(
                    crate::ui::bar_icon_button("bcard-mockup-reload", IconName::RotateCw, true)
                        .tooltip(|window, cx| Tooltip::new("Reload mockup").build(window, cx))
                        .on_click(cx.listener(move |this, _, _, _| {
                            if let Some(i) = this.browsers.find(&sid_reload, &name_reload) {
                                this.browsers.tabs[i].reload();
                            }
                        })),
                )
                .child(
                    crate::ui::bar_icon_button("bcard-mockup-popout", IconName::SquareArrowOutUpRight, true)
                        .tooltip(|window, cx| Tooltip::new("Open in new window").build(window, cx))
                        .on_click(cx.listener(move |this, _, _, cx| this.detach_browser(&sid_pop_bar, cx))),
                )
            })
            .when(slot == Slot::Panel, |d| d.child(div().w(px(30.)).flex_none()));

        let tab = &self.browsers.tabs[self.browsers.find(session_id, &active_name)?];
        let nav = (!is_mockup).then(|| {
            let view = tab.view.clone();
            let (v1, v2, v3) = (view.clone(), view.clone(), view.clone());
            let url_pill = div()
                .flex_1()
                .min_w_0()
                .h(px(28.))
                .mx(px(4.))
                .px(px(10.))
                .rounded_full()
                .bg(theme::card_surface())
                .border_1()
                .border_color(theme::card_line())
                .flex()
                .items_center()
                .gap(px(7.))
                .text_size(px(12.))
                .text_color(theme::ink_2())
                .child(icon(IconName::Globe, 12., theme::ink_muted()))
                .when_some(tab.url_input.as_ref(), |d, (_, input)| {
                    d.child(div().flex_1().min_w_0().child(Input::new(input).appearance(false).text_size(px(12.))))
                });
            let sid_pop = session_id.to_owned();
            let popout = crate::ui::bar_icon_button("bcard-external", IconName::SquareArrowOutUpRight, true)
                .tooltip(|window, cx| Tooltip::new("Open in new window").build(window, cx))
                .on_click(cx.listener(move |this, _, _, cx| this.detach_browser(&sid_pop, cx)));
            div()
                .h(px(38.))
                .flex_none()
                .px(px(9.))
                .flex()
                .items_center()
                .gap(px(2.))
                .child(crate::ui::bar_icon_button("bcard-back", IconName::ArrowLeft, view.can_go_back()).on_click(move |_, _, _| v1.go_back()))
                .child(crate::ui::bar_icon_button("bcard-fwd", IconName::ArrowRight, view.can_go_forward()).on_click(move |_, _, _| v2.go_forward()))
                .child(crate::ui::bar_icon_button("bcard-reload", IconName::RotateCw, true).on_click(move |_, _, _| v3.reload()))
                .child(url_pill)
                .child(popout)
        });
        let host = browser_host(tab, window, cx);
        Some(
            crate::ui::card(theme::card_bg())
                .size_full()
                .child(bar)
                .children(nav)
                .child(div().flex_1().min_h_0().px(px(8.)).pb(px(8.)).pt(px(2.)).flex().flex_col().child(host.rounded(px(8.))))
                .into_any_element(),
        )
    }

    /// The popped-out window's content: tabs and Dock in the titlebar row,
    /// the navigation toolbar, and the page filling the rest.
    pub(crate) fn render_browser_window(&mut self, session_id: &str, window: &mut Window, cx: &mut Context<Self>) -> Option<(AnyElement, String)> {
        // A window whose browser has docked back draws once more before it
        // goes; painting the host then would take the views back from the
        // main window, into a window about to close.
        let here = window.window_handle().window_id();
        if self.browsers.detached.get(session_id).is_none_or(|d| d.window.window_id() != here) {
            return None;
        }
        self.ensure_url_inputs(session_id, window, cx);
        self.sync_browser_visibility();
        let tab = self.browsers.active_tab(session_id)?;
        let title = tab.title.clone();
        let is_mockup = tab.is_mockup;
        let active_name = tab.name.clone();
        let active_name_net = active_name.clone();
        let net_open = tab.network.open;
        let has_net_errors = !is_mockup && tab.view.network_requests().iter().any(net_is_error);
        let sid = session_id.to_owned();
        let sid_open = sid.clone();
        let sid_reload = sid.clone();
        let sid_net = sid.clone();
        let reload_mockup = is_mockup.then(|| {
            div()
                .id("b-window-mockup-reload")
                .flex_none()
                .size(px(24.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(5.))
                .cursor_pointer()
                .hover(|s| s.bg(theme::surface_light()))
                .tooltip(|window, cx| Tooltip::new("Reload mockup").build(window, cx))
                .child(icon(IconName::RotateCw, 12.5, theme::zinc_400()))
                .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |this, _, _, _| {
                    if let Some(i) = this.browsers.find(&sid_reload, &active_name) {
                        this.browsers.tabs[i].reload();
                    }
                }))
        });
        let go_session = div()
            .id("b-window-session")
            .flex_none()
            .h(px(24.))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(5.))
            .rounded(px(5.))
            .text_size(px(11.5))
            .text_color(theme::zinc_200())
            .cursor_pointer()
            .hover(|s| s.bg(theme::surface_light()))
            .child("Session")
            .child(icon(IconName::SquareArrowOutUpRight, 12.5, theme::zinc_500()))
            .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, _, cx| this.focus_session_window(sid_open.clone(), cx)));
        let dock = div()
            .id("b-window-dock")
            .flex_none()
            .h(px(24.))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(5.))
            .rounded(px(5.))
            .text_size(px(11.5))
            .text_color(theme::zinc_200())
            .cursor_pointer()
            .hover(|s| s.bg(theme::surface_light()))
            .child(icon(IconName::ArrowDownToLine, 13., theme::zinc_500()))
            .child("Dock")
            .on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, _, cx| this.dock_browser(&sid, cx)));
        let header = self
            .browser_tab_strip(session_id, true, cx)
            .id("b-window-header")
            .h(px(38.))
            .pl(px(80.))
            .pr(px(8.))
            .border_b_1()
            .border_color(theme::border())
            .on_mouse_down(gpui_kit::MouseButton::Left, |ev, window, _| {
                if ev.click_count == 2 {
                    window.titlebar_double_click();
                } else {
                    window.start_window_move();
                }
            })
            .child(div().flex_1())
            .children(reload_mockup)
            .child(go_session)
            .child(dock);
        let toolbar = (!tab.is_mockup).then(|| {
            let net_btn = div()
                .id("b-window-net")
                .relative()
                .size(px(26.))
                .flex_none()
                .rounded(px(6.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .when(net_open, |d| d.bg(theme::surface_light()))
                .hover(|s| s.bg(theme::surface_light()))
                .tooltip(|window, cx| Tooltip::new("Network requests").build(window, cx))
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_browser_network(&sid_net, &active_name_net, cx)))
                .child(icon(IconName::Activity, 13.5, if net_open { theme::amber() } else { theme::zinc_400() }))
                .when(has_net_errors, |d| {
                    d.child(div().absolute().top(px(4.)).right(px(4.)).size(px(5.5)).rounded_full().bg(theme::card_red()))
                });
            browser_toolbar(tab).child(net_btn)
        });
        let host = browser_host(tab, window, cx);
        let net_drawer = (!is_mockup && net_open).then(|| self.render_network_panel(session_id, &tab.name.clone(), cx));
        let el = div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::surface())
            .font_family(theme::FONT_SANS)
            .text_color(theme::zinc_100())
            .child(header)
            .children(toolbar)
            .child(host)
            .children(net_drawer)
            .into_any_element();
        Some((el, title))
    }

    /// One pill per tab; a click brings it forward, its × closes it. In the
    /// popped-out window the strip sits in the titlebar, so presses on a tab
    /// don't move the window.
    fn browser_tab_strip(&self, session_id: &str, in_titlebar: bool, cx: &mut Context<Self>) -> Div {
        let active_name = self.browsers.active.get(session_id).cloned().unwrap_or_default();
        let mut strip = div().flex_none().flex().items_center().gap(px(2.)).min_w_0();
        for t in self.browsers.tabs_for(session_id) {
            let active = t.name == active_name;
            let (sid, name) = (t.session_id.clone(), t.name.clone());
            let (csid, cname) = (sid.clone(), name.clone());
            strip = strip.child(
                div()
                    .id(SharedString::from(format!("btab-{}", t.label())))
                    .h(px(24.))
                    .max_w(px(180.))
                    .pl(px(8.))
                    .pr(px(4.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(11.5))
                    .text_color(if active { theme::zinc_200() } else { theme::zinc_500() })
                    .when(active, |d| d.bg(theme::surface_lighter()))
                    .hover(|s| s.bg(theme::surface_light()))
                    .cursor_pointer()
                    .when(in_titlebar, |d| d.on_mouse_down(gpui_kit::MouseButton::Left, |_, _, cx| cx.stop_propagation()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.browsers.active.insert(sid.clone(), name.clone());
                        cx.notify();
                    }))
                    .child(if t.is_mockup {
                        icon(IconName::LayoutGrid, 12., if active { theme::rgb(0xa78bfa) } else { theme::zinc_500() })
                    } else {
                        icon(IconName::Globe, 12., theme::zinc_500())
                    })
                    .child(div().min_w_0().truncate().child(t.title.clone()))
                    .child(
                        div()
                            .id(SharedString::from(format!("bclose-{}", t.label())))
                            .size(px(16.))
                            .rounded(px(4.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .hover(|s| s.bg(theme::surface_lighter()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                let frame = json!({"sessionId": csid, "name": cname});
                                this.on_browser_frame("close_browser", &frame, cx);
                                cx.notify();
                            }))
                            .child(icon(IconName::X, 11., theme::zinc_500())),
                    ),
            );
        }
        strip
    }
}

fn nav_button(id: &'static str, glyph: IconName, enabled: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .size(px(26.))
        .rounded(px(6.))
        .flex()
        .items_center()
        .justify_center()
        .when(enabled, |d| d.hover(|s| s.bg(theme::surface_light())).cursor_pointer())
        .child(icon(glyph, 14., if enabled { theme::zinc_400() } else { theme::zinc_700() }))
}

/// Back / forward / reload and the URL bar.
fn browser_toolbar(tab: &BrowserTab) -> Div {
    let view = &tab.view;
    let (v1, v2, v3) = (view.clone(), view.clone(), view.clone());
    div()
        .h(px(36.))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(2.))
        .px(px(6.))
        .border_b_1()
        .border_color(theme::border())
        .child(nav_button("b-back", IconName::ArrowLeft, view.can_go_back()).on_click(move |_, _, _| v1.go_back()))
        .child(nav_button("b-fwd", IconName::ArrowRight, view.can_go_forward()).on_click(move |_, _, _| v2.go_forward()))
        .child(nav_button("b-reload", IconName::RotateCw, true).on_click(move |_, _, _| v3.reload()))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .h(px(26.))
                .mx(px(4.))
                .px(px(8.))
                .rounded(px(7.))
                .bg(theme::surface_light())
                .flex()
                .items_center()
                .text_size(px(12.))
                .when_some(tab.url_input.as_ref(), |d, (_, input)| d.child(Input::new(input).appearance(false).text_size(px(12.)))),
        )
}

/// The web view's place in the panel. GPUI composites the view beneath its
/// own content here, so anything painted later (menus, popovers, dialogs,
/// tooltips, the palette) shows over the page instead of under it, and the
/// view hides by itself in any frame that doesn't paint it.
fn browser_host(tab: &BrowserTab, window: &mut Window, cx: &mut App) -> Div {
    let native = adopt_native_view(tab, window, cx);
    let (view, host) = (tab.view.clone(), tab.host.clone());
    let placed_by_gpui = native.is_some();
    // Bounds for snapshots and for sizing a popped-out window. Where GPUI
    // can't composite native views the view is a plain subview again, placed
    // from here every frame (and kept hidden under overlays by
    // `sync_browser_visibility`).
    let probe = canvas(
        move |bounds, _, _| {
            host.set(Some(bounds));
            if !placed_by_gpui {
                view.set_frame(Rect {
                    x: f64::from(bounds.origin.x),
                    y: f64::from(bounds.origin.y),
                    width: f64::from(bounds.size.width),
                    height: f64::from(bounds.size.height),
                });
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_full();
    // Rounded to sit inside a card's frame (the native view clips itself).
    tab.view.set_corner_radius(8.);
    let area = tab.area.clone();
    let area_probe = canvas(move |bounds, _, _| area.set(Some(bounds)), |_, _, _, _| {}).absolute().size_full();
    let pinned = pinned_size(tab.viewport.get(), tab.area.get());
    let page = div().relative().bg(gpui_kit::white()).child(probe).children(native);
    let page = match pinned {
        // The size the agent asked for, centred, the rest of the area dimmed.
        Some((w, h)) => page.flex_none().w(px(w)).h(px(h)),
        None => page.size_full(),
    };
    div()
        .relative()
        .flex_1()
        .min_h_0()
        .bg(if pinned.is_some() { Hsla::from(crate::theme::base()) } else { gpui_kit::white() })
        .flex()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .child(area_probe)
        .child(page)
}

/// The pinned viewport when it fits in `area` (half a point of slack for
/// rounding), else `None`: the view fills the area.
pub(crate) fn pinned_size(viewport: Option<(f32, f32)>, area: Option<Bounds<Pixels>>) -> Option<(f32, f32)> {
    let (w, h) = viewport?;
    let a = area?;
    (w <= f32::from(a.size.width) + 0.5 && h <= f32::from(a.size.height) + 0.5).then_some((w, h))
}

thread_local! {
    /// Set once the platform turns a native view down, so later frames go
    /// straight to the subview fallback.
    static NATIVE_VIEWS_UNSUPPORTED: Cell<bool> = const { Cell::new(false) };
}

/// The tab's `NativeView` in `window`, attaching the web view to it the
/// first time this window shows it. A handle held for another window is
/// dropped first: that detaches the view there, and a view is in one
/// window's hierarchy at a time.
fn adopt_native_view(tab: &BrowserTab, window: &mut Window, cx: &mut App) -> Option<NativeView> {
    if NATIVE_VIEWS_UNSUPPORTED.get() {
        return None;
    }
    let wid = window.window_handle().window_id();
    let mut slot = tab.native.borrow_mut();
    if let Some((w, native)) = slot.as_ref() {
        if *w == wid {
            return Some(native.clone());
        }
    }
    slot.take();
    // Out of the content view it was created in (or docked back into).
    tab.view.detach_from_superview();
    // SAFETY: the web view is live, out of every hierarchy, on the main thread.
    match unsafe { NativeView::new(tab.view.ns_view(), window, cx) } {
        Ok(native) => {
            native.set_background(gpui_kit::white(), cx);
            *slot = Some((wid, native.clone()));
            Some(native)
        }
        Err(e) => {
            eprintln!("codiby: browser {}: native views unavailable, falling back to a subview: {e:#}", tab.name);
            NATIVE_VIEWS_UNSUPPORTED.set(true);
            if let Some(parent) = content_view(window) {
                // SAFETY: the window's live GPUI view, on the main thread.
                let _ = unsafe { tab.view.reparent(parent, Rect::default()) };
            }
            None
        }
    }
}

impl BrowserTab {
    /// Gives the view back from GPUI: it leaves the window that composited
    /// it, for the caller to put somewhere (or for the next host to adopt).
    pub(crate) fn release_native(&self) {
        self.native.borrow_mut().take();
    }

    /// Whether GPUI decides where the view is and when it shows.
    pub(crate) fn is_composited(&self) -> bool {
        self.native.borrow().is_some()
    }
}

/// One `browser_request`. Result shapes follow `cdp.ts` so the bridge's text
/// for the agent is identical whichever client answered.
async fn handle(view: &WebView, action: &str, args: &Value, executor: &BackgroundExecutor) -> Result<Value, String> {
    // Page exceptions arrive as `Error: msg`; CDP hands the bare message.
    let e = |err: codiby_webview::Error| err.0.strip_prefix("Error: ").map(str::to_owned).unwrap_or(err.0);
    let reference = args.get("ref").and_then(Value::as_str).map(str::to_owned);
    let need_ref = || reference.clone().ok_or_else(|| "ref is required".to_string());
    let ok = || json!({"ok": true});
    match action {
        "snapshot" => {
            let snap = view.snapshot().await.map_err(e)?;
            // Drop our document header: url and title travel separately.
            let yaml = snap.split_once('\n').map(|(_, rest)| rest.to_owned()).unwrap_or_default();
            Ok(json!({"url": view.url().unwrap_or_default(), "title": view.title().unwrap_or_default(), "yaml": yaml}))
        }
        "take_screenshot" => {
            let png = view.screenshot().await.map_err(e)?;
            Ok(json!({"format": "png", "data": base64::engine::general_purpose::STANDARD.encode(png)}))
        }
        "click" => {
            let button = match args.get("button").and_then(Value::as_str) {
                Some("right") => MouseButton::Right,
                Some("middle") => MouseButton::Middle,
                _ => MouseButton::Left,
            };
            let double = args.get("doubleClick").and_then(Value::as_bool).unwrap_or(false);
            view.click_with(&need_ref()?, button, double).await.map_err(e)?;
            Ok(ok())
        }
        "hover" => {
            view.hover(&need_ref()?).await.map_err(e)?;
            Ok(ok())
        }
        "type" => {
            let r = need_ref()?;
            // Replace the current value, as `cdp.ts` does, then type for real.
            view.focus(&r).await.map_err(e)?;
            view.evaluate(&format!(
                "const el = window.__cb.el({}); if (el.select) el.select(); else document.execCommand('selectAll'); return true;",
                Value::from(r.as_str())
            ))
            .await
            .map_err(e)?;
            let text = args.get("text").and_then(Value::as_str).unwrap_or_default();
            if text.is_empty() {
                view.press_key("Backspace").map_err(e)?;
            } else {
                view.type_text(text).map_err(e)?;
            }
            // Keys reach the page over IPC, behind any script already queued:
            // wait until they have landed so the next action sees the value.
            let probe = format!(
                "const el = window.__cb.el({}); return String(el.value ?? el.textContent ?? '');",
                Value::from(r.as_str())
            );
            for _ in 0..40 {
                let v = view.evaluate(&probe).await.unwrap_or_default();
                if v.as_str().is_some_and(|v| if text.is_empty() { v.is_empty() } else { v.ends_with(text) }) {
                    break;
                }
                executor.timer(Duration::from_millis(25)).await;
            }
            if args.get("submit").and_then(Value::as_bool).unwrap_or(false) {
                view.press_key("Enter").map_err(e)?;
            }
            Ok(ok())
        }
        "press_key" => {
            let (mods, key) = parse_key_combo(args.get("key").and_then(Value::as_str).unwrap_or_default());
            view.press_key_with(&key, mods).map_err(e)?;
            Ok(ok())
        }
        "select_option" => {
            let values = args.get("values").cloned().unwrap_or(json!([]));
            view.evaluate(&format!("return window.__cb.selectOption({}, {});", Value::from(need_ref()?), values))
                .await
                .map_err(e)?;
            Ok(ok())
        }
        "scroll" => {
            let body = match &reference {
                Some(r) => format!("window.__cb.el({}).scrollIntoView({{block: 'center'}}); return true;", Value::from(r.as_str())),
                None => format!(
                    "window.scrollTo({}, {}); return true;",
                    args.get("x").and_then(Value::as_f64).unwrap_or(0.),
                    args.get("y").and_then(Value::as_f64).unwrap_or(0.)
                ),
            };
            view.evaluate(&body).await.map_err(e)?;
            Ok(ok())
        }
        "navigate" => {
            let url = args.get("url").and_then(Value::as_str);
            // The requirements runner sends `{url}` without an action: a goto.
            match args.get("action").and_then(Value::as_str).or(url.map(|_| "goto")) {
                Some("goto") => {
                    let url = url.ok_or("url is required for goto")?;
                    if !(url.starts_with("http://") || url.starts_with("https://")) {
                        return Err(format!("only http(s) URLs can be opened: {url}"));
                    }
                    view.navigate(url).map_err(e)?;
                    executor.timer(Duration::from_millis(150)).await;
                    for _ in 0..80 {
                        if !view.is_loading() {
                            break;
                        }
                        executor.timer(Duration::from_millis(100)).await;
                    }
                }
                Some("back") => view.go_back(),
                Some("forward") => view.go_forward(),
                Some("reload") => view.reload(),
                other => return Err(format!("unknown navigate action: {other:?}")),
            }
            Ok(ok())
        }
        "evaluate" => {
            let f = args.get("function").and_then(Value::as_str).ok_or("function is required")?;
            let body = match &reference {
                Some(r) => format!("const __el = window.__cb.el({}); return await ({f}).call(__el, __el);", Value::from(r.as_str())),
                None => format!("return await ({f})();"),
            };
            Ok(json!({"value": view.evaluate(&body).await.map_err(e)?}))
        }
        "wait_for" => {
            if let Some(t) = args.get("time").and_then(Value::as_f64) {
                executor.timer(Duration::from_millis((t * 1000.) as u64)).await;
                return Ok(ok());
            }
            let text = args.get("text").and_then(Value::as_str);
            let gone = args.get("textGone").and_then(Value::as_str);
            if text.is_none() && gone.is_none() {
                return Err("wait_for requires one of text, textGone or time".into());
            }
            let timeout = args.get("timeoutMs").and_then(Value::as_u64).unwrap_or(5000);
            let start = std::time::Instant::now();
            loop {
                let body = view.evaluate("return document.body ? document.body.innerText : ''").await.unwrap_or_default();
                let page = body.as_str().unwrap_or_default();
                let met = text.is_none_or(|t| page.contains(t)) && gone.is_none_or(|g| !page.contains(g));
                if met {
                    return Ok(ok());
                }
                if start.elapsed() >= Duration::from_millis(timeout) {
                    return Err(format!("wait_for timed out after {timeout}ms"));
                }
                executor.timer(Duration::from_millis(100)).await;
            }
        }
        "console_messages" => {
            let tail = args.get("tail").and_then(Value::as_u64).unwrap_or(50).min(200) as usize;
            let all = view.console_messages();
            let entries: Vec<Value> = all.iter().rev().take(tail).rev().map(|m| json!(m)).collect();
            Ok(json!({"entries": entries}))
        }
        "network_requests" => {
            let tail = args.get("tail").and_then(Value::as_u64).unwrap_or(50).min(200) as usize;
            let all = view.network_requests();
            let entries: Vec<Value> = all
                .iter()
                .rev()
                .take(tail)
                .rev()
                .map(|n| {
                    let mut o = json!({"requestId": n.id.to_string(), "method": n.method, "url": n.url, "ts": n.ts});
                    if let Some(st) = n.status { o["status"] = json!(st); }
                    if let Some(m) = &n.mime_type { o["mimeType"] = json!(m); }
                    if n.from_cache { o["fromCache"] = json!(true); }
                    if let Some(er) = &n.error { o["errorText"] = json!(er); }
                    if let Some(t) = n.end_ts { o["endTs"] = json!(t); }
                    o
                })
                .collect();
            Ok(json!({"entries": entries}))
        }
        "handle_dialog" => {
            if view.pending_dialog().is_none() {
                return Ok(json!({"ok": true, "handled": null}));
            }
            let accept = args.get("accept").and_then(Value::as_bool).unwrap_or(true);
            let text = args.get("promptText").and_then(Value::as_str);
            let d = view.handle_dialog(accept, text).map_err(e)?;
            let kind = match d.kind {
                DialogKind::Alert => "alert",
                DialogKind::Confirm => "confirm",
                DialogKind::Prompt => "prompt",
            };
            let mut handled = json!({"type": kind, "message": d.message});
            if let Some(dp) = d.default_text {
                handled["defaultPrompt"] = json!(dp);
            }
            Ok(json!({"ok": true, "handled": handled}))
        }
        other => Err(format!("unsupported browser action: {other}")),
    }
}

/// Lets the window's first frame hand over its `NSView`.
/// A press on GPUI's own content takes keyboard input back from a web view
/// (or from the window, after a focused view left it), so the field GPUI
/// focuses gets the keys again.
pub(crate) fn reclaim_keyboard(window: &Window) {
    if let Some(v) = content_view(window) {
        // SAFETY: the window's live GPUI view, on the main thread.
        unsafe { codiby_webview::focus_host(v) };
    }
}

pub(crate) fn content_view(window: &Window) -> Option<NonNull<c_void>> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::AppKit(h) => Some(h.ns_view),
        _ => None,
    }
}

// ── Chrome-style Network DevTools panel ────────────────────────────────────

fn net_is_error(r: &NetworkRequest) -> bool {
    r.error.is_some() || r.status.is_some_and(|s| s >= 400)
}

fn net_short_name(url: &str) -> String {
    let without_scheme = url
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(url);
    let Some((host, rest)) = without_scheme.split_once('/') else {
        return without_scheme.to_owned();
    };
    let (path, query) = match rest.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (rest, None),
    };
    let trimmed = path.trim_end_matches('/');
    let seg = trimmed.rsplit('/').next().unwrap_or("");
    let base = if seg.is_empty() { host } else { seg };
    match query {
        Some(q) if !q.is_empty() => format!("{base}?{q}"),
        _ => base.to_owned(),
    }
}

fn net_matches_filter(r: &NetworkRequest, filter: NetFilter, query: &str) -> bool {
    let type_ok = match filter {
        NetFilter::All => true,
        NetFilter::Fetch => matches!(r.resource_type.as_str(), "fetch" | "xhr"),
        NetFilter::Doc => r.resource_type == "document",
        NetFilter::Js => r.resource_type == "script",
        NetFilter::Css => r.resource_type == "stylesheet",
        NetFilter::Img => r.resource_type == "image",
        NetFilter::Errors => net_is_error(r),
    };
    if !type_ok {
        return false;
    }
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return true;
    }
    r.url.to_ascii_lowercase().contains(&q)
        || r.method.to_ascii_lowercase().contains(&q)
        || r.resource_type.to_ascii_lowercase().contains(&q)
        || r.status.is_some_and(|s| s.to_string().contains(&q))
        || r.error.as_deref().is_some_and(|e| e.to_ascii_lowercase().contains(&q))
}

fn net_format_duration(r: &NetworkRequest) -> String {
    match r.end_ts {
        Some(end) => {
            let ms = (end - r.ts).max(0.0);
            if ms >= 1000.0 {
                format!("{:.2} s", ms / 1000.0)
            } else {
                format!("{} ms", ms.round() as u64)
            }
        }
        None if r.finished => "0 ms".into(),
        None => "…".into(),
    }
}

fn net_format_size(r: &NetworkRequest) -> String {
    if r.from_cache {
        return "cache".into();
    }
    match r.content_length {
        Some(b) if b >= 1024 * 1024 => format!("{:.1} MB", b as f64 / (1024.0 * 1024.0)),
        Some(b) if b >= 1024 => format!("{:.1} KB", b as f64 / 1024.0),
        Some(b) if b >= 0 => format!("{b} B"),
        _ => "—".into(),
    }
}

fn net_status_style(r: &NetworkRequest) -> (String, Rgba) {
    if r.error.is_some() {
        return ("ERR".into(), theme::card_red());
    }
    match r.status {
        Some(s) if s >= 500 => (s.to_string(), theme::card_red()),
        Some(s) if s >= 400 => (s.to_string(), theme::amber()),
        Some(s) if s >= 300 => (s.to_string(), theme::card_blue()),
        Some(s) if s >= 200 => (s.to_string(), theme::card_green()),
        Some(s) => (s.to_string(), theme::ink_muted()),
        None if r.finished => ("—".into(), theme::ink_muted()),
        None => ("…".into(), theme::ink_muted()),
    }
}

fn net_parse_query(url: &str) -> Vec<(String, String)> {
    let Some((_, rest)) = url.split_once('?') else {
        return Vec::new();
    };
    let query = rest.split('#').next().unwrap_or(rest);
    if query.is_empty() {
        return Vec::new();
    }
    query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|pair| {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            (
                crate::shell::percent_decode(&k.replace('+', " ")),
                crate::shell::percent_decode(&v.replace('+', " ")),
            )
        })
        .collect()
}

fn net_pretty_json(raw: &str) -> Option<String> {
    let t = raw.trim();
    if !(t.starts_with('{') || t.starts_with('[')) {
        return None;
    }
    let val: Value = serde_json::from_str(t).ok()?;
    serde_json::to_string_pretty(&val).ok()
}

impl CodibyApp {
    pub(crate) fn toggle_browser_network(&mut self, sid: &str, name: &str, cx: &mut Context<Self>) {
        if let Some(i) = self.browsers.find(sid, name) {
            let t = &mut self.browsers.tabs[i];
            t.network.open = !t.network.open;
            if t.network.open {
                t.network.last_fingerprint = t.view.network_fingerprint();
            } else {
                t.network.selected_id = None;
            }
            cx.notify();
        }
    }

    fn render_network_panel(&self, session_id: &str, tab_name: &str, cx: &mut Context<Self>) -> AnyElement {
        use crate::layout::Handle;

        let Some(idx) = self.browsers.find(session_id, tab_name) else {
            return div().into_any_element();
        };
        let tab = &self.browsers.tabs[idx];
        let all = tab.view.network_requests();
        let total = all.len();
        let filter = tab.network.filter;
        let active_tab = tab.network.tab;
        let query = tab
            .network
            .filter_input
            .as_ref()
            .map(|(_, input)| input.read(cx).value().to_string())
            .unwrap_or_default();
        let selected_id = tab.network.selected_id;
        let rows: Vec<NetworkRequest> = all.into_iter().filter(|r| net_matches_filter(r, filter, &query)).collect();
        let shown = rows.len();
        let selected = selected_id.and_then(|id| rows.iter().find(|r| r.id == id).cloned());
        let drawer_h = self.layout.browser_net_h;
        let inspector_w = self.layout.browser_net_w;

        let (sid_clear, name_clear) = (session_id.to_owned(), tab_name.to_owned());
        let (sid_close, name_close) = (session_id.to_owned(), tab_name.to_owned());

        // Top vertical resize bar (like Chrome DevTools horizontal splitter).
        let held_h = self.layout.dragging(Handle::BrowserNetH);
        let resize_top = self
            .resize_handle(Handle::BrowserNetH, cx)
            .w_full()
            .h(px(6.))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .bg(if held_h { theme::alpha(theme::amber(), 0.22) } else { theme::card_surface() })
            .border_t_1()
            .border_color(if held_h { theme::amber() } else { theme::card_line() })
            .hover(|s| s.bg(theme::alpha(theme::amber(), 0.14)))
            .child(
                div()
                    .w(px(34.))
                    .h(px(2.5))
                    .rounded_full()
                    .bg(if held_h { theme::amber() } else { theme::card_line() }),
            );

        let mut filter_pills = div().flex_none().flex().items_center().gap(px(2.));
        for f in NetFilter::ALL {
            let active = f == filter;
            let (sid_f, name_f) = (session_id.to_owned(), tab_name.to_owned());
            filter_pills = filter_pills.child(
                div()
                    .id(SharedString::from(format!("net-f-{tab_name}-{f:?}")))
                    .h(px(20.))
                    .px(px(6.))
                    .rounded(px(5.))
                    .flex()
                    .items_center()
                    .text_size(px(10.5))
                    .font_weight(if active { FontWeight::MEDIUM } else { FontWeight::NORMAL })
                    .text_color(if active { theme::ink() } else { theme::ink_muted() })
                    .when(active, |d| d.bg(theme::card_surface_2()))
                    .hover(|s| s.bg(theme::card_surface_2()).text_color(theme::ink()))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(i) = this.browsers.find(&sid_f, &name_f) {
                            this.browsers.tabs[i].network.filter = f;
                            cx.notify();
                        }
                    }))
                    .child(f.label()),
            );
        }

        let filter_box = div()
            .w(px(150.))
            .h(px(22.))
            .px(px(7.))
            .rounded(px(6.))
            .bg(theme::card_surface())
            .border_1()
            .border_color(theme::card_line())
            .flex()
            .items_center()
            .gap(px(5.))
            .child(icon(IconName::Search, 10.5, theme::ink_muted()))
            .when_some(tab.network.filter_input.as_ref(), |d, (_, input)| {
                d.child(div().flex_1().min_w_0().child(Input::new(input).appearance(false).text_size(px(11.))))
            });

        let toolbar = div()
            .h(px(30.))
            .flex_none()
            .px(px(8.))
            .border_b_1()
            .border_color(theme::card_line())
            .bg(theme::card_surface())
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                div()
                    .id(SharedString::from(format!("net-clear-{tab_name}")))
                    .size(px(22.))
                    .flex_none()
                    .rounded(px(5.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::card_surface_2()))
                    .tooltip(|window, cx| Tooltip::new("Clear network log").build(window, cx))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(i) = this.browsers.find(&sid_clear, &name_clear) {
                            let t = &mut this.browsers.tabs[i];
                            t.view.clear_network_requests();
                            t.network.selected_id = None;
                            t.network.last_fingerprint = (0, 0);
                            cx.notify();
                        }
                    }))
                    .child(icon(IconName::Trash, 11.5, theme::ink_muted())),
            )
            .child(filter_box)
            .child(filter_pills)
            .child(div().flex_1())
            .child(
                div()
                    .flex_none()
                    .font_family(theme::FONT_MONO)
                    .text_size(px(10.))
                    .text_color(theme::ink_muted())
                    .child(if shown == total {
                        format!("{total} req")
                    } else {
                        format!("{shown}/{total} req")
                    }),
            )
            .child(
                div()
                    .id(SharedString::from(format!("net-close-{tab_name}")))
                    .size(px(22.))
                    .flex_none()
                    .rounded(px(5.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::card_surface_2()))
                    .tooltip(|window, cx| Tooltip::new("Close Network").build(window, cx))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_browser_network(&sid_close, &name_close, cx)))
                    .child(icon(IconName::X, 11.5, theme::ink_muted())),
            );

        let col_header = div()
            .h(px(22.))
            .flex_none()
            .px(px(8.))
            .border_b_1()
            .border_color(theme::card_line())
            .bg(theme::card_surface())
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(px(10.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme::ink_muted())
            .child(div().flex_1().min_w_0().child("Name"))
            .child(div().w(px(46.)).flex_none().child("Status"))
            .child(div().w(px(44.)).flex_none().child("Method"))
            .child(div().w(px(52.)).flex_none().child("Type"))
            .child(div().w(px(52.)).flex_none().child("Size"))
            .child(div().w(px(50.)).flex_none().child("Time"));

        let mut list = div()
            .id(SharedString::from(format!("net-rows-{tab_name}")))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col();

        if rows.is_empty() {
            list = list.child(
                div()
                    .w_full()
                    .py(px(24.))
                    .px(px(16.))
                    .flex()
                    .justify_center()
                    .text_size(px(11.5))
                    .text_color(theme::ink_muted())
                    .child(if total == 0 {
                        "No network requests recorded yet — reload or navigate to capture traffic."
                    } else {
                        "No requests match the current filter."
                    }),
            );
        } else {
            for (ix, req) in rows.iter().enumerate() {
                let req_id = req.id;
                let is_sel = selected_id == Some(req_id);
                let is_err = net_is_error(req);
                let (status_txt, status_col) = net_status_style(req);
                let name_txt = net_short_name(&req.url);
                let (sid_r, name_r) = (session_id.to_owned(), tab_name.to_owned());
                list = list.child(
                    div()
                        .id(SharedString::from(format!("net-row-{tab_name}-{req_id}-{ix}")))
                        .h(px(24.))
                        .w_full()
                        .flex_none()
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .font_family(theme::FONT_MONO)
                        .text_size(px(11.))
                        .when(is_sel, |d| d.bg(theme::alpha(theme::amber(), 0.16)))
                        .when(!is_sel && ix % 2 == 1, |d| d.bg(theme::alpha(theme::card_surface(), 0.45)))
                        .hover(|s| s.bg(theme::card_surface_2()))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(i) = this.browsers.find(&sid_r, &name_r) {
                                let sel = &mut this.browsers.tabs[i].network.selected_id;
                                *sel = if *sel == Some(req_id) { None } else { Some(req_id) };
                                cx.notify();
                            }
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_color(if is_err { theme::card_red() } else if is_sel { theme::ink() } else { theme::ink_2() })
                                .child(name_txt),
                        )
                        .child(div().w(px(46.)).flex_none().font_weight(FontWeight::MEDIUM).text_color(status_col).child(status_txt))
                        .child(div().w(px(44.)).flex_none().text_color(theme::ink_muted()).child(req.method.clone()))
                        .child(div().w(px(52.)).flex_none().truncate().text_color(theme::ink_muted()).child(req.resource_type.clone()))
                        .child(div().w(px(52.)).flex_none().truncate().text_color(theme::ink_muted()).child(net_format_size(req)))
                        .child(div().w(px(50.)).flex_none().truncate().text_color(theme::ink_muted()).child(net_format_duration(req))),
                );
            }
        }

        let table = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(col_header)
            .child(list);

        let inspector = selected.map(|req| {
            let (sid_x, name_x) = (session_id.to_owned(), tab_name.to_owned());
            let (status_txt, status_col) = net_status_style(&req);
            let query_params = net_parse_query(&req.url);
            let has_payload = !query_params.is_empty() || req.request_body.is_some();

            // Left horizontal resize handle between table and inspector.
            let held_w = self.layout.dragging(Handle::BrowserNetW);
            let resize_left = self
                .resize_handle(Handle::BrowserNetW, cx)
                .w(px(5.))
                .h_full()
                .flex_none()
                .bg(if held_w { theme::alpha(theme::amber(), 0.35) } else { theme::card_line() })
                .hover(|s| s.bg(theme::alpha(theme::amber(), 0.30)));

            // Chrome-style tab bar: [×] Headers | Payload | Preview | Response | Timing ... [Copy]
            let mut tab_strip = div()
                .id(SharedString::from(format!("net-tabs-{tab_name}")))
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .items_center()
                .gap(px(2.))
                .overflow_x_scroll();
            for nt in NetTab::ALL {
                // Match Chrome: show Payload tab when request has query params or body, or if selected.
                if nt == NetTab::Payload && !has_payload && active_tab != NetTab::Payload {
                    continue;
                }
                let is_on = nt == active_tab;
                let (sid_t, name_t) = (session_id.to_owned(), tab_name.to_owned());
                tab_strip = tab_strip.child(
                    div()
                        .id(SharedString::from(format!("net-tab-{tab_name}-{nt:?}")))
                        .relative()
                        .h_full()
                        .px(px(8.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .text_size(px(10.5))
                        .font_weight(if is_on { FontWeight::MEDIUM } else { FontWeight::NORMAL })
                        .text_color(if is_on { theme::ink() } else { theme::ink_muted() })
                        .hover(|s| s.text_color(theme::ink()).bg(theme::card_surface_2()))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(i) = this.browsers.find(&sid_t, &name_t) {
                                this.browsers.tabs[i].network.tab = nt;
                                cx.notify();
                            }
                        }))
                        .child(nt.label())
                        .when(is_on, |d| d.child(div().absolute().bottom_0().left_0().right_0().h(px(2.)).bg(theme::amber()))),
                );
            }

            let copy_text = match active_tab {
                NetTab::Payload => req.request_body.clone().unwrap_or_else(|| req.url.clone()),
                NetTab::Preview | NetTab::Response => req.response_body.clone().unwrap_or_else(|| req.url.clone()),
                NetTab::Headers | NetTab::Timing => req.url.clone(),
            };
            let copy_tip = match active_tab {
                NetTab::Payload if req.request_body.is_some() => "Copy payload",
                NetTab::Preview | NetTab::Response if req.response_body.is_some() => "Copy response",
                _ => "Copy URL",
            };

            let kv = |k: &'static str, v: String, val_col: Rgba| {
                div()
                    .w_full()
                    .flex()
                    .items_start()
                    .gap(px(6.))
                    .text_size(px(10.5))
                    .child(div().w(px(90.)).flex_none().font_weight(FontWeight::MEDIUM).text_color(theme::ink_muted()).child(k))
                    .child(div().flex_1().min_w_0().font_family(theme::FONT_MONO).text_color(val_col).child(v))
            };
            let pair_section = |title: String, pairs: &[(String, String)], empty_msg: &'static str| {
                let mut sec = div()
                    .w_full()
                    .pt(px(8.))
                    .mt(px(6.))
                    .border_t_1()
                    .border_color(theme::card_line())
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(div().text_size(px(10.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::ink()).child(title));
                if pairs.is_empty() {
                    sec = sec.child(div().text_size(px(10.5)).text_color(theme::ink_muted()).child(empty_msg));
                } else {
                    for (k, v) in pairs {
                        sec = sec.child(
                            div()
                                .w_full()
                                .flex()
                                .items_start()
                                .gap(px(6.))
                                .font_family(theme::FONT_MONO)
                                .text_size(px(10.))
                                .child(div().flex_none().font_weight(FontWeight::MEDIUM).text_color(theme::ink_2()).child(format!("{k}:")))
                                .child(div().flex_1().min_w_0().text_color(theme::ink_muted()).child(v.clone())),
                        );
                    }
                }
                sec
            };
            let code_box = |text: String| {
                div()
                    .w_full()
                    .p(px(8.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(theme::card_line())
                    .bg(theme::card_surface())
                    .font_family(theme::FONT_MONO)
                    .text_size(px(10.5))
                    .line_height(px(15.5))
                    .text_color(theme::ink_2())
                    .child(text)
            };

            let tab_body: AnyElement = match active_tab {
                NetTab::Headers => div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(div().text_size(px(10.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::ink()).child("General"))
                    .child(kv("Request URL", req.url.clone(), theme::ink_2()))
                    .child(kv("Request Method", req.method.clone(), theme::ink_2()))
                    .child(kv("Status Code", status_txt.clone(), status_col))
                    .child(kv("Resource Type", req.resource_type.clone(), theme::ink_muted()))
                    .when_some(req.mime_type.clone(), |d, m| d.child(kv("Content-Type", m, theme::ink_muted())))
                    .when(req.from_cache, |d| d.child(kv("Cache", "Served from HTTP cache".into(), theme::card_blue())))
                    .when_some(req.error.clone(), |d, e| d.child(kv("Error", e, theme::card_red())))
                    .child(pair_section(format!("Response Headers ({})", req.response_headers.len()), &req.response_headers, "None captured"))
                    .child(pair_section(format!("Request Headers ({})", req.request_headers.len()), &req.request_headers, "None captured"))
                    .into_any_element(),
                NetTab::Payload => {
                    let mut col = div().w_full().flex().flex_col().gap(px(6.));
                    if !query_params.is_empty() {
                        col = col.child(pair_section(
                            format!("Query String Parameters ({})", query_params.len()),
                            &query_params,
                            "",
                        ));
                    }
                    if let Some(body) = &req.request_body {
                        let shown_body = net_pretty_json(body).unwrap_or_else(|| body.clone());
                        col = col
                            .child(div().text_size(px(10.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::ink()).child("Request Payload"))
                            .child(code_box(shown_body));
                    }
                    if query_params.is_empty() && req.request_body.is_none() {
                        col = col.child(div().py(px(12.)).text_size(px(11.)).text_color(theme::ink_muted()).child("No payload for this request."));
                    }
                    col.into_any_element()
                }
                NetTab::Preview => match &req.response_body {
                    Some(body) if !body.trim().is_empty() => {
                        let formatted = net_pretty_json(body).unwrap_or_else(|| body.clone());
                        div().w_full().flex().flex_col().gap(px(6.)).child(code_box(formatted)).into_any_element()
                    }
                    _ => div()
                        .py(px(12.))
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .text_size(px(11.))
                        .text_color(theme::ink_muted())
                        .child("No response preview available for this resource.")
                        .child(div().text_size(px(10.)).child("Previews are captured for Fetch and XHR text/JSON responses."))
                        .into_any_element(),
                },
                NetTab::Response => match &req.response_body {
                    Some(body) if !body.is_empty() => div().w_full().child(code_box(body.clone())).into_any_element(),
                    _ => div()
                        .py(px(12.))
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .text_size(px(11.))
                        .text_color(theme::ink_muted())
                        .child("This request has no captured response data.")
                        .child(div().text_size(px(10.)).child("Response bodies are captured for Fetch and XHR text/JSON calls."))
                        .into_any_element(),
                },
                NetTab::Timing => {
                    let dur_ms = req.end_ts.map(|e| (e - req.ts).max(0.0)).unwrap_or(0.0);
                    let frac = (dur_ms / 1000.0).clamp(0.06, 1.0) as f32;
                    let bar_col = if net_is_error(&req) { theme::card_red() } else if req.from_cache { theme::card_blue() } else { theme::card_green() };
                    let state_label = if req.error.is_some() {
                        "Failed"
                    } else if req.finished {
                        "Finished"
                    } else {
                        "Pending"
                    };
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .child(div().text_size(px(10.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::ink()).child("Request Timing"))
                        .child(
                            div()
                                .w_full()
                                .p(px(8.))
                                .rounded(px(6.))
                                .bg(theme::card_surface())
                                .border_1()
                                .border_color(theme::card_line())
                                .flex()
                                .flex_col()
                                .gap(px(6.))
                                .child(
                                    div()
                                        .w_full()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .text_size(px(10.5))
                                        .child(div().text_color(theme::ink_2()).child("Total Duration"))
                                        .child(div().font_family(theme::FONT_MONO).text_color(theme::ink()).child(net_format_duration(&req))),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .h(px(8.))
                                        .rounded_full()
                                        .bg(theme::card_surface_2())
                                        .overflow_hidden()
                                        .child(div().h_full().w(relative(frac)).rounded_full().bg(bar_col)),
                                ),
                        )
                        .child(kv("State", state_label.into(), status_col))
                        .child(kv("Size", net_format_size(&req), theme::ink_2()))
                        .child(kv("Source", if req.from_cache { "HTTP Cache".into() } else { "Network".into() }, theme::ink_muted()))
                        .into_any_element()
                }
            };

            div()
                .flex_none()
                .h_full()
                .flex()
                .flex_row()
                .child(resize_left)
                .child(
                    div()
                        .w(px(inspector_w))
                        .flex_none()
                        .h_full()
                        .bg(theme::card_bg())
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .h(px(26.))
                                .flex_none()
                                .px(px(4.))
                                .border_b_1()
                                .border_color(theme::card_line())
                                .bg(theme::card_surface())
                                .flex()
                                .items_center()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .id(SharedString::from(format!("net-insp-x-{tab_name}")))
                                        .size(px(20.))
                                        .flex_none()
                                        .rounded(px(4.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(theme::card_surface_2()))
                                        .tooltip(|window, cx| Tooltip::new("Close inspector").build(window, cx))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(i) = this.browsers.find(&sid_x, &name_x) {
                                                this.browsers.tabs[i].network.selected_id = None;
                                                cx.notify();
                                            }
                                        }))
                                        .child(icon(IconName::X, 11., theme::ink_muted())),
                                )
                                .child(tab_strip)
                                .child(
                                    div()
                                        .id(SharedString::from(format!("net-copy-{tab_name}")))
                                        .size(px(20.))
                                        .flex_none()
                                        .rounded(px(4.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(theme::card_surface_2()))
                                        .tooltip(move |window, cx| Tooltip::new(copy_tip).build(window, cx))
                                        .on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copy_text.clone())))
                                        .child(icon(IconName::Copy, 10.5, theme::ink_muted())),
                                ),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("net-insp-body-{tab_name}")))
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .p(px(8.))
                                .child(tab_body),
                        ),
                )
        });

        div()
            .id(SharedString::from(format!("net-drawer-{tab_name}")))
            .h(px(drawer_h))
            .w_full()
            .flex_none()
            .bg(theme::card_bg())
            .flex()
            .flex_col()
            .child(resize_top)
            .child(toolbar)
            .child(div().flex_1().min_h_0().w_full().flex().flex_row().child(table).children(inspector))
            .into_any_element()
    }
}

#[cfg(test)]
mod network_ui_tests {
    use super::*;

    fn req(url: &str, method: &str, rtype: &str, status: Option<i64>, error: Option<&str>) -> NetworkRequest {
        let mut r = NetworkRequest::default();
        r.id = 1;
        r.method = method.into();
        r.url = url.into();
        r.resource_type = rtype.into();
        r.status = status;
        r.error = error.map(str::to_owned);
        r.ts = 1000.0;
        r.end_ts = Some(1042.0);
        r.finished = true;
        r
    }

    #[::core::prelude::v1::test]
    fn formats_network_name_size_and_duration() {
        assert_eq!(net_short_name("https://api.example.com/v1/orders?limit=20"), "orders?limit=20");
        assert_eq!(net_short_name("https://example.com/"), "example.com");
        let mut r = req("https://example.com/app.js", "GET", "script", Some(200), None);
        assert_eq!(net_format_duration(&r), "42 ms");
        r.end_ts = Some(2500.0);
        assert_eq!(net_format_duration(&r), "1.50 s");
        r.content_length = Some(2048);
        assert_eq!(net_format_size(&r), "2.0 KB");
        r.from_cache = true;
        assert_eq!(net_format_size(&r), "cache");
    }

    #[::core::prelude::v1::test]
    fn filters_by_resource_type_error_and_query() {
        let ok_fetch = req("https://api.test/users", "POST", "fetch", Some(201), None);
        let fail_xhr = req("https://api.test/pay", "POST", "xhr", Some(500), None);
        let img = req("https://cdn.test/logo.png", "GET", "image", Some(200), None);

        assert!(net_matches_filter(&ok_fetch, NetFilter::Fetch, ""));
        assert!(!net_matches_filter(&img, NetFilter::Fetch, ""));
        assert!(net_matches_filter(&img, NetFilter::Img, "logo"));
        assert!(!net_matches_filter(&ok_fetch, NetFilter::Errors, ""));
        assert!(net_matches_filter(&fail_xhr, NetFilter::Errors, "500"));
        assert!(net_matches_filter(&fail_xhr, NetFilter::All, "post"));
    }

    #[::core::prelude::v1::test]
    fn parses_query_params_and_pretty_prints_json() {
        let params = net_parse_query("https://api.test/search?q=hello+world&page=2#top");
        assert_eq!(params, vec![("q".into(), "hello world".into()), ("page".into(), "2".into())]);
        assert!(net_parse_query("https://api.test/plain").is_empty());

        let pretty = net_pretty_json(r#"{"ok":true,"n":3}"#).unwrap();
        assert!(pretty.contains("\n"));
        assert!(pretty.contains("\"ok\": true"));
        assert!(net_pretty_json("plain text").is_none());
    }
}

#[cfg(test)]
mod resize_tests {
    use super::pinned_size;
    use gpui_kit::{Bounds, point, px, size};

    fn area(w: f32, h: f32) -> Option<Bounds<gpui_kit::Pixels>> {
        Some(Bounds { origin: point(px(0.), px(0.)), size: size(px(w), px(h)) })
    }

    #[::core::prelude::v1::test]
    fn a_size_that_fits_is_kept_exactly() {
        assert_eq!(pinned_size(Some((390., 844.)), area(600., 900.)), Some((390., 844.)));
        assert_eq!(pinned_size(Some((600., 900.)), area(599.7, 900.)), Some((600., 900.)));
    }

    #[::core::prelude::v1::test]
    fn too_big_or_unknown_area_fills_instead() {
        assert_eq!(pinned_size(Some((1440., 900.)), area(600., 900.)), None);
        assert_eq!(pinned_size(Some((400., 400.)), None), None);
        assert_eq!(pinned_size(None, area(600., 900.)), None);
    }
}
