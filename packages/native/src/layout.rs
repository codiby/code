//! Resizable panes, as the web UI sizes them:
//!
//! - the sessions sidebar (`TabBar.tsx`): a 4px handle on its right edge,
//!   160–480px, `tabBarVertWidth`; collapsed to the icon rail with the
//!   titlebar toggle (`claude-ui-tabs-collapsed`);
//! - the right panel (`FileExplorer.tsx` `useSidebarWidth`): a 4px handle on
//!   its left edge, 160–480px, `claude-ui-sidebar-width`;
//! - the chat | side pane split (`panels/SplitContainer.tsx`): a 6px handle,
//!   flex ratios `[1, 1.35]` by default, neither side under 6%, per session
//!   (`codiby-panels-ws:<session>`);
//! - the Explorer and Changes card grips (`useCardResize`): at least 80px, at
//!   most 85% / 80% of the window, `filesCardHeight` / `changesCardHeight`.
//!
//! The web keeps these in its own localStorage, which this app cannot read, so
//! they live in `~/.codiby/native-layout.json` under the same keys
//! (`CODIBY_LAYOUT_FILE` points elsewhere, for tests).
//!
//! A drag starts on the handle and from then on follows window-level mouse
//! listeners, with a full-window layer on top that holds the resize cursor and
//! keeps hover and selection away from whatever is under the pointer. Native
//! views (the browser's WKWebView) never see the drag: AppKit sends the
//! dragged and up events to the view that took the mouse down, and the
//! handles sit outside every native view's frame.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::*;
use serde_json::{Map, Value};

use crate::app::CodibyApp;
use crate::theme;

const SIDEBAR_ANIM_DURATION: Duration = Duration::from_millis(150);

/// Smooth ease-out cubic curve (`1 - (1 - t)^3`), matching Arc's snappy drawer glide.
pub(crate) fn ease_out_cubic(t: f32) -> f32 {
    let u = 1. - t.clamp(0., 1.);
    1. - u * u * u
}

pub(crate) const SIDEBAR_MIN: f32 = 160.;
pub(crate) const SIDEBAR_MAX: f32 = 480.;
pub(crate) const SIDEBAR_DEFAULT: f32 = 264.;
/// The collapsed sidebar: an icon rail.
pub(crate) const SIDEBAR_RAIL: f32 = 72.;
pub(crate) const PANEL_MIN: f32 = 160.;
pub(crate) const PANEL_MAX: f32 = 480.;
pub(crate) const PANEL_DEFAULT: f32 = 240.;
pub(crate) const CARD_MIN: f32 = 80.;
pub(crate) const CHANGES_DEFAULT: f32 = 280.;
/// What the Explorer grip seeds from when the body has not been measured.
const FILES_FALLBACK: f32 = 300.;
/// Chat | side flex ratios a new split opens with (`reconcileTabs`).
pub(crate) const SPLIT_DEFAULT: [f32; 2] = [1., 1.35];
/// The smallest share either side of a split can be dragged to.
const SPLIT_MIN_SHARE: f32 = 0.06;
/// Handle thicknesses: `w-1` on the sidebar and panel edges, `w-1.5` between panes.
pub(crate) const EDGE_HANDLE: f32 = 4.;

const K_SIDEBAR: &str = "tabBarVertWidth";
const K_COLLAPSED: &str = "claude-ui-tabs-collapsed";
const K_PANEL: &str = "claude-ui-sidebar-width";
const K_FILES: &str = "filesCardHeight";
const K_CHANGES: &str = "changesCardHeight";
const K_SPLIT: &str = "codiby-panels-ws:";
const K_DOCK_W: &str = "dockPanelWidth";
const K_DOCK_BOTTOM: &str = "dockBottomHeight";
const K_DOCK_BROWSER: &str = "dockBrowserHeight";
const K_DOCK_ROW: &str = "dockRowHeight";

/// The panel column: at least 300px, at most 75% of the session view.
pub(crate) const DOCK_MIN: f32 = 300.;
pub(crate) const DOCK_MAX_FRAC: f32 = 0.75;
pub(crate) const DOCK_DEFAULT: f32 = 460.;
/// A card stacked over another keeps at least this height.
pub(crate) const DOCK_CARD_MIN: f32 = 120.;
pub(crate) const DOCK_BOTTOM_DEFAULT: f32 = 260.;
pub(crate) const DOCK_ROW_DEFAULT: f32 = 300.;
pub(crate) const BROWSER_NET_H_DEFAULT: f32 = 260.;
pub(crate) const BROWSER_NET_H_MIN: f32 = 120.;
pub(crate) const BROWSER_NET_W_DEFAULT: f32 = 320.;
pub(crate) const BROWSER_NET_W_MIN: f32 = 200.;
pub(crate) const BROWSER_NET_W_MAX: f32 = 680.;
const K_BROWSER_NET_H: &str = "codiby:browser-net-h";
const K_BROWSER_NET_W: &str = "codiby:browser-net-w";

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Handle {
    Sidebar,
    /// The old explorer panel's edge: only snapshots drag it now.
    #[cfg_attr(not(feature = "snapshot"), allow(dead_code))]
    Panel,
    Split,
    FilesCard,
    ChangesCard,
    /// The gap between the chat column and the panel column.
    DockGap,
    /// The gap above the terminal card under the chat.
    DockBottom,
    /// The gap between the browser card and the terminal card.
    DockBrowser,
    /// The gap above the panel row in the "below" arrangement.
    DockRow,
    /// Top border of the browser's Chrome-style Network drawer (vertical resize).
    BrowserNetH,
    /// Left border of the browser's Network inspector pane (horizontal resize).
    BrowserNetW,
    /// Measured only: the session view's row of cards.
    DockArea,
    /// Measured only: the chat column.
    DockChatCol,
    /// Measured only: the panel column.
    DockPanelCol,
}

impl Handle {
    /// `ew-resize` on the sidebar, `col-resize` / `row-resize` elsewhere.
    pub(crate) fn cursor(self) -> CursorStyle {
        match self {
            Handle::Sidebar => CursorStyle::ResizeLeftRight,
            Handle::Panel | Handle::Split | Handle::DockGap | Handle::BrowserNetW => CursorStyle::ResizeColumn,
            Handle::FilesCard | Handle::ChangesCard | Handle::DockBottom | Handle::DockBrowser | Handle::DockRow | Handle::BrowserNetH => CursorStyle::ResizeRow,
            Handle::DockArea | Handle::DockChatCol | Handle::DockPanelCol => CursorStyle::Arrow,
        }
    }
}

pub(crate) struct Drag {
    pub handle: Handle,
    origin: Point<Pixels>,
    /// The width or height the drag started from.
    start: f32,
    /// Split ratios the drag started from, and the session they belong to.
    start_sizes: [f32; 2],
    split_key: Option<String>,
    /// Width of the split being dragged.
    span: f32,
}

pub(crate) struct Layout {
    pub sidebar_w: f32,
    pub sidebar_collapsed: bool,
    /// Animated sidebar openness in `0.0..=1.0` (`1.0` = open, `0.0` = collapsed).
    pub sidebar_anim: f32,
    sidebar_anim_from: f32,
    sidebar_anim_to: f32,
    sidebar_anim_start: Option<Instant>,
    /// Animated bottom-sheet openness in `0.0..=1.0` (Resources, Agents, Terminal).
    pub sheet_anim: f32,
    sheet_key: Option<&'static str>,
    sheet_anim_start: Option<Instant>,
    pub panel_w: f32,
    /// `None` until the Explorer grip is first dragged: the body fills the panel.
    pub files_h: Option<f32>,
    pub changes_h: f32,
    /// Width of the panel column.
    pub dock_w: f32,
    /// Height of the terminal card under the chat.
    pub dock_bottom_h: f32,
    /// Height of the browser card when a terminal card shares its column;
    /// `None` splits the column in half.
    pub dock_browser_h: Option<f32>,
    /// Height of the panel row in the "below" arrangement.
    pub dock_row_h: f32,
    /// Height of the embedded browser's Network DevTools drawer.
    pub browser_net_h: f32,
    /// Width of the Network drawer's right-hand request inspector.
    pub browser_net_w: f32,
    splits: HashMap<String, [f32; 2]>,
    pub drag: Option<Drag>,
    /// Bounds of the elements a drag seeds from, measured as they paint.
    pub measured: Rc<RefCell<HashMap<Handle, Bounds<Pixels>>>>,
    /// Where each handle was last painted.
    pub handles: Rc<RefCell<HashMap<Handle, Bounds<Pixels>>>>,
    path: Option<PathBuf>,
    /// The file as read, so keys this build does not know survive a save.
    raw: Map<String, Value>,
}

impl Default for Layout {
    fn default() -> Self {
        Self::from_map(Map::new(), None)
    }
}

fn layout_path() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("CODIBY_LAYOUT_FILE") {
        return Some(PathBuf::from(p));
    }
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join(".codiby").join("native-layout.json"))
}

fn num(map: &Map<String, Value>, key: &str) -> Option<f32> {
    let v = map.get(key)?;
    let n = v.as_f64().or_else(|| v.as_str()?.trim().parse().ok())? as f32;
    n.is_finite().then_some(n)
}

impl Layout {
    pub(crate) fn load() -> Self {
        let path = layout_path();
        let map = path
            .as_ref()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default();
        Self::from_map(map, path)
    }

    fn from_map(map: Map<String, Value>, path: Option<PathBuf>) -> Self {
        let splits = map
            .iter()
            .filter_map(|(k, v)| {
                let sid = k.strip_prefix(K_SPLIT)?;
                let a = v.get(0)?.as_f64()? as f32;
                let b = v.get(1)?.as_f64()? as f32;
                (a > 0. && b > 0.).then(|| (sid.to_owned(), [a, b]))
            })
            .collect();
        let sidebar_collapsed = matches!(map.get(K_COLLAPSED), Some(Value::Bool(true))) || map.get(K_COLLAPSED).and_then(Value::as_str) == Some("1");
        let sidebar_anim = if sidebar_collapsed { 0. } else { 1. };
        Self {
            sidebar_w: num(&map, K_SIDEBAR).map_or(SIDEBAR_DEFAULT, |n| n.clamp(SIDEBAR_MIN, SIDEBAR_MAX)),
            sidebar_collapsed,
            sidebar_anim,
            sidebar_anim_from: sidebar_anim,
            sidebar_anim_to: sidebar_anim,
            sidebar_anim_start: None,
            sheet_anim: 1.,
            sheet_key: None,
            sheet_anim_start: None,
            // `Number(...) || 240`, clamped when set.
            panel_w: num(&map, K_PANEL).filter(|n| *n != 0.).map_or(PANEL_DEFAULT, |n| n.clamp(PANEL_MIN, PANEL_MAX)),
            files_h: num(&map, K_FILES).filter(|n| *n >= CARD_MIN),
            changes_h: num(&map, K_CHANGES).filter(|n| *n >= CARD_MIN).unwrap_or(CHANGES_DEFAULT),
            dock_w: num(&map, K_DOCK_W).filter(|n| *n >= DOCK_MIN).unwrap_or(DOCK_DEFAULT),
            dock_bottom_h: num(&map, K_DOCK_BOTTOM).filter(|n| *n >= DOCK_CARD_MIN).unwrap_or(DOCK_BOTTOM_DEFAULT),
            dock_browser_h: num(&map, K_DOCK_BROWSER).filter(|n| *n >= DOCK_CARD_MIN),
            dock_row_h: num(&map, K_DOCK_ROW).filter(|n| *n >= DOCK_CARD_MIN).unwrap_or(DOCK_ROW_DEFAULT),
            browser_net_h: num(&map, K_BROWSER_NET_H).filter(|n| *n >= BROWSER_NET_H_MIN).unwrap_or(BROWSER_NET_H_DEFAULT),
            browser_net_w: num(&map, K_BROWSER_NET_W).map_or(BROWSER_NET_W_DEFAULT, |n| n.clamp(BROWSER_NET_W_MIN, BROWSER_NET_W_MAX)),
            splits,
            drag: None,
            measured: Default::default(),
            handles: Default::default(),
            path,
            raw: map,
        }
    }

    fn to_map(&self) -> Map<String, Value> {
        let mut map = self.raw.clone();
        map.retain(|k, _| !k.starts_with(K_SPLIT));
        map.insert(K_SIDEBAR.into(), Value::from(self.sidebar_w.round() as i64));
        map.insert(K_COLLAPSED.into(), Value::Bool(self.sidebar_collapsed));
        map.insert(K_PANEL.into(), Value::from(self.panel_w.round() as i64));
        match self.files_h {
            Some(h) => map.insert(K_FILES.into(), Value::from(h.round() as i64)),
            None => map.remove(K_FILES),
        };
        map.insert(K_CHANGES.into(), Value::from(self.changes_h.round() as i64));
        map.insert(K_DOCK_W.into(), Value::from(self.dock_w.round() as i64));
        map.insert(K_DOCK_BOTTOM.into(), Value::from(self.dock_bottom_h.round() as i64));
        match self.dock_browser_h {
            Some(h) => map.insert(K_DOCK_BROWSER.into(), Value::from(h.round() as i64)),
            None => map.remove(K_DOCK_BROWSER),
        };
        map.insert(K_DOCK_ROW.into(), Value::from(self.dock_row_h.round() as i64));
        map.insert(K_BROWSER_NET_H.into(), Value::from(self.browser_net_h.round() as i64));
        map.insert(K_BROWSER_NET_W.into(), Value::from(self.browser_net_w.round() as i64));
        let mut splits: Vec<_> = self.splits.iter().collect();
        splits.sort_by(|a, b| a.0.cmp(b.0));
        for (sid, [a, b]) in splits {
            let r = |x: f32| (f64::from(x) * 1000.).round() / 1000.;
            map.insert(format!("{K_SPLIT}{sid}"), serde_json::json!([r(*a), r(*b)]));
        }
        map
    }

    pub(crate) fn save(&mut self) {
        let map = self.to_map();
        self.raw = map.clone();
        let Some(path) = self.path.clone() else { return };
        let body = serde_json::to_string_pretty(&Value::Object(map)).unwrap_or_default();
        // Off the UI thread; the write is a few hundred bytes.
        std::thread::spawn(move || {
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let tmp = path.with_extension("json.tmp");
            if std::fs::write(&tmp, body).is_ok() {
                let _ = std::fs::rename(&tmp, &path);
            }
        });
    }

    /// A small value kept with the layout (the web keeps it in localStorage).
    pub(crate) fn stored(&self, key: &str) -> Option<String> {
        self.raw.get(key).and_then(Value::as_str).map(str::to_owned)
    }

    pub(crate) fn store(&mut self, key: &str, value: &str) {
        if self.stored(key).as_deref() == Some(value) {
            return;
        }
        self.raw.insert(key.to_owned(), Value::from(value));
        self.save();
    }

    /// Chat | side flex ratios for a session.
    pub(crate) fn split(&self, session_id: &str) -> [f32; 2] {
        self.splits.get(session_id).copied().unwrap_or(SPLIT_DEFAULT)
    }

    /// Advances the sidebar collapse/expand animation. Returns `true` while
    /// more frames are needed so the window requests the next display frame.
    pub(crate) fn tick_sidebar_anim(&mut self) -> bool {
        let Some(start) = self.sidebar_anim_start else {
            return false;
        };
        let t = (start.elapsed().as_secs_f32() / SIDEBAR_ANIM_DURATION.as_secs_f32()).clamp(0., 1.);
        let eased = ease_out_cubic(t);
        self.sidebar_anim = self.sidebar_anim_from + (self.sidebar_anim_to - self.sidebar_anim_from) * eased;
        if t >= 1. {
            self.sidebar_anim = self.sidebar_anim_to;
            self.sidebar_anim_start = None;
            false
        } else {
            true
        }
    }

    pub(crate) fn start_sidebar_anim(&mut self, collapsed: bool) {
        self.sidebar_collapsed = collapsed;
        self.sidebar_anim_from = self.sidebar_anim;
        self.sidebar_anim_to = if collapsed { 0. } else { 1. };
        self.sidebar_anim_start = Some(Instant::now());
    }

    pub(crate) fn set_sidebar_collapsed_immediate(&mut self, collapsed: bool) {
        self.sidebar_collapsed = collapsed;
        let v = if collapsed { 0. } else { 1. };
        self.sidebar_anim = v;
        self.sidebar_anim_from = v;
        self.sidebar_anim_to = v;
        self.sidebar_anim_start = None;
    }

    /// Advances the bottom-sheet slide-up animation (`180ms` cubic ease-out).
    pub(crate) fn tick_sheet_anim(&mut self, active_sheet: Option<&'static str>) -> bool {
        if active_sheet != self.sheet_key {
            self.sheet_key = active_sheet;
            if active_sheet.is_some() {
                self.sheet_anim = 0.05;
                self.sheet_anim_start = Some(Instant::now());
                return true;
            } else {
                self.sheet_anim = 0.;
                self.sheet_anim_start = None;
                return false;
            }
        }
        let Some(start) = self.sheet_anim_start else {
            return false;
        };
        let t = (start.elapsed().as_secs_f32() / 0.18).clamp(0., 1.);
        self.sheet_anim = ease_out_cubic(t);
        if t >= 1. {
            self.sheet_anim = 1.;
            self.sheet_anim_start = None;
            false
        } else {
            true
        }
    }

    pub(crate) fn dragging(&self, handle: Handle) -> bool {
        self.drag.as_ref().is_some_and(|d| d.handle == handle)
    }

    pub(crate) fn measured(&self, handle: Handle) -> Option<Bounds<Pixels>> {
        self.measured.borrow().get(&handle).copied()
    }
}

/// `start + dx`, kept in the sidebar's range.
pub(crate) fn sidebar_width(start: f32, dx: f32) -> f32 {
    (start + dx).clamp(SIDEBAR_MIN, SIDEBAR_MAX)
}

/// The panel is docked on the right with its handle on its left edge, so
/// dragging left grows it.
pub(crate) fn panel_width(start: f32, dx: f32) -> f32 {
    (start - dx).clamp(PANEL_MIN, PANEL_MAX)
}

/// `beginResize` in `SplitContainer.tsx`: moves `dx / span` of the total
/// ratio from one side to the other, neither side below 6%.
pub(crate) fn split_sizes(start: [f32; 2], dx: f32, span: f32) -> [f32; 2] {
    let total = start[0] + start[1];
    if span <= 0. || total <= 0. {
        return start;
    }
    let min = SPLIT_MIN_SHARE * total;
    let delta = dx / span * total;
    let (mut a, mut b) = (start[0] + delta, start[1] - delta);
    if a < min {
        b -= min - a;
        a = min;
    }
    if b < min {
        a -= min - b;
        b = min;
    }
    [a, b]
}

/// `useCardResize`: at least 80px, at most `max_frac` of the window.
/// The panel column dragged by `dx` (left grows it), in `300px..=75%` of the row.
pub(crate) fn dock_width(start: f32, dx: f32, span: f32) -> f32 {
    let max = if span > 0. { (span * DOCK_MAX_FRAC).max(DOCK_MIN) } else { f32::MAX };
    (start - dx).clamp(DOCK_MIN, max)
}

/// A card stacked with another in a column of `span`: both keep `DOCK_CARD_MIN`.
pub(crate) fn stacked_height(start: f32, grow: f32, span: f32) -> f32 {
    let max = if span > 0. { (span - DOCK_CARD_MIN - 4.).max(DOCK_CARD_MIN) } else { f32::MAX };
    (start + grow).clamp(DOCK_CARD_MIN, max)
}

pub(crate) fn card_height(start: f32, dy: f32, viewport_h: f32, max_frac: f32) -> f32 {
    (start + dy).min(viewport_h * max_frac).max(CARD_MIN)
}

impl CodibyApp {
    pub(crate) fn begin_drag(&mut self, handle: Handle, origin: Point<Pixels>, cx: &mut Context<Self>) {
        let l = &self.layout;
        let split_key = (handle == Handle::Split).then(|| self.active.clone()).flatten();
        let start_sizes = split_key.as_deref().map_or(SPLIT_DEFAULT, |sid| l.split(sid));
        let start = match handle {
            Handle::Sidebar => l.sidebar_w,
            Handle::Panel => l.panel_w,
            Handle::Split => 0.,
            // Seeds from the rendered height so the card does not jump.
            Handle::FilesCard => l.files_h.or_else(|| l.measured(handle).map(|b| f32::from(b.size.height))).unwrap_or(FILES_FALLBACK),
            Handle::ChangesCard => l.changes_h,
            Handle::DockGap => l.measured(Handle::DockPanelCol).map_or(l.dock_w, |b| f32::from(b.size.width)),
            Handle::DockBottom => l.dock_bottom_h,
            Handle::DockBrowser => l.dock_browser_h.or_else(|| l.measured(Handle::DockPanelCol).map(|b| (f32::from(b.size.height) - 4.) / 2.)).unwrap_or(300.),
            Handle::DockRow => l.dock_row_h,
            Handle::BrowserNetH => l.browser_net_h,
            Handle::BrowserNetW => l.browser_net_w,
            Handle::DockArea | Handle::DockChatCol | Handle::DockPanelCol => 0.,
        };
        let span = match handle {
            Handle::DockGap => l.measured(Handle::DockArea).map_or(0., |b| f32::from(b.size.width)),
            Handle::DockBottom => l.measured(Handle::DockChatCol).map_or(0., |b| f32::from(b.size.height)),
            Handle::DockBrowser => l.measured(Handle::DockPanelCol).map_or(0., |b| f32::from(b.size.height)),
            Handle::DockRow => l.measured(Handle::DockArea).map_or(0., |b| f32::from(b.size.height)),
            _ => l.measured(Handle::Split).map_or(0., |b| f32::from(b.size.width)),
        };
        self.layout.drag = Some(Drag { handle, origin, start, start_sizes, split_key, span });
        cx.notify();
    }

    pub(crate) fn drag_to(&mut self, pos: Point<Pixels>, window: &Window, cx: &mut Context<Self>) {
        let Some(d) = &self.layout.drag else { return };
        let dx = f32::from(pos.x - d.origin.x);
        let dy = f32::from(pos.y - d.origin.y);
        let vh = f32::from(window.viewport_size().height);
        let (handle, start, span) = (d.handle, d.start, d.span);
        match handle {
            Handle::Sidebar => self.layout.sidebar_w = sidebar_width(start, dx),
            Handle::Panel => self.layout.panel_w = panel_width(start, dx),
            Handle::Split => {
                if let Some(sid) = d.split_key.clone() {
                    let sizes = split_sizes(d.start_sizes, dx, d.span);
                    self.layout.splits.insert(sid, sizes);
                }
            }
            Handle::FilesCard => self.layout.files_h = Some(card_height(start, dy, vh, 0.85)),
            Handle::ChangesCard => self.layout.changes_h = card_height(start, dy, vh, 0.8),
            Handle::DockGap => {
                let signed = if self.dock.mode == crate::dock::PanelMode::Left { -dx } else { dx };
                self.layout.dock_w = dock_width(start, signed, span);
            }
            Handle::DockBottom => self.layout.dock_bottom_h = stacked_height(start, -dy, span),
            Handle::DockBrowser => self.layout.dock_browser_h = Some(stacked_height(start, dy, span)),
            Handle::DockRow => self.layout.dock_row_h = stacked_height(start, -dy, span),
            Handle::BrowserNetH => {
                let max_h = (vh * 0.78).max(BROWSER_NET_H_MIN);
                self.layout.browser_net_h = (start - dy).clamp(BROWSER_NET_H_MIN, max_h);
            }
            Handle::BrowserNetW => {
                let max_w = (f32::from(window.viewport_size().width) * 0.72).clamp(BROWSER_NET_W_MIN, BROWSER_NET_W_MAX);
                self.layout.browser_net_w = (start - dx).clamp(BROWSER_NET_W_MIN, max_w);
            }
            Handle::DockArea | Handle::DockChatCol | Handle::DockPanelCol => {}
        }
        cx.notify();
    }

    /// Double click on a card gap: back to the default size. Returns whether
    /// the handle has one.
    pub(crate) fn reset_size(&mut self, handle: Handle, cx: &mut Context<Self>) -> bool {
        match handle {
            Handle::DockGap => self.layout.dock_w = DOCK_DEFAULT,
            Handle::DockBottom => self.layout.dock_bottom_h = DOCK_BOTTOM_DEFAULT,
            Handle::DockBrowser => self.layout.dock_browser_h = None,
            Handle::DockRow => self.layout.dock_row_h = DOCK_ROW_DEFAULT,
            Handle::BrowserNetH => self.layout.browser_net_h = BROWSER_NET_H_DEFAULT,
            Handle::BrowserNetW => self.layout.browser_net_w = BROWSER_NET_W_DEFAULT,
            _ => return false,
        }
        self.layout.drag = None;
        self.layout.save();
        cx.notify();
        true
    }

    pub(crate) fn end_drag(&mut self, cx: &mut Context<Self>) {
        if self.layout.drag.take().is_some() {
            self.layout.save();
            cx.notify();
        }
    }

    pub(crate) fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        let next = !self.layout.sidebar_collapsed;
        self.layout.start_sidebar_anim(next);
        self.layout.save();
        cx.notify();
    }

    /// A handle: an invisible strip with the resize cursor that starts a drag.
    pub(crate) fn resize_handle(&self, handle: Handle, cx: &mut Context<Self>) -> Stateful<Div> {
        let handles = self.layout.handles.clone();
        div()
            .id(SharedString::from(format!("resize-{handle:?}")))
            .flex_none()
            .cursor(handle.cursor())
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    if ev.click_count == 2 && this.reset_size(handle, cx) {
                        return;
                    }
                    this.begin_drag(handle, ev.position, cx);
                }),
            )
            .child(
                canvas(move |bounds, _, _| { handles.borrow_mut().insert(handle, bounds); }, |_, _, _, _| {})
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full(),
            )
    }

    /// The sidebar's right-edge handle: indigo-400 at 40% on hover, 60% held.
    pub(crate) fn sidebar_handle(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let held = self.layout.dragging(Handle::Sidebar);
        let c = theme::rgb(0x7c86ff);
        self.resize_handle(Handle::Sidebar, cx)
            .absolute()
            .top_0()
            .right_0()
            .h_full()
            .w(px(EDGE_HANDLE))
            .when_held(held, theme::alpha(c, 0.6))
            .hover(move |s| s.bg(theme::alpha(c, 0.4)))
    }

    /// `ResizeGrip`: the 8px bar under a card body, its pill #7c5cff on hover.
    pub(crate) fn card_grip(&self, handle: Handle, cx: &mut Context<Self>) -> Stateful<Div> {
        let held = self.layout.dragging(handle);
        let accent = theme::rgb(0x7c5cff);
        let group: SharedString = format!("grip-{handle:?}").into();
        self.resize_handle(handle, cx)
            .group(group.clone())
            .h(px(8.))
            .border_t_1()
            .border_color(theme::rgb(0x1e1f24))
            .flex()
            .items_center()
            .justify_center()
            .hover(move |s| s.bg(theme::alpha(accent, 0.1)))
            .child(
                div()
                    .w(px(28.))
                    .h(px(3.))
                    .rounded_full()
                    .bg(if held { accent } else { theme::rgb(0x26272d) })
                    .group_hover(group, move |s| s.bg(accent)),
            )
    }

    /// Records an element's bounds for a drag to seed from. Place it as an
    /// absolutely positioned child filling the element.
    pub(crate) fn measure(&self, handle: Handle) -> impl IntoElement {
        let measured = self.layout.measured.clone();
        canvas(
            move |bounds, _, _| {
                measured.borrow_mut().insert(handle, bounds);
            },
            |_, _, _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }

    /// While a drag is on: a layer over the whole window that keeps the resize
    /// cursor and swallows hover and clicks, and window-level listeners that
    /// follow the pointer wherever it goes, and end the drag on release.
    pub(crate) fn render_drag_capture(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let handle = self.layout.drag.as_ref()?.handle;
        let this = cx.entity();
        let listeners = canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let on_move = this.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, window, cx| {
                    if !phase.bubble() {
                        return;
                    }
                    on_move.update(cx, |this, cx| {
                        if ev.pressed_button == Some(MouseButton::Left) {
                            this.drag_to(ev.position, window, cx);
                        } else {
                            // The release happened somewhere it was not reported.
                            this.end_drag(cx);
                        }
                    });
                });
                let on_up = this.clone();
                window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
                    if phase.bubble() && ev.button == MouseButton::Left {
                        on_up.update(cx, |this, cx| {
                            this.drag_to(ev.position, window, cx);
                            this.end_drag(cx);
                        });
                    }
                });
            },
        )
        .size_full();
        Some(
            div()
                .id("drag-capture")
                .absolute()
                .inset_0()
                .occlude()
                .cursor(handle.cursor())
                .child(listeners)
                .into_any_element(),
        )
    }
}

trait WhenHeld {
    fn when_held(self, held: bool, color: Rgba) -> Self;
}

impl WhenHeld for Stateful<Div> {
    fn when_held(self, held: bool, color: Rgba) -> Self {
        if held { self.bg(color) } else { self }
    }
}

/// Shows or hides macOS window traffic lights (`Close` / `Miniaturize` / `Zoom`)
/// when the sidebar collapses or expands. Only touches AppKit when visibility
/// actually changes so sidebar animations never trigger per-frame AppKit stalls.
#[cfg(target_os = "macos")]
pub(crate) fn sync_traffic_lights(window: &Window, hidden: bool) {
    use std::cell::Cell;
    use objc2_app_kit::{NSView, NSWindowButton};

    thread_local! {
        static LAST_STATE: Cell<Option<(usize, bool)>> = const { Cell::new(None) };
    }

    let Some(ns_view) = crate::browser::content_view(window) else { return };
    let key = (ns_view.as_ptr() as usize, hidden);
    if LAST_STATE.with(|c| c.get()) == Some(key) {
        return;
    }
    LAST_STATE.with(|c| c.set(Some(key)));

    // SAFETY: `content_view` returns the window's live NSView on the main thread.
    let view: &NSView = unsafe { ns_view.cast().as_ref() };
    let Some(ns_win) = view.window() else { return };
    for kind in [NSWindowButton::CloseButton, NSWindowButton::MiniaturizeButton, NSWindowButton::ZoomButton] {
        if let Some(btn) = ns_win.standardWindowButton(kind) {
            btn.setHidden(hidden);
            btn.setAlphaValue(if hidden { 0.0 } else { 1.0 });
        }
    }
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn sync_traffic_lights(_window: &Window, _hidden: bool) {}

#[cfg(test)]
mod tests {
    // Not a glob: GPUI's own `test` attribute would shadow the standard one.
    use super::{CARD_MIN, Layout, PANEL_MAX, PANEL_MIN, SIDEBAR_MAX, SIDEBAR_MIN, SPLIT_DEFAULT, card_height, panel_width, sidebar_width, split_sizes};
    use serde_json::Value;

    #[test]
    fn sidebar_width_is_clamped() {
        assert_eq!(sidebar_width(208., 40.), 248.);
        assert_eq!(sidebar_width(208., -100.), SIDEBAR_MIN);
        assert_eq!(sidebar_width(208., 1000.), SIDEBAR_MAX);
    }

    #[test]
    fn panel_grows_when_dragged_left() {
        assert_eq!(panel_width(240., -60.), 300.);
        assert_eq!(panel_width(240., 200.), PANEL_MIN);
        assert_eq!(panel_width(240., -400.), PANEL_MAX);
    }

    #[test]
    fn split_moves_ratio_and_keeps_minimum() {
        let [a, b] = split_sizes([1., 1.], 100., 1000.);
        assert!((a - 1.2).abs() < 1e-5 && (b - 0.8).abs() < 1e-5);
        let [a, b] = split_sizes([1., 1.], -5000., 1000.);
        assert!((a - 0.12).abs() < 1e-5 && (b - 1.88).abs() < 1e-5, "{a} {b}");
        let [a, b] = split_sizes([1., 1.], 5000., 1000.);
        assert!((b - 0.12).abs() < 1e-5 && (a - 1.88).abs() < 1e-5, "{a} {b}");
        assert_eq!(split_sizes([1., 1.35], 30., 0.), [1., 1.35]);
    }

    #[test]
    fn card_height_bounds() {
        assert_eq!(card_height(280., 20., 900., 0.8), 300.);
        assert_eq!(card_height(280., -500., 900., 0.8), CARD_MIN);
        assert_eq!(card_height(280., 900., 900., 0.8), 720.);
    }

    #[test]
    fn round_trips_through_the_file_keys() {
        let mut l = Layout::default();
        l.sidebar_w = 300.;
        l.sidebar_collapsed = true;
        l.panel_w = 320.;
        l.files_h = Some(150.);
        l.changes_h = 200.;
        l.splits.insert("s1".into(), [1., 2.]);
        let mut map = l.to_map();
        map.insert("other".into(), Value::from(1));
        assert_eq!(map["tabBarVertWidth"], 300);
        assert_eq!(map["claude-ui-sidebar-width"], 320);
        assert_eq!(map["codiby-panels-ws:s1"], serde_json::json!([1.0, 2.0]));
        let back = Layout::from_map(map, None);
        assert_eq!(back.sidebar_w, 300.);
        assert!(back.sidebar_collapsed);
        assert_eq!(back.panel_w, 320.);
        assert_eq!(back.files_h, Some(150.));
        assert_eq!(back.changes_h, 200.);
        assert_eq!(back.split("s1"), [1., 2.]);
        assert_eq!(back.split("s2"), SPLIT_DEFAULT);
        assert!(back.to_map().contains_key("other"));
    }

    #[test]
    fn out_of_range_values_are_clamped_on_load() {
        let map = serde_json::json!({"tabBarVertWidth": "9999", "claude-ui-sidebar-width": 10, "filesCardHeight": 20, "claude-ui-tabs-collapsed": "1"});
        let l = Layout::from_map(map.as_object().unwrap().clone(), None);
        assert_eq!(l.sidebar_w, SIDEBAR_MAX);
        assert_eq!(l.panel_w, PANEL_MIN);
        assert_eq!(l.files_h, None);
        assert!(l.sidebar_collapsed);
    }
}

/// Snapshot aid. `CODIBY_SNAPSHOT_DRAG=<handle>:<dx>,<dy>` (handle is
/// `sidebar`, `panel`, `split`, `files` or `changes`) drags that handle through
/// the window's own event dispatch: hover, press, ten moves, release.
/// `CODIBY_SNAPSHOT_DRAG_MID=<png>` saves the frame halfway through, with the
/// button still held. Every frame logs the handle's size.
/// `CODIBY_SNAPSHOT_DRAG_NATIVE=1` (macOS) sends the press, drags and release
/// as AppKit events through `NSWindow sendEvent:` instead, so the window's
/// own routing decides who gets them, and logs which view is under each point
/// (to show the pointer crossing the web view).
/// `CODIBY_SNAPSHOT_BROWSER=<url>` first opens a browser beside the active
/// chat, locally (nothing goes to the server), so the split has a web view.
#[cfg(feature = "snapshot")]
pub(crate) mod snapshot {
    use std::time::Duration;

    use gpui_kit::*;

    use super::Handle;
    use crate::app::CodibyApp;

    fn parse(spec: &str) -> Option<(Handle, f32, f32)> {
        let (name, delta) = spec.split_once(':')?;
        let handle = match name {
            "sidebar" => Handle::Sidebar,
            "panel" => Handle::Panel,
            "split" => Handle::Split,
            "files" => Handle::FilesCard,
            "changes" => Handle::ChangesCard,
            _ => return None,
        };
        let (dx, dy) = delta.split_once(',').unwrap_or((delta, "0"));
        Some((handle, dx.trim().parse().ok()?, dy.trim().parse().ok()?))
    }

    fn report(view: &Entity<CodibyApp>, label: &str, cx: &mut AsyncApp) {
        cx.update(|cx| {
            let l = &view.read(cx).layout;
            let split = view.read(cx).active.as_deref().map(|s| l.split(s));
            let term = view.read(cx).active_terminal().and_then(|(_, pid)| view.read(cx).live_terminal(&pid).map(|t| t.term.read(cx).size()));
            eprintln!(
                "drag {label}: sidebar={} collapsed={} panel={} split={split:?} terminal={term:?} files={:?} changes={} dragging={}",
                l.sidebar_w,
                l.sidebar_collapsed,
                l.panel_w,
                l.files_h,
                l.changes_h,
                l.drag.is_some(),
            );
        });
    }

    async fn dispatch(window: AnyWindowHandle, event: PlatformInput, cx: &mut AsyncApp) {
        let _ = cx.update_window(window, |_, window, cx| {
            window.dispatch_event(event, cx);
        });
        // Let the frame that follows paint, so the next event meets fresh listeners.
        let _ = cx.update_window(window, |_, window, cx| crate::snapshot_frame(window, cx).map(|_| ()));
        cx.background_executor().timer(Duration::from_millis(30)).await;
    }

    pub(crate) async fn run(view: Entity<CodibyApp>, window: AnyWindowHandle, cx: &mut AsyncApp) {
        #[cfg(target_os = "macos")]
        if let Ok(url) = std::env::var("CODIBY_SNAPSHOT_BROWSER") {
            cx.update(|cx| {
                view.update(cx, |v, cx| {
                    let Some(sid) = v.active.clone() else { return };
                    let frame = serde_json::json!({"sessionId": sid, "name": "preview", "url": url});
                    v.on_browser_frame("open_browser", &frame, cx);
                    cx.notify();
                })
            });
            cx.background_executor().timer(Duration::from_millis(1500)).await;
        }
        let Some((handle, dx, dy)) = std::env::var("CODIBY_SNAPSHOT_DRAG").ok().as_deref().and_then(parse) else { return };
        if handle == Handle::ChangesCard {
            cx.update(|cx| view.update(cx, |v, cx| {
                v.right.tab = crate::right_panel::Card::Changes;
                cx.notify();
            }));
        }
        let _ = cx.update_window(window, |_, window, cx| crate::snapshot_frame(window, cx).map(|_| ()));
        let Some(bounds) = cx.update(|cx| view.read(cx).layout.handles.borrow().get(&handle).copied()) else {
            eprintln!("drag: no {handle:?} handle on screen");
            return;
        };
        let start = bounds.center();
        eprintln!("drag: {handle:?} handle at {bounds:?}");
        report(&view, "before", cx);
        #[cfg(target_os = "macos")]
        if std::env::var("CODIBY_SNAPSHOT_DRAG_NATIVE").is_ok() {
            let Ok(Some(ns_view)) = cx.update_window(window, |_, window, _| crate::browser::content_view(window)) else { return };
            use objc2_app_kit::NSEventType;
            let steps = 10;
            let mut pos = start;
            for i in 0..=steps + 1 {
                let kind = match i {
                    0 => NSEventType::LeftMouseDown,
                    i if i > steps => NSEventType::LeftMouseUp,
                    i => {
                        let f = i as f32 / steps as f32;
                        pos = point(start.x + px(dx * f), start.y + px(dy * f));
                        NSEventType::LeftMouseDragged
                    }
                };
                // SAFETY: the content view outlives this run, and no GPUI borrow
                // is held while AppKit calls back into the window.
                unsafe { appkit::send(ns_view, kind, pos) };
                let _ = cx.update_window(window, |_, window, cx| crate::snapshot_frame(window, cx).map(|_| ()));
                cx.background_executor().timer(Duration::from_millis(30)).await;
                if i == steps / 2 {
                    report(&view, "mid", cx);
                }
            }
            report(&view, "after", cx);
            cx.background_executor().timer(Duration::from_millis(300)).await;
            return;
        }
        let modifiers = Modifiers::default();
        dispatch(window, PlatformInput::MouseMove(MouseMoveEvent { position: start, pressed_button: None, modifiers }), cx).await;
        dispatch(
            window,
            PlatformInput::MouseDown(MouseDownEvent { button: MouseButton::Left, position: start, modifiers, click_count: 1, first_mouse: false }),
            cx,
        )
        .await;
        let steps = 10;
        let mut pos = start;
        for i in 1..=steps {
            let f = i as f32 / steps as f32;
            pos = point(start.x + px(dx * f), start.y + px(dy * f));
            dispatch(window, PlatformInput::MouseMove(MouseMoveEvent { position: pos, pressed_button: Some(MouseButton::Left), modifiers }), cx).await;
            if i == steps / 2 {
                report(&view, "mid", cx);
                if let Ok(path) = std::env::var("CODIBY_SNAPSHOT_DRAG_MID") {
                    if let Ok(Ok(img)) = cx.update_window(window, |_, window, cx| crate::snapshot_frame(window, cx)) {
                        let _ = img.save(&path);
                        eprintln!("drag: wrote {path}");
                    }
                }
            }
        }
        dispatch(window, PlatformInput::MouseUp(MouseUpEvent { button: MouseButton::Left, position: pos, modifiers, click_count: 1 }), cx).await;
        report(&view, "after", cx);
        // The save runs on its own thread.
        cx.background_executor().timer(Duration::from_millis(300)).await;
    }

    #[cfg(target_os = "macos")]
    mod appkit {
        use std::ffi::c_void;
        use std::ptr::NonNull;

        use gpui_kit::{Pixels, Point};
        use objc2_app_kit::{NSEvent, NSEventModifierFlags, NSEventType, NSView};
        use objc2_core_foundation::CGPoint;
        use objc2_foundation::NSProcessInfo;

        /// GPUI's top-left window point → AppKit's window coordinates.
        fn window_point(view: &NSView, p: Point<Pixels>) -> CGPoint {
            let (x, y) = (f64::from(f32::from(p.x)), f64::from(f32::from(p.y)));
            let local = if view.isFlipped() { CGPoint::new(x, y) } else { CGPoint::new(x, view.bounds().size.height - y) };
            view.convertPoint_toView(local, None)
        }

        pub(super) unsafe fn send(ns_view: NonNull<c_void>, kind: NSEventType, p: Point<Pixels>) {
            let view: &NSView = unsafe { ns_view.cast().as_ref() };
            let Some(window) = view.window() else { return };
            let loc = window_point(view, p);
            let pressure = if kind == NSEventType::LeftMouseUp { 0. } else { 1. };
            let ev = NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                kind,
                loc,
                NSEventModifierFlags::empty(),
                NSProcessInfo::processInfo().systemUptime(),
                window.windowNumber(),
                None,
                0,
                1,
                pressure,
            );
            // The deepest view under the point, as a click there would find it.
            let under = unsafe { view.superview() }
                .and_then(|sup| sup.hitTest(sup.convertPoint_fromView(loc, None)))
                .map(|v| v.class().name().to_string_lossy().into_owned())
                .unwrap_or_default();
            eprintln!("drag native {kind:?} at {:?} over {under}", (f32::from(p.x), f32::from(p.y)));
            if let Some(ev) = ev {
                window.sendEvent(&ev);
            }
        }
    }
}
