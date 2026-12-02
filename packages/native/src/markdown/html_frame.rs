//! `cx-html`: the agent's free HTML, run in a WKWebView of its own (the web
//! app's sandboxed iframe). The view is a native subview over the window, so
//! this element only reserves its place: each frame it hands the view its
//! bounds clipped to the chat's scroll area, and scrolls the page by the part
//! clipped off the top. Views not painted in a frame are hidden.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::time::Duration;

use base64::Engine as _;
use codiby_webview::{Rect, WebView};
use gpui_kit::*;

const MAX_HEIGHT: f32 = 1600.;

struct Frame {
    view: Rc<WebView>,
    doc: u64,
    height: Rc<Cell<f32>>,
    painted: Cell<u64>,
    scrolled: Cell<f32>,
    bounds: Cell<Option<Bounds<Pixels>>>,
}

thread_local! {
    static FRAMES: RefCell<HashMap<String, Rc<Frame>>> = RefCell::new(HashMap::new());
    static GENERATION: Cell<u64> = const { Cell::new(1) };
    static SUPPRESSED: Cell<bool> = const { Cell::new(false) };
}

/// Called once per window render, before the chat paints: hides the views
/// the previous frame did not paint, and all of them while `suppress` (an
/// overlay the native views would cover is open).
pub fn begin_frame(suppress: bool) {
    // Views painted in the frame just finished carry `generation`; this
    // frame paints with the next one.
    let generation = GENERATION.with(|g| {
        let n = g.get();
        g.set(n + 1);
        n
    });
    SUPPRESSED.with(|s| s.set(suppress));
    FRAMES.with(|f| {
        for frame in f.borrow().values() {
            if suppress || frame.painted.get() < generation {
                frame.view.set_visible(false);
                frame.bounds.set(None);
            }
        }
    });
}

/// The visible views and where they are, for compositing snapshots.
#[allow(dead_code)]
pub fn visible() -> Vec<(Bounds<Pixels>, Rc<WebView>)> {
    FRAMES.with(|f| f.borrow().values().filter_map(|fr| fr.bounds.get().map(|b| (b, fr.view.clone()))).collect())
}

fn measure(view: Rc<WebView>, height: Rc<Cell<f32>>, cx: &mut App) {
    let fe = cx.foreground_executor().clone();
    cx.spawn(async move |cx| {
        for ms in [60u64, 200, 500, 1000, 2000, 4000] {
            cx.background_executor().timer(Duration::from_millis(ms)).await;
            let f = view.evaluate("return Math.ceil(document.documentElement.getBoundingClientRect().height);");
            let Ok(v) = fe.spawn(f).await else { continue };
            let Some(h) = v.as_f64().filter(|h| *h > 0.) else { continue };
            let h = (h as f32).min(MAX_HEIGHT);
            if (h - height.get()).abs() >= 1. {
                height.set(h);
                cx.update(|cx| cx.refresh_windows());
            }
        }
    })
    .detach();
}

fn frame_for(key: &str, html: &str, window: &mut Window, cx: &mut App) -> Option<Rc<Frame>> {
    let doc = super::html_frame_doc(html);
    let mut h = std::collections::hash_map::DefaultHasher::new();
    doc.hash(&mut h);
    let doc_hash = h.finish();
    if let Some(f) = FRAMES.with(|f| f.borrow().get(key).cloned()).filter(|f| f.doc == doc_hash) {
        return Some(f);
    }
    let parent = crate::browser::content_view(window)?;
    let view = unsafe { WebView::new(parent, Rect { x: 0., y: 0., width: 10., height: 10. }) }.ok()?;
    view.set_transparent();
    view.set_visible(false);
    let url = format!("data:text/html;charset=utf-8;base64,{}", base64::engine::general_purpose::STANDARD.encode(doc.as_bytes()));
    view.navigate(&url).ok()?;
    let view = Rc::new(view);
    let height = Rc::new(Cell::new(80.));
    measure(view.clone(), height.clone(), cx);
    let frame = Rc::new(Frame { view, doc: doc_hash, height, painted: Cell::new(0), scrolled: Cell::new(0.), bounds: Cell::new(None) });
    // A changed document replaces the old view.
    if let Some(old) = FRAMES.with(|f| f.borrow_mut().insert(key.to_owned(), frame.clone())) {
        old.view.set_visible(false);
    }
    Some(frame)
}

pub fn render(key: &str, html: &str, window: &mut Window, cx: &mut App) -> AnyElement {
    let Some(frame) = frame_for(key, html, window, cx) else {
        return super::ui_block_view::fallback(html, cx);
    };
    let height = frame.height.get();
    let host = canvas(
        move |bounds, window, cx| {
            if SUPPRESSED.with(Cell::get) {
                return;
            }
            let clip = window.content_mask().bounds;
            let visible = bounds.intersect(&clip);
            frame.painted.set(GENERATION.with(Cell::get));
            if visible.size.height <= px(0.) || visible.size.width <= px(0.) {
                frame.view.set_visible(false);
                frame.bounds.set(None);
                return;
            }
            frame.view.set_frame(Rect {
                x: f64::from(visible.origin.x),
                y: f64::from(visible.origin.y),
                width: f64::from(visible.size.width),
                height: f64::from(visible.size.height),
            });
            frame.view.set_visible(true);
            frame.bounds.set(Some(visible));
            // Clipped at the top: scroll the page so the right part shows.
            let off = f32::from(visible.origin.y - bounds.origin.y).round();
            if off != frame.scrolled.get() {
                frame.scrolled.set(off);
                let f = frame.view.evaluate(&format!("window.scrollTo(0, {off}); return null;"));
                cx.foreground_executor().spawn(f).detach();
            }
        },
        |_, _, _, _| {},
    )
    .size_full();
    div().w_full().h(px(height)).child(host).into_any_element()
}
