//! `CODIBY_SELFTEST_TYPING=1`: clicks the composer and types into it with
//! real AppKit events (`NSWindow sendEvent:`, so the window's first responder
//! decides who gets the keys, as for a person at the keyboard), in every
//! situation that has put a web view or another window in the way: a docked
//! browser on a page that focuses its own input, a click inside that page,
//! the agent typing into it, a popped-out browser, the palette, the new
//! session stage. Each step logs the window's first responder and checks the
//! composer's value and that its placeholder is painted when empty. Exits 1
//! on any failure.
//!
//! Nothing reaches the bridge: the app's client is swapped for a detached
//! one, the session is a local fixture, and Enter is never pressed.

use std::process::{Child, Command};
use std::rc::Rc;
use std::time::Duration;

use codiby_webview::WebView;
use gpui_kit::*;
use serde_json::json;

use crate::api::Client;
use crate::app::CodibyApp;

const PORT: u16 = 8767;
const SID: &str = "typing-selftest";

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
    }
}

struct T {
    view: Entity<CodibyApp>,
    main: AnyWindowHandle,
    cx: AsyncApp,
    failed: u32,
    passed: u32,
}

impl T {
    async fn wait(&self, ms: u64) {
        self.cx.background_executor().timer(Duration::from_millis(ms)).await;
    }

    fn draw(&mut self, w: AnyWindowHandle) {
        let _ = self.cx.update_window(w, |_, window, cx| crate::snapshot_frame(window, cx).map(|_| ()));
    }

    fn check(&mut self, ok: bool, name: &str, detail: String) {
        eprintln!("typing: {} {name} — {detail}", if ok { "PASS" } else { "FAIL" });
        if ok { self.passed += 1 } else { self.failed += 1 }
    }

    fn value(&mut self) -> String {
        let view = self.view.clone();
        self.cx.update(|cx| view.read(cx).composer.read(cx).value().to_string())
    }

    fn set_value(&mut self, v: &str) {
        let (view, v) = (self.view.clone(), v.to_owned());
        let _ = self.cx.update_window(self.main, move |_, window, cx| {
            view.update(cx, |a, cx| a.composer.update(cx, |s, cx| s.set_value(v, window, cx)))
        });
    }

    fn content_view(&mut self, w: AnyWindowHandle) -> Option<std::ptr::NonNull<std::ffi::c_void>> {
        self.cx.update_window(w, |_, window, _| crate::browser::content_view(window)).ok().flatten()
    }

    fn webview(&mut self) -> Option<Rc<WebView>> {
        let view = self.view.clone();
        self.cx.update(|cx| view.read(cx).browsers.tabs_for(SID).next().map(|t| t.view.clone()))
    }

    fn app(&mut self, f: impl FnOnce(&mut CodibyApp, &mut Window, &mut Context<CodibyApp>)) {
        let view = self.view.clone();
        let _ = self.cx.update_window(self.main, move |_, window, cx| view.update(cx, |a, cx| f(a, window, cx)));
    }

    fn responder(&mut self, label: &str) -> String {
        let Some(v) = self.content_view(self.main) else { return String::new() };
        // SAFETY: the main window's content view is live; main thread.
        let r = unsafe { appkit::describe(v) };
        eprintln!("typing:   [{label}] {r}");
        r
    }

    /// A real press and release at the middle of the composer.
    async fn click_composer(&mut self) {
        self.draw(self.main);
        let view = self.view.clone();
        let Some(b) = self.cx.update(|cx| view.read(cx).composer_bounds.get()) else {
            self.check(false, "composer on screen", "no bounds".into());
            return;
        };
        let p = b.center();
        let Some(v) = self.content_view(self.main) else { return };
        // SAFETY: live content view, main thread, no GPUI borrow held.
        unsafe {
            appkit::mouse(v, true, p);
        }
        self.wait(60).await;
        unsafe {
            appkit::mouse(v, false, p);
        }
        self.wait(60).await;
        self.draw(self.main);
    }

    /// A real click at `(x, y)` in the web view's page.
    async fn click_page(&mut self, wv: &WebView, x: f64, y: f64) {
        let Some(win) = wv.window_view() else { return };
        // SAFETY: the web view's window content view is live; main thread.
        unsafe {
            appkit::mouse_in(win, wv, true, x, y);
        }
        self.wait(60).await;
        unsafe {
            appkit::mouse_in(win, wv, false, x, y);
        }
        self.wait(150).await;
    }

    /// Keys through the main window, as AppKit sends them to its first responder.
    async fn type_keys(&mut self, keys: &[(&str, u16)]) {
        let Some(v) = self.content_view(self.main) else { return };
        for (chars, code) in keys {
            // SAFETY: live content view, main thread, no GPUI borrow held.
            unsafe { appkit::key(v, chars, *code) };
            self.draw(self.main);
            self.wait(20).await;
        }
        self.wait(60).await;
    }

    /// Clicks the composer (unless `click` is false), types "hi", erases a
    /// letter, and checks the draft and the placeholder.
    async fn scenario(&mut self, name: &str, click: bool) {
        eprintln!("typing: ── {name}");
        self.set_value("");
        self.draw(self.main);
        self.wait(60).await;
        let ink = self.placeholder_ink();
        self.check(ink > 40, &format!("{name}: placeholder painted"), format!("{ink} inked pixels"));
        self.responder("before");
        if click {
            self.click_composer().await;
            self.responder("after click");
        }
        self.type_keys(&[("h", 4), ("i", 34), ("j", 38)]).await;
        let typed = self.value();
        self.type_keys(&[("\u{7f}", 51)]).await;
        let erased = self.value();
        self.responder("after typing");
        self.check(typed == "hij" && erased == "hi", &format!("{name}: typing reaches the composer"), format!("typed {typed:?}, after backspace {erased:?}"));
        self.set_value("");
    }

    /// How many pixels of the empty composer differ from its background: the
    /// placeholder's text when it is painted.
    fn placeholder_ink(&mut self) -> usize {
        let view = self.view.clone();
        let Some(b) = self.cx.update(|cx| view.read(cx).composer_bounds.get()) else { return 0 };
        let Ok((Ok(img), scale)) = self.cx.update_window(self.main, |_, window, cx| (crate::snapshot_frame(window, cx), window.scale_factor())) else { return 0 };
        let (x0, y0) = ((f32::from(b.origin.x) * scale) as u32, (f32::from(b.origin.y) * scale) as u32);
        let (w, h) = ((f32::from(b.size.width) * scale) as u32, (f32::from(b.size.height) * scale) as u32);
        let lum = |p: &image::Rgba<u8>| (p[0] as i32 * 3 + p[1] as i32 * 6 + p[2] as i32) / 10;
        let (x1, y1) = ((x0 + w).min(img.width()), (y0 + h).min(img.height()));
        if x0 >= x1 || y0 >= y1 {
            return 0;
        }
        let bg = lum(img.get_pixel(x1 - 2, y1 - 2));
        let mut n = 0;
        for y in y0..y1 {
            for x in x0..x1 {
                if (lum(img.get_pixel(x, y)) - bg).abs() > 40 {
                    n += 1;
                }
            }
        }
        n
    }
}

pub fn run(view: Entity<CodibyApp>, window: AnyWindowHandle, cx: &mut App) {
    let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/../webview/tests/fixture");
    let server = Command::new("python3")
        .args(["-m", "http.server", &PORT.to_string(), "--bind", "127.0.0.1", "--directory", fixture])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(Server)
        .expect("start fixture server");
    let (client, _replies) = Client::detached();
    view.update(cx, |v, _| {
        v.client = client;
        v.remotes = Default::default();
    });
    cx.spawn(async move |cx| {
        let _server = server;
        let _replies = _replies;
        let mut t = T { view: view.clone(), main: window, cx: cx.clone(), failed: 0, passed: 0 };
        t.wait(2500).await;
        // A session of our own, idle and loaded, so nothing is fetched for it.
        t.app(|a, _, cx| {
            a.sessions.retain(|s| s.id != SID);
            a.sessions.push(serde_json::from_value(json!({"id": SID, "name": "Typing", "cwd": "/tmp", "permission_mode": "default"})).expect("session"));
            a.chats.insert(SID.into(), crate::app::Chat { loaded: true, ..Default::default() });
            a.active = Some(SID.into());
            a.nav = crate::model::NavView::Sessions;
            cx.notify();
        });
        t.wait(600).await;

        t.scenario("in-session composer, no browser", true).await;
        // Enter on an empty draft sends nothing and leaves no newline (the
        // client is detached, so nothing would leave anyway).
        t.click_composer().await;
        t.type_keys(&[("\r", 36)]).await;
        let after = t.value();
        let ink = t.placeholder_ink();
        t.check(after.is_empty() && ink > 40, "Enter on an empty composer leaves it empty", format!("value {after:?}, placeholder ink {ink}"));

        // The agent opens a page whose input focuses itself, while the
        // person is in the composer.
        t.app(|a, window, cx| a.composer.update(cx, |s, cx| s.focus(window, cx)));
        let url = format!("http://127.0.0.1:{PORT}/autofocus.html");
        let f = json!({"sessionId": SID, "name": "preview", "url": url, "title": "Search"});
        t.app(|a, _, cx| {
            a.on_browser_frame("open_browser", &f, cx);
            cx.notify();
        });
        t.wait(1800).await;
        t.draw(t.main);
        let detached = { let v = t.view.clone(); t.cx.update(|cx| v.read(cx).browser_detached(SID)) };
        let wv = t.webview();
        t.check(!detached && wv.as_ref().is_some_and(|w| w.is_visible()), "a new browser opens docked and shown", format!("detached={detached}"));
        t.scenario("browser opened while typing (no click)", false).await;
        t.scenario("docked browser on an autofocus page", true).await;

        if let Some(wv) = wv.clone() {
            // The person clicks into the page and types there. A real click
            // brings the app forward first; a posted one doesn't, and AppKit
            // gives a page in a window that isn't key no keyboard input.
            let _ = t.cx.update_window(t.main, |_, window, cx| {
                cx.activate(true);
                window.activate_window();
            });
            t.wait(400).await;
            let _ = wv.evaluate("q.value = ''; return true;").await;
            t.click_page(&wv, 60., 36.).await;
            let r = t.responder("after clicking the page");
            t.type_keys(&[("x", 7), ("y", 16)]).await;
            t.wait(200).await;
            let page = wv.evaluate("return q.value;").await.unwrap_or_default();
            let composer = t.value();
            if r.ends_with("keyWindow=none") {
                eprintln!("typing: SKIP typing into the page after clicking it — the app isn't active (another app took the front)");
                t.set_value("");
            } else {
                t.check(page == "xy", "typing into the page after clicking it", format!("q.value = {page}"));
                t.check(composer.is_empty(), "the composer is left alone meanwhile", format!("{composer:?}"));
            }
            t.scenario("composer after clicking the page", true).await;

            // The agent types into the page while the person is in the composer.
            t.app(|a, window, cx| a.composer.update(cx, |s, cx| s.focus(window, cx)));
            let f = json!({"sessionId": SID, "name": "preview", "requestId": "t1", "action": "type", "args": {"ref": "", "text": "zz"}});
            let _ = wv.evaluate("q.value = ''; return true;").await;
            let _ = wv.type_text("ab");
            let _ = wv.press_key("Enter");
            let _ = f;
            // The keys go back to the composer once WebKit has the typed ones.
            t.wait(500).await;
            let page = wv.evaluate("return q.value;").await.unwrap_or_default();
            t.check(page == "ab", "the agent's typing reaches the page", format!("q.value = {page}"));
            t.scenario("agent typed into the page (no click)", false).await;
            t.scenario("agent typed into the page", true).await;

            // Popped out: the new window comes up front.
            t.app(|a, _, cx| a.detach_browser(SID, cx));
            t.wait(800).await;
            let dw = { let v = t.view.clone(); t.cx.update(|cx| v.read(cx).browsers.detached.get(SID).map(|d| d.window)) };
            if let Some(dw) = dw {
                t.draw(dw);
            }
            t.check(dw.is_some(), "browser popped out", String::new());
            t.scenario("popped-out browser", true).await;
            t.app(|a, _, cx| a.dock_browser(SID, cx));
            t.wait(600).await;
            t.scenario("docked back", true).await;
        }

        // A cx-html block in the thread (a web view of its own) whose page
        // focuses a field, then a press inside it.
        let html = "Here:\n\n```ui\n<cx-html><input id=\"f\" autofocus><script>document.getElementById('f').focus()</script></cx-html>\n```\n\nDone.";
        let m: crate::api::ChatMessage = serde_json::from_value(json!({"id": "h1", "role": "assistant", "content": html, "timestamp": 0})).expect("message");
        t.app(|a, _, cx| {
            a.browsers.open_panels.remove(SID);
            a.chats.insert(SID.into(), crate::app::Chat { messages: vec![m], loaded: true, ..Default::default() });
            a.active = Some(SID.into());
            a.chat_follow();
            cx.notify();
        });
        for _ in 0..6 {
            t.draw(t.main);
            t.wait(250).await;
        }
        let frames = t.cx.update(|_| crate::markdown::visible_html_frames());
        t.check(!frames.is_empty(), "a cx-html frame is on screen", format!("{} frame(s)", frames.len()));
        t.scenario("cx-html frame that focuses itself (no click)", false).await;
        t.scenario("cx-html frame in the thread", true).await;
        if let Some((_, fv)) = frames.first() {
            t.click_page(fv, 20., 12.).await;
            t.responder("after clicking the cx-html frame");
            t.scenario("composer after clicking the cx-html frame", true).await;
        }

        // A press in the thread (it takes GPUI focus, for the selection
        // bar's keys), then back to the composer.
        let thread_at = { let v = t.view.clone(); t.cx.update(|cx| v.read(cx).composer_bounds.get()) }.map(|b| point(b.center().x, b.origin.y - px(120.)));
        if let (Some(p), Some(cv)) = (thread_at, t.content_view(t.main)) {
            unsafe { appkit::mouse(cv, true, p) };
            t.wait(60).await;
            unsafe { appkit::mouse(cv, false, p) };
            t.wait(120).await;
            t.responder("after a press in the thread");
        }
        t.scenario("composer after a press in the thread", true).await;

        // The palette, opened and closed again.
        t.app(|a, window, cx| a.toggle_palette(window, cx));
        t.wait(200).await;
        t.app(|a, window, cx| a.toggle_palette(window, cx));
        t.wait(200).await;
        t.scenario("after the palette", true).await;

        // The new session stage.
        t.app(|a, _, cx| {
            a.active = None;
            cx.notify();
        });
        t.wait(400).await;
        t.scenario("new session stage", true).await;

        eprintln!("typing: {} passed, {} failed", t.passed, t.failed);
        let code = if t.failed == 0 { 0 } else { 1 };
        let _ = t.cx.update(|cx| cx.quit());
        std::process::exit(code);
    })
    .detach();
}

mod appkit {
    use std::ffi::c_void;
    use std::ptr::NonNull;

    use codiby_webview::WebView;
    use gpui_kit::{Pixels, Point};
    use objc2_app_kit::{NSApplication, NSEvent, NSEventModifierFlags, NSEventType, NSView};
    use objc2_core_foundation::CGPoint;
    use objc2_foundation::{MainThreadMarker, NSProcessInfo, NSString};

    fn send_mouse(view: &NSView, down: bool, loc: CGPoint) {
        let Some(window) = view.window() else { return };
        let kind = if down { NSEventType::LeftMouseDown } else { NSEventType::LeftMouseUp };
        let ev = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
            kind,
            loc,
            NSEventModifierFlags::empty(),
            NSProcessInfo::processInfo().systemUptime(),
            window.windowNumber(),
            None,
            0,
            1,
            if down { 1. } else { 0. },
        );
        // Posted, so the run loop sends it the way it sends a real one (as
        // `NSApp.currentEvent`, through `NSApp sendEvent:`).
        if let (Some(ev), Some(mtm)) = (ev, MainThreadMarker::new()) {
            NSApplication::sharedApplication(mtm).postEvent_atStart(&ev, false);
        }
    }

    /// A press or release at GPUI's top-left point `p` of the window.
    pub(super) unsafe fn mouse(ns_view: NonNull<c_void>, down: bool, p: Point<Pixels>) {
        let view: &NSView = unsafe { ns_view.cast().as_ref() };
        let (x, y) = (f64::from(f32::from(p.x)), f64::from(f32::from(p.y)));
        let local = if view.isFlipped() { CGPoint::new(x, y) } else { CGPoint::new(x, view.bounds().size.height - y) };
        send_mouse(view, down, view.convertPoint_toView(local, None));
    }

    /// A press or release at `(x, y)` in the web view's page.
    pub(super) unsafe fn mouse_in(win: NonNull<c_void>, wv: &WebView, down: bool, x: f64, y: f64) {
        let view: &NSView = unsafe { win.cast().as_ref() };
        let (x, y) = wv.window_point_of(x, y);
        send_mouse(view, down, CGPoint::new(x, y));
    }

    /// A key press and release, sent to the window like the keyboard's.
    pub(super) unsafe fn key(ns_view: NonNull<c_void>, chars: &str, code: u16) {
        let view: &NSView = unsafe { ns_view.cast().as_ref() };
        let Some(window) = view.window() else { return };
        let s = NSString::from_str(chars);
        for kind in [NSEventType::KeyDown, NSEventType::KeyUp] {
            let ev = NSEvent::keyEventWithType_location_modifierFlags_timestamp_windowNumber_context_characters_charactersIgnoringModifiers_isARepeat_keyCode(
                kind,
                CGPoint::ZERO,
                NSEventModifierFlags::empty(),
                NSProcessInfo::processInfo().systemUptime(),
                window.windowNumber(),
                None,
                &s,
                &s,
                false,
                code,
            );
            if let Some(ev) = ev {
                window.sendEvent(&ev);
            }
        }
    }

    /// The window's first responder and the app's key window, for the log.
    pub(super) unsafe fn describe(ns_view: NonNull<c_void>) -> String {
        let view: &NSView = unsafe { ns_view.cast().as_ref() };
        let Some(window) = view.window() else { return "no window".into() };
        let fr = window.firstResponder().map(|r| r.class().name().to_string_lossy().into_owned()).unwrap_or_else(|| "nil".into());
        let key = MainThreadMarker::new()
            .and_then(|m| NSApplication::sharedApplication(m).keyWindow())
            .map(|k| if std::ptr::eq(&*k, &*window) { "main".to_owned() } else { format!("other ({})", k.title()) })
            .unwrap_or_else(|| "none".into());
        format!("firstResponder={fr} keyWindow={key}")
    }
}
