//! A session's browser popped out into a window of its own, as terminals
//! are. The web views themselves move: each window's host composites the
//! session's views (GPUI `NativeView`, see `browser::browser_host`), and
//! `WebView::reparent` holds them in the new window (and back on dock) until
//! it paints, so pages keep their state and every `browser_request` keeps
//! answering.
//!
//! The window's content is drawn by `CodibyApp::render_browser_window`, so
//! tabs, URL bars and titles stay one model with the side pane. Closing the
//! window docks the browser back; closing its last tab closes the window.

use std::ffi::c_void;
use std::ptr::NonNull;

use codiby_webview::Rect;
use gpui_kit::component::TitleBar;
use gpui_kit::*;

use crate::app::CodibyApp;
use crate::theme;

pub(crate) struct DetachedBrowser {
    pub window: AnyWindowHandle,
    /// The window's content `NSView`, parent of the session's web views.
    pub parent: NonNull<c_void>,
    #[cfg_attr(not(feature = "snapshot"), allow(dead_code))]
    pub root: Entity<BrowserWindow>,
}

/// The popped-out window's root view.
pub(crate) struct BrowserWindow {
    app: WeakEntity<CodibyApp>,
    session_id: String,
    title: String,
    _subs: Vec<Subscription>,
}

impl BrowserWindow {
    fn new(app: Entity<CodibyApp>, session_id: String, title: String, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let weak = app.downgrade();
        let sid = session_id.clone();
        // The titlebar's close (or ⌘W): the views go home before the window does.
        window.on_window_should_close(cx, move |_, cx| {
            if let Some(app) = weak.upgrade() {
                app.update(cx, |a, cx| a.on_browser_docked(&sid, cx));
            }
            true
        });
        let observe = cx.observe(&app, |_, _, cx| cx.notify());
        Self { app: app.downgrade(), session_id, title, _subs: vec![observe] }
    }
}

impl BrowserWindow {
    /// The window's title (the front page's).
    #[cfg(feature = "snapshot")]
    pub(crate) fn title(&self) -> &str {
        &self.title
    }
}

impl Render for BrowserWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(app) = self.app.upgrade() else { return div().into_any_element() };
        let sid = self.session_id.clone();
        let Some((body, title, drag_capture)) = app.update(cx, |a, cx| {
            let (body, title) = a.render_browser_window(&sid, window, cx)?;
            let drag_capture = a.render_drag_capture(cx);
            Some((body, title, drag_capture))
        }) else {
            return div().size_full().bg(theme::surface()).into_any_element();
        };
        let title = if title.is_empty() { "Browser".to_owned() } else { title };
        if title != self.title {
            window.set_window_title(&title);
            self.title = title;
        }
        div()
            .relative()
            .size_full()
            .capture_any_mouse_down(|_, window, _| crate::browser::reclaim_keyboard(window))
            .on_action(cx.listener(|this, _: &crate::shortcuts::CloseTab, window, cx| {
                let sid = this.session_id.clone();
                if let Some(app) = this.app.upgrade() {
                    app.update(cx, |a, cx| a.on_browser_docked(&sid, cx));
                }
                window.remove_window();
            }))
            .child(body)
            .children(drag_capture)
            .into_any_element()
    }
}

fn open_browser_window(app: Entity<CodibyApp>, sid: String, cx: &mut App) {
    let a = app.read(cx);
    let Some(tab) = a.browsers.active_tab(&sid).or_else(|| a.browsers.tabs_for(&sid).next()) else {
        app.update(cx, |a, _| a.browsers.popping.remove(&sid));
        return;
    };
    let title = if tab.title.is_empty() { "Browser".to_owned() } else { tab.title.clone() };
    // Roomier than the side pane, at least as big as it was; exactly the
    // agent's viewport (plus tabs and URL bar) when it asked for one.
    let was = tab.host.get().map(|b| b.size).unwrap_or_default();
    let size = match tab.viewport.get() {
        Some((w, h)) => size(px(w.max(480.)), px((h + WINDOW_CHROME_H).max(320.))),
        None => size(px(f32::from(was.width).max(1100.)), px((f32::from(was.height) + WINDOW_CHROME_H).max(780.))),
    };
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size, cx))),
        titlebar: Some(TitlebarOptions { title: Some(title.clone().into()), ..TitleBar::title_bar_options() }),
        window_min_size: Some(gpui_kit::size(px(480.), px(320.))),
        ..Default::default()
    };
    let (app2, sid2) = (app.clone(), sid.clone());
    let opened = gpui_kit::open_window(options, cx, move |window, cx| cx.new(|cx| BrowserWindow::new(app2, sid2, title, window, cx)));
    let parent = opened.as_ref().ok().and_then(|(w, _)| w.update(cx, |_, window, _| crate::browser::content_view(window)).ok().flatten());
    app.update(cx, |a, cx| {
        a.browsers.popping.remove(&sid);
        let (window, root) = match opened {
            Ok(w) => w,
            Err(e) => {
                eprintln!("codiby: pop out browser: {e}");
                return;
            }
        };
        let Some(parent) = parent else {
            eprintln!("codiby: pop out browser: the window has no content view");
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, _| window.remove_window());
            });
            return;
        };
        for t in a.browsers.tabs_for(&sid) {
            // The main window lets go of it; the new window's host adopts it.
            t.release_native();
            // The first frame already laid the window out: start at that place.
            // SAFETY: `parent` is the new window's live content view, on the main thread.
            if let Err(e) = unsafe { t.view.reparent(parent, to_rect(t.host.get())) } {
                eprintln!("codiby: pop out browser {}: {e}", t.name);
            }
        }
        a.drop_url_inputs(&sid);
        a.browsers.detached.insert(sid.clone(), DetachedBrowser { window, parent, root });
        a.browsers.open_panels.insert(sid);
        cx.notify();
    });
}

/// Height of the popped-out window's tabs and URL bar above the page.
const WINDOW_CHROME_H: f32 = 74.;
/// `browser_resize` bounds, as in the bridge's tool.
const MIN_SIDE: f64 = 200.;
const MAX_SIDE: f64 = 4096.;

fn to_rect(b: Option<Bounds<Pixels>>) -> Rect {
    b.map(|b| Rect {
        x: f64::from(b.origin.x),
        y: f64::from(b.origin.y),
        width: f64::from(b.size.width),
        height: f64::from(b.size.height),
    })
    .unwrap_or_default()
}

impl CodibyApp {
    /// `browser_resize`: pins the page to `width`×`height` points. It stays in
    /// the side pane when that fits; otherwise the browser pops out into a
    /// window sized for it (or its window grows). Without a size the page
    /// fills its pane or window again. Answers, once laid out, with the size
    /// the page really got and where.
    pub(crate) fn browser_resize(&mut self, sid: &str, name: &str, args: &serde_json::Value, request_id: String, cx: &mut Context<Self>) {
        let Some(i) = self.browsers.find(sid, name) else { return };
        let side = |k: &str| args.get(k).and_then(serde_json::Value::as_f64).map(|v| v.clamp(MIN_SIDE, MAX_SIDE).round() as f32);
        let want = side("width").zip(side("height"));
        let tab = &self.browsers.tabs[i];
        tab.viewport.set(want);
        let (host, area) = (tab.host.clone(), tab.area.clone());
        let detached = self.browsers.detached.contains_key(sid);
        let fits = want.is_some_and(|v| crate::browser::pinned_size(Some(v), area.get()).is_some());
        let mode = match want {
            None => "fill",
            Some(_) if fits => if detached { "window" } else { "panel" },
            Some(_) => "window",
        };
        // Make the page active so the size is visible on screen.
        self.browsers.active.insert(sid.to_owned(), name.to_owned());
        self.browsers.open_panels.insert(sid.to_owned());
        if let Some((w, h)) = want.filter(|_| !fits) {
            if detached {
                self.grow_browser_window(sid, w, h, &area, cx);
            } else {
                self.detach_browser(sid, cx);
            }
        }
        cx.notify();
        let sid = sid.to_owned();
        cx.spawn(async move |this, cx| {
            // A popped-out window takes a few frames to open and lay out.
            cx.background_executor().timer(std::time::Duration::from_millis(if mode == "window" { 700 } else { 250 })).await;
            // The window opened smaller than asked (its chrome is a guess): grow once more.
            if let Some((w, h)) = want {
                let short = host.get().is_some_and(|b| f32::from(b.size.width) + 0.5 < w || f32::from(b.size.height) + 0.5 < h);
                if short {
                    let grown = this
                        .update(cx, |this, cx| {
                            let open = this.browsers.detached.contains_key(&sid);
                            if open {
                                this.grow_browser_window(&sid, w, h, &area, cx);
                            }
                            open
                        })
                        .unwrap_or(false);
                    if grown {
                        cx.background_executor().timer(std::time::Duration::from_millis(400)).await;
                    }
                }
            }
            let got = host.get().map(|b| (f32::from(b.size.width).round(), f32::from(b.size.height).round())).unwrap_or_default();
            let reply = serde_json::json!({
                "type": "browser_response", "sessionId": sid, "requestId": request_id,
                "result": {"width": got.0, "height": got.1, "mode": mode},
            });
            let _ = this.update(cx, |this, _| this.client_for(&sid).send(reply));
        })
        .detach();
    }

    /// Resizes the session's popped-out window so its page area is `w`×`h`.
    fn grow_browser_window(&mut self, sid: &str, w: f32, h: f32, area: &std::rc::Rc<std::cell::Cell<Option<Bounds<Pixels>>>>, cx: &mut Context<Self>) {
        let Some(window) = self.browsers.detached.get(sid).map(|d| d.window) else { return };
        let area = area.get();
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, _| {
                let now = window.viewport_size();
                // Whatever the window spends around the page area stays the same.
                let (cw, ch) = match area {
                    Some(a) => ((f32::from(now.width) - f32::from(a.size.width)).max(0.), (f32::from(now.height) - f32::from(a.size.height)).max(0.)),
                    None => (0., WINDOW_CHROME_H),
                };
                window.resize(size(px(w + cw), px(h + ch)));
            });
        });
    }

    pub(crate) fn browser_detached(&self, session_id: &str) -> bool {
        self.browsers.detached.contains_key(session_id)
    }

    /// Pops the session's browser (every tab) out into its own window, or
    /// brings that window up.
    pub(crate) fn detach_browser(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if self.browsers.detached.contains_key(session_id) {
            self.raise_browser_window(session_id, cx);
            return;
        }
        if self.browsers.tabs_for(session_id).next().is_none() || !self.browsers.popping.insert(session_id.to_owned()) {
            return;
        }
        // A new window draws its first frame as it opens, and that frame
        // reads this app: open it once this update is over.
        let app = cx.entity();
        let sid = session_id.to_owned();
        cx.defer(move |cx| open_browser_window(app, sid, cx));
    }

    /// Brings the browser back into the side pane and closes its window.
    pub(crate) fn dock_browser(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if let Some(window) = self.browsers.detached.get(session_id).map(|d| d.window) {
            self.on_browser_docked(session_id, cx);
            // Later: this may run inside that very window's event handler.
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, _| window.remove_window());
            });
        }
    }

    /// The session's views go back to the main window (its window is
    /// closing or closed). Nothing else happens to them.
    pub(crate) fn on_browser_docked(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if self.browsers.detached.remove(session_id).is_none() {
            return;
        }
        if let Some(parent) = self.browsers.parent {
            for t in self.browsers.tabs_for(session_id) {
                // Out of the closing window's compositing first.
                t.release_native();
                t.view.set_visible(false);
                // SAFETY: the main window's content view lives as long as the app.
                if let Err(e) = unsafe { t.view.reparent(parent, to_rect(None)) } {
                    eprintln!("codiby: dock browser {}: {e}", t.name);
                }
                // Its side-pane bounds come back with the next frame.
                t.host.set(None);
            }
        }
        self.drop_url_inputs(session_id);
        cx.notify();
    }

    /// A popped-out browser comes to the front (`focus_browser`, its tab).
    pub(crate) fn raise_browser_window(&self, session_id: &str, cx: &mut Context<Self>) {
        if let Some(window) = self.browsers.detached.get(session_id).map(|d| d.window) {
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, _| window.activate_window());
            });
        }
    }

    /// The browser is gone: so is its window (no dock, nothing to bring back).
    pub(crate) fn close_browser_window(&mut self, session_id: &str, cx: &mut Context<Self>) {
        if let Some(d) = self.browsers.detached.remove(session_id) {
            let window = d.window;
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, _| window.remove_window());
            });
        }
    }

    /// The active session's browser, for palette commands.
    pub(crate) fn active_browser(&self) -> Option<String> {
        self.active.clone().filter(|sid| self.session_has_browser(sid))
    }
}
