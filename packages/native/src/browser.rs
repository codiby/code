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

use std::ffi::c_void;
use std::ptr::NonNull;
use std::rc::Rc;
use std::time::Duration;

use base64::Engine as _;
use codiby_webview::{DialogKind, MouseButton, Rect, WebView, parse_key_combo};
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};

use crate::app::CodibyApp;
use crate::theme;
use crate::ui::icon;

pub(crate) struct BrowserTab {
    pub session_id: String,
    pub name: String,
    pub title: String,
    pub view: Rc<WebView>,
    url_input: Option<Entity<InputState>>,
    last_url: String,
    _sub: Option<Subscription>,
}

impl BrowserTab {
    fn label(&self) -> String {
        format!("browser-{}-{}", self.session_id, self.name)
    }
}

#[derive(Default)]
pub(crate) struct Browsers {
    /// The window's content `NSView`, parent of every web view.
    pub parent: Option<NonNull<c_void>>,
    pub tabs: Vec<BrowserTab>,
    /// Session id → name of the browser tab in front.
    pub active: std::collections::HashMap<String, String>,
    /// Session ids whose browser panel is open.
    pub open_panels: std::collections::HashSet<String>,
}

impl Browsers {
    fn find(&self, session_id: &str, name: &str) -> Option<usize> {
        self.tabs.iter().position(|t| t.session_id == session_id && t.name == name)
    }

    pub fn tabs_for<'a>(&'a self, session_id: &'a str) -> impl Iterator<Item = &'a BrowserTab> + 'a {
        self.tabs.iter().filter(move |t| t.session_id == session_id)
    }
}

fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or_default().to_owned()
}

fn normalize_url(input: &str) -> String {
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
            "open_browser" => {
                let url = s(frame, "url");
                if let Some(i) = self.browsers.find(&sid, &name) {
                    let _ = self.browsers.tabs[i].view.navigate(&url);
                } else if let Some(parent) = self.browsers.parent {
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
                                view: Rc::new(view),
                                url_input: None,
                                last_url: url,
                                _sub: None,
                            });
                        }
                        Err(e) => eprintln!("codiby: browser {name}: {e}"),
                    }
                }
                self.browsers.active.insert(sid.clone(), name);
                self.browsers.open_panels.insert(sid);
                self.ensure_browser_tick(cx);
                true
            }
            "close_browser" => {
                if let Some(i) = self.browsers.find(&sid, &name) {
                    self.browsers.tabs.remove(i);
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
                    self.browsers.open_panels.insert(sid);
                }
                true
            }
            "browser_request" => {
                let Some(i) = self.browsers.find(&sid, &name) else { return true };
                let view = self.browsers.tabs[i].view.clone();
                let request_id = s(frame, "requestId");
                let action = s(frame, "action");
                let args = frame.get("args").cloned().unwrap_or(Value::Null);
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

    /// Shows only the web view that is on screen; everything else stays hidden
    /// (but alive, so the agent can keep driving it).
    pub(crate) fn sync_browser_visibility(&self) {
        let visible = self
            .active
            .as_ref()
            .filter(|_| self.nav == crate::model::NavView::Sessions && self.palette.is_none() && self.overlays.modal.is_none() && self.right.preview.is_none())
            .filter(|sid| self.session_has_browser(sid))
            .and_then(|sid| self.browsers.active.get(sid).map(|n| (sid.clone(), n.clone())));
        for t in &self.browsers.tabs {
            let on = visible.as_ref().is_some_and(|(sid, n)| *sid == t.session_id && *n == t.name);
            t.view.set_visible(on);
        }
    }

    pub(crate) fn render_browser_panel(&mut self, session_id: &str, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let active_name = self.browsers.active.get(session_id).cloned().unwrap_or_default();
        // URL bars are created lazily: they need a window.
        for t in self.browsers.tabs.iter_mut().filter(|t| t.session_id == session_id) {
            if t.url_input.is_none() {
                let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search or enter URL"));
                let view = t.view.clone();
                let sub = cx.subscribe_in(&input, window, move |_, input, ev: &InputEvent, _, cx| {
                    if let InputEvent::PressEnter { .. } = ev {
                        let url = normalize_url(&input.read(cx).value());
                        let _ = view.navigate(&url);
                    }
                });
                t.url_input = Some(input);
                t._sub = Some(sub);
            }
            if let Some(input) = &t.url_input {
                let focused = input.read(cx).focus_handle(cx).is_focused(window);
                if !focused && input.read(cx).value() != t.last_url.as_str() {
                    let url = t.last_url.clone();
                    input.update(cx, |s, cx| s.set_value(url, window, cx));
                }
            }
        }
        let Some(tab) = self.browsers.tabs.iter().find(|t| t.session_id == session_id && t.name == active_name) else {
            return div().into_any_element();
        };
        let view = tab.view.clone();
        let frame_view = view.clone();

        let mut strip = div().h(px(32.)).flex_none().flex().items_center().gap(px(2.)).px(px(6.)).border_b_1().border_color(theme::border());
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
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.browsers.active.insert(sid.clone(), name.clone());
                        cx.notify();
                    }))
                    .child(icon(IconName::Globe, 12., theme::zinc_500()))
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

        let nav_btn = |id: &'static str, glyph: IconName, enabled: bool| {
            div()
                .id(id)
                .size(px(26.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .justify_center()
                .when(enabled, |d| d.hover(|s| s.bg(theme::surface_light())).cursor_pointer())
                .child(icon(glyph, 14., if enabled { theme::zinc_400() } else { theme::zinc_700() }))
        };
        let (v1, v2, v3) = (view.clone(), view.clone(), view.clone());
        let toolbar = div()
            .h(px(36.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(2.))
            .px(px(6.))
            .border_b_1()
            .border_color(theme::border())
            .child(nav_btn("b-back", IconName::ArrowLeft, view.can_go_back()).on_click(move |_, _, _| v1.go_back()))
            .child(nav_btn("b-fwd", IconName::ArrowRight, view.can_go_forward()).on_click(move |_, _, _| v2.go_forward()))
            .child(nav_btn("b-reload", IconName::RotateCw, true).on_click(move |_, _, _| v3.reload()))
            .child(
                div()
                    .flex_1()
                    .h(px(26.))
                    .ml(px(4.))
                    .px(px(8.))
                    .rounded(px(7.))
                    .bg(theme::surface_light())
                    .flex()
                    .items_center()
                    .text_size(px(12.))
                    .when_some(tab.url_input.as_ref(), |d, input| d.child(Input::new(input).appearance(false).text_size(px(12.)))),
            );

        // The web view is a native subview: this element only reserves its
        // place and hands the bounds over every frame.
        let host = canvas(
            move |bounds, _, _| {
                frame_view.set_frame(Rect {
                    x: f64::from(bounds.origin.x),
                    y: f64::from(bounds.origin.y),
                    width: f64::from(bounds.size.width),
                    height: f64::from(bounds.size.height),
                });
            },
            |_, _, _, _| {},
        )
        .size_full();

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::surface())
            .child(strip)
            .child(toolbar)
            .child(div().flex_1().min_h_0().bg(gpui_kit::white()).child(host))
            .into_any_element()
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
pub(crate) fn content_view(window: &Window) -> Option<NonNull<c_void>> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::AppKit(h) => Some(h.ns_view),
        _ => None,
    }
}
