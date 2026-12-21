//! The session view as cards: the chat card on the left (with an optional
//! terminal card under it), the panel column on the right (file preview,
//! browser / mockup, terminals), the gaps between them that resize, the
//! arrangement menu, the side rail at the window's right edge with its
//! Explorer / Search / Changes drawer, and the "Add to panel" spotlight.

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Instant;

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};

use crate::app::CodibyApp;
use crate::dock_panes::{DockPane, DropEdge, PaneNode, PaneTab, SessionPanes, SplitAxis};
use crate::layout::{Handle, ease_out_cubic};
use crate::model::NavView;
use crate::right_panel::Card;
use crate::terminal::TermInfo;
use crate::theme;
use crate::ui::{self, CARD_BAR_H, CARD_EDGE, CARD_GAP, card, icon};

/// Width of the side rail.
pub(crate) const RAIL_W: f32 = 44.;
/// Width of the Explorer / Search / Changes drawer card.
pub(crate) const DRAWER_W: f32 = 320.;
const DRAWER_ANIM_SECS: f32 = 0.18;
const K_MODE: &str = "dockMode";
const K_RECENTS: &str = "dockRecents";
const K_PANEL_ORDER: &str = "dockPanelOrder";
const K_BELOW_ORDER: &str = "dockBelowOrder";
const K_PREVIEW_SLOT: &str = "dockPreviewSlot";
const K_TOOLS_SLOT: &str = "dockToolsSlot";
const MAX_RECENTS: usize = 6;

/// Where the panel column sits.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum PanelMode {
    Left,
    #[default]
    Right,
    Below,
    Max,
    Hidden,
}

impl PanelMode {
    fn key(self) -> &'static str {
        match self {
            PanelMode::Left => "left",
            PanelMode::Right => "right",
            PanelMode::Below => "below",
            PanelMode::Max => "max",
            PanelMode::Hidden => "hidden",
        }
    }

    fn from_key(k: &str) -> Self {
        match k {
            "left" => PanelMode::Left,
            "below" => PanelMode::Below,
            "max" => PanelMode::Max,
            "hidden" => PanelMode::Hidden,
            _ => PanelMode::Right,
        }
    }
}

/// Every movable card kind in the session workspace.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum CardKind {
    Preview,
    Browser,
    Terminal,
    Tools,
}

impl CardKind {
    pub(crate) const ALL: [CardKind; 4] = [CardKind::Preview, CardKind::Browser, CardKind::Terminal, CardKind::Tools];

    fn key(self) -> &'static str {
        match self {
            CardKind::Preview => "preview",
            CardKind::Browser => "browser",
            CardKind::Terminal => "terminal",
            CardKind::Tools => "tools",
        }
    }

    fn from_key(k: &str) -> Option<Self> {
        match k {
            "preview" => Some(CardKind::Preview),
            "browser" => Some(CardKind::Browser),
            "terminal" => Some(CardKind::Terminal),
            "tools" => Some(CardKind::Tools),
            _ => None,
        }
    }
}

fn default_card_order() -> Vec<CardKind> {
    CardKind::ALL.to_vec()
}

fn encode_card_order(order: &[CardKind]) -> String {
    order.iter().map(|k| k.key()).collect::<Vec<_>>().join(",")
}

fn decode_card_order(raw: &str) -> Vec<CardKind> {
    let mut out = Vec::new();
    for part in raw.split(',').map(str::trim) {
        if let Some(k) = CardKind::from_key(part) {
            if !out.contains(&k) {
                out.push(k);
            }
        }
    }
    for k in CardKind::ALL {
        if !out.contains(&k) {
            out.push(k);
        }
    }
    out
}

/// Pure helper: places `moving` before or after `target` inside `order` (or at the end if `target` is `None`).
pub(crate) fn reorder_card_list(order: &mut Vec<CardKind>, moving: CardKind, target: Option<(CardKind, bool)>) {
    if order.is_empty() {
        *order = default_card_order();
    }
    if let Some((t, _)) = target {
        if t == moving {
            return;
        }
    }
    order.retain(|&k| k != moving);
    let idx = match target {
        Some((t, after)) => order
            .iter()
            .position(|&k| k == t)
            .map(|i| if after { i + 1 } else { i })
            .unwrap_or(order.len()),
        None => order.len(),
    };
    order.insert(idx.min(order.len()), moving);
}

/// The drawer's tabs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Tool {
    Explorer,
    Search,
    Changes,
}

/// Which slot a card lives in.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub(crate) enum Slot {
    /// The panel column (left or right of the chat, or below/maximized by mode).
    #[default]
    Panel,
    /// The row directly under the chat.
    Below,
}

/// A terminal tab being dragged.
#[derive(Clone)]
pub(crate) struct TermDrag {
    pub sid: String,
    pub pid: String,
    pub label: String,
}

/// A browser or mockup tab being dragged.
#[derive(Clone)]
pub(crate) struct BrowserDrag {
    pub sid: String,
    pub name: String,
    pub label: String,
}

/// A whole card being dragged from its header bar.
#[derive(Clone)]
pub(crate) struct CardDrag {
    pub sid: String,
    pub kind: CardKind,
    pub from: Option<Slot>,
    pub label: String,
    pub dot: Rgba,
}

/// A single tab dragged from any unified dock pane (terminal, browser/mockup, preview, or tools).
#[derive(Clone)]
pub(crate) struct PaneTabDrag {
    pub sid: String,
    pub tab: PaneTab,
    pub label: String,
    pub dot: Rgba,
}

/// An entire dock pane dragged from its header bar (moves/splits/merges all its tabs together).
#[derive(Clone)]
pub(crate) struct PaneCardDrag {
    pub sid: String,
    pub pane_id: u64,
    pub label: String,
    pub dot: Rgba,
}

/// What kind of tab or card is being dragged, so the drop zones can show.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum DragKind {
    #[default]
    None,
    Term,
    Browser,
    Card(CardKind),
    /// `(from_pane_id, from_pane_tab_count)` for a single dragged tab.
    PaneTab(u64, usize),
    /// `from_pane_id` for a dragged pane header.
    PaneCard(u64),
}

/// The pill under the cursor while a tab is dragged; `dot` is its kind's colour.
pub(crate) struct DragGhost {
    pub label: String,
    pub dot: Rgba,
}

impl Render for DragGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .h(px(28.))
            .px(px(10.))
            .rounded(px(8.))
            .bg(theme::card_surface_2())
            .border_1()
            .border_color(theme::amber_edge())
            .shadow_md()
            .flex()
            .items_center()
            .gap(px(7.))
            .text_size(px(12.))
            .text_color(theme::ink())
            .child(div().size(px(6.)).rounded_full().bg(self.dot))
            .child(self.label.clone())
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(crate) enum Recent {
    Url(String),
    Cmd(String),
}

/// One row of the spotlight.
#[derive(Clone)]
enum Choice {
    OpenUrl(String),
    RunCmd(String),
    Terminal,
    Browser,
    Recent(Recent),
}

pub(crate) struct Spotlight {
    pub input: Entity<InputState>,
    pub sel: usize,
}

#[derive(Default)]
pub(crate) struct Dock {
    pub mode: PanelMode,
    /// Last non-hidden arrangement, restored when unhiding the panel via ⌘J or opening a tool.
    last_visible_mode: PanelMode,
    loaded: bool,
    /// procIds that live in the card under the chat.
    pub bottom_terms: HashSet<String>,
    /// session → the terminal the card under the chat shows.
    pub bottom_active: HashMap<String, String>,
    /// Sessions whose next new terminal goes under the chat (its `+` was used).
    pub spawn_below: HashSet<String>,
    /// Sessions whose next new terminal goes directly into a specific dock pane (`+` or `⌘T`).
    pub spawn_pane: HashMap<String, u64>,
    /// Per-session recursive split-pane trees (`Panel` and `Below` slots).
    pub panes: HashMap<String, SessionPanes>,
    next_pane_id: u64,
    /// The drawer tab asked for; `None` while closed or closing.
    pub tool: Option<Tool>,
    /// The tab shown while the drawer animates closed.
    shown_tool: Option<Tool>,
    /// Drawer openness, `0.0..=1.0`.
    pub tool_anim: f32,
    anim_from: f32,
    anim_to: f32,
    anim_start: Option<Instant>,
    pub menu_open: bool,
    pub spotlight: Option<Spotlight>,
    recents: Vec<Recent>,
    /// Browser tabs (`<sid>\0<name>`) that live in the card under the chat.
    pub browser_below: HashSet<String>,
    /// session → the browser tab the card under the chat shows.
    pub browser_below_active: HashMap<String, String>,
    /// Set when a tab or card starts dragging; cleared once no drag is on.
    pub drag_kind: Rc<Cell<DragKind>>,
    /// Card display order inside `Slot::Panel`.
    pub panel_order: Vec<CardKind>,
    /// Card display order inside `Slot::Below`.
    pub below_order: Vec<CardKind>,
    /// Which slot hosts the file/markdown preview card.
    pub preview_slot: Slot,
    /// `None` = classic right-edge slide-out drawer; `Some(slot)` = docked as a card in `slot`.
    pub tools_slot: Option<Slot>,
}

impl Dock {
    /// Advances the drawer animation. True while more frames are needed.
    pub(crate) fn tick(&mut self) -> bool {
        let Some(start) = self.anim_start else { return false };
        let t = (start.elapsed().as_secs_f32() / DRAWER_ANIM_SECS).clamp(0., 1.);
        self.tool_anim = self.anim_from + (self.anim_to - self.anim_from) * ease_out_cubic(t);
        if t >= 1. {
            self.tool_anim = self.anim_to;
            self.anim_start = None;
            if self.anim_to == 0. {
                self.shown_tool = None;
            }
            false
        } else {
            true
        }
    }

    fn animate_to(&mut self, to: f32) {
        self.anim_from = self.tool_anim;
        self.anim_to = to;
        self.anim_start = Some(Instant::now());
    }
}

fn browser_key(sid: &str, name: &str) -> String {
    format!("{sid}\0{name}")
}

fn looks_like_url(q: &str) -> bool {
    let q = q.trim();
    if q.is_empty() || q.contains(char::is_whitespace) {
        return false;
    }
    if q.contains("://") || q.starts_with("localhost") || q.starts_with("127.0.0.1") || q.starts_with("about:") {
        return true;
    }
    // `host.tld` or `host.tld/path`: a dot in the host, and a letter after its last dot.
    let host = q.split('/').next().unwrap_or("");
    let host = host.split(':').next().unwrap_or("");
    match host.rsplit_once('.') {
        Some((name, tld)) => !name.is_empty() && tld.len() >= 2 && tld.chars().all(|c| c.is_ascii_alphabetic()),
        None => false,
    }
}

fn choices(query: &str, recents: &[Recent]) -> Vec<Choice> {
    let q = query.trim();
    let mut out = Vec::new();
    if !q.is_empty() {
        out.push(if looks_like_url(q) { Choice::OpenUrl(q.to_owned()) } else { Choice::RunCmd(q.to_owned()) });
    }
    out.push(Choice::Terminal);
    out.push(Choice::Browser);
    let ql = q.to_lowercase();
    for r in recents {
        let text = match r {
            Recent::Url(u) | Recent::Cmd(u) => u,
        };
        if ql.is_empty() || text.to_lowercase().contains(&ql) {
            out.push(Choice::Recent(r.clone()));
        }
    }
    out
}

impl CodibyApp {
    /// Reads the stored arrangement once the layout file is in.
    pub(crate) fn sync_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.dock.loaded {
            self.dock.loaded = true;
            self.dock.mode = self.layout.stored(K_MODE).map(|k| PanelMode::from_key(&k)).unwrap_or_default();
            if self.dock.mode != PanelMode::Hidden {
                self.dock.last_visible_mode = self.dock.mode;
            }
            self.dock.panel_order = self
                .layout
                .stored(K_PANEL_ORDER)
                .map(|s| decode_card_order(&s))
                .unwrap_or_else(default_card_order);
            self.dock.below_order = self
                .layout
                .stored(K_BELOW_ORDER)
                .map(|s| decode_card_order(&s))
                .unwrap_or_else(default_card_order);
            self.dock.preview_slot = match self.layout.stored(K_PREVIEW_SLOT).as_deref() {
                Some("below") => Slot::Below,
                _ => Slot::Panel,
            };
            self.dock.tools_slot = match self.layout.stored(K_TOOLS_SLOT).as_deref() {
                Some("panel") => Some(Slot::Panel),
                Some("below") => Some(Slot::Below),
                _ => None,
            };
            self.dock.recents = self
                .layout
                .stored(K_RECENTS)
                .and_then(|s| serde_json::from_str::<Vec<Value>>(&s).ok())
                .unwrap_or_default()
                .iter()
                .filter_map(|v| {
                    let text = v.get("v")?.as_str()?.to_owned();
                    match v.get("k")?.as_str()? {
                        "url" => Some(Recent::Url(text)),
                        "cmd" => Some(Recent::Cmd(text)),
                        _ => None,
                    }
                })
                .collect();
        }
        // A drag that ended (dropped or cancelled) takes the drop zones away.
        if self.dock.drag_kind.get() != DragKind::None && !cx.has_active_drag() {
            self.dock.drag_kind.set(DragKind::None);
        }
        let _ = window;
        self.dock.tick()
    }

    pub(crate) fn drag_active(&self, cx: &App) -> DragKind {
        if cx.has_active_drag() { self.dock.drag_kind.get() } else { DragKind::None }
    }

    pub(crate) fn set_panel_mode(&mut self, mode: PanelMode, cx: &mut Context<Self>) {
        if mode != PanelMode::Hidden {
            self.dock.last_visible_mode = mode;
        }
        self.dock.mode = mode;
        self.dock.menu_open = false;
        self.layout.store(K_MODE, mode.key());
        cx.notify();
    }

    /// Restores the panel from `PanelMode::Hidden` back to its last visible arrangement.
    pub(crate) fn reveal_panel(&mut self, cx: &mut Context<Self>) {
        if self.dock.mode == PanelMode::Hidden {
            let target = match self.dock.last_visible_mode {
                PanelMode::Hidden => PanelMode::Right,
                other => other,
            };
            self.set_panel_mode(target, cx);
        }
    }

    /// True when the active session currently has a docked browser/mockup in the panel slot.
    fn has_panel_browser(&self, sid: &str) -> bool {
        #[cfg(target_os = "macos")]
        {
            self.session_has_docked_browser(sid) && self.browser_slot_active(sid, Slot::Panel).is_some()
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = sid;
            false
        }
    }

    /// True when the panel column has at least one card to display for `sid`.
    pub(crate) fn has_panel_cards(&self, sid: &str) -> bool {
        (self.right.preview.is_some() && self.dock.preview_slot == Slot::Panel)
            || self.has_panel_browser(sid)
            || (self.terminals.open.contains(sid) && !self.slot_terms(sid, Slot::Panel).is_empty())
            || (self.dock.tools_slot == Some(Slot::Panel) && self.dock.tool.is_some())
            || (self.notebooks.open.contains(sid) && self.notebooks.slot.unwrap_or(Slot::Panel) == Slot::Panel)
    }

    /// Hides the panel from the arrangement menu using the same toggle semantics as `⌘J`:
    /// if only terminals are in the panel, toggles terminals closed without getting stuck in
    /// `PanelMode::Hidden`; if a browser/mockup/preview/tools is also in the panel, hides the panel
    /// while letting `⌘J` restore it cleanly.
    pub(crate) fn hide_panel_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dock.menu_open = false;
        let only_terminal = self.active.as_deref().is_some_and(|sid| {
            !(self.right.preview.is_some() && self.dock.preview_slot == Slot::Panel)
                && !self.has_panel_browser(sid)
                && !(self.dock.tools_slot == Some(Slot::Panel) && self.dock.tool.is_some())
                && !self.notebooks.open.contains(sid)
                && self.terminals.open.contains(sid)
        });
        if only_terminal {
            self.toggle_terminals(window, cx);
        } else {
            self.set_panel_mode(PanelMode::Hidden, cx);
            self.composer.update(cx, |s, cx| s.focus(window, cx));
        }
    }

    /// Formatted shortcut label for `"toggle-terminals"` (default `⌘J`).
    fn hide_shortcut_label(&self) -> Option<String> {
        let chord = match self.overlays.settings.keybindings.as_ref().and_then(|m| m.get("toggle-terminals")) {
            Some(Some(c)) => Some(c.as_str()),
            Some(None) => None,
            None => Some("mod+j"),
        };
        chord.map(crate::overlays::settings::chord_label)
    }

    // ── Terminal slots ─────────────────────────────────────────────────────

    pub(crate) fn slot_of(&self, pid: &str) -> Slot {
        if self.dock.bottom_terms.contains(pid) { Slot::Below } else { Slot::Panel }
    }

    pub(crate) fn slot_terms(&self, sid: &str, slot: Slot) -> Vec<TermInfo> {
        self.terminals.lists.get(sid).map(|l| l.iter().filter(|t| self.slot_of(&t.proc_id) == slot).cloned().collect()).unwrap_or_default()
    }

    /// The terminal a card shows: the one last picked in it, else its first.
    pub(crate) fn slot_active(&self, sid: &str, slot: Slot) -> Option<String> {
        let terms = self.slot_terms(sid, slot);
        let picked = match slot {
            Slot::Panel => self.terminals.active.get(sid),
            Slot::Below => self.dock.bottom_active.get(sid),
        };
        picked
            .filter(|p| terms.iter().any(|t| &t.proc_id == *p))
            .cloned()
            .or_else(|| terms.first().map(|t| t.proc_id.clone()))
    }

    pub(crate) fn activate_term(&mut self, sid: &str, pid: &str, slot: Slot, cx: &mut Context<Self>) {
        match slot {
            Slot::Panel => self.show_terminal(sid, pid, cx),
            Slot::Below => {
                self.dock.bottom_active.insert(sid.to_owned(), pid.to_owned());
                self.ensure_live(sid, pid, cx);
                cx.notify();
            }
        }
    }

    /// Moves a terminal to `to`, before `before` (or last), and shows it there.
    pub(crate) fn move_term(&mut self, sid: &str, pid: &str, to: Slot, before: Option<&str>, cx: &mut Context<Self>) {
        if let Some(list) = self.terminals.lists.get_mut(sid) {
            if let Some(i) = list.iter().position(|t| t.proc_id == pid) {
                let t = list.remove(i);
                let at = before.and_then(|b| list.iter().position(|t| t.proc_id == b)).unwrap_or(list.len());
                list.insert(at, t);
            }
        }
        match to {
            Slot::Below => {
                self.dock.bottom_terms.insert(pid.to_owned());
                // Moving the last terminal out of the panel closes the empty panel card.
                if self.slot_terms(sid, Slot::Panel).is_empty() {
                    self.terminals.open.remove(sid);
                    self.terminals.active.remove(sid);
                }
            }
            Slot::Panel => {
                self.dock.bottom_terms.remove(pid);
                self.terminals.open.insert(sid.to_owned());
                self.reveal_panel(cx);
            }
        }
        self.activate_term(sid, pid, to, cx);
        cx.notify();
    }

    // ── Browser slots ──────────────────────────────────────────────────────

    pub(crate) fn browser_slot(&self, sid: &str, name: &str) -> Slot {
        if self.dock.browser_below.contains(&browser_key(sid, name)) { Slot::Below } else { Slot::Panel }
    }

    /// The session's browser tabs in `slot`, in order.
    #[cfg(target_os = "macos")]
    pub(crate) fn browser_slot_names(&self, sid: &str, slot: Slot) -> Vec<String> {
        self.browsers.tabs_for(sid).filter(|t| self.browser_slot(sid, &t.name) == slot).map(|t| t.name.clone()).collect()
    }

    /// The tab a browser card shows: the one last picked in it, else its first.
    #[cfg(target_os = "macos")]
    pub(crate) fn browser_slot_active(&self, sid: &str, slot: Slot) -> Option<String> {
        let names = self.browser_slot_names(sid, slot);
        let picked = match slot {
            Slot::Panel => self.browsers.active.get(sid),
            Slot::Below => self.dock.browser_below_active.get(sid),
        };
        picked.filter(|p| names.contains(p)).cloned().or_else(|| names.first().cloned())
    }

    #[cfg(target_os = "macos")]
    pub(crate) fn activate_browser_tab(&mut self, sid: &str, name: &str, slot: Slot, cx: &mut Context<Self>) {
        match slot {
            Slot::Panel => self.browsers.active.insert(sid.to_owned(), name.to_owned()),
            Slot::Below => self.dock.browser_below_active.insert(sid.to_owned(), name.to_owned()),
        };
        cx.notify();
    }

    /// Moves a browser tab to `to`, before `before` (or last), and shows it there.
    #[cfg(target_os = "macos")]
    pub(crate) fn move_browser_tab(&mut self, sid: &str, name: &str, to: Slot, before: Option<&str>, cx: &mut Context<Self>) {
        if let Some(i) = self.browsers.find(sid, name) {
            let tab = self.browsers.tabs.remove(i);
            let at = before
                .and_then(|b| self.browsers.find(sid, b))
                .or_else(|| self.browsers.tabs.iter().rposition(|t| t.session_id == sid).map(|i| i + 1))
                .unwrap_or(self.browsers.tabs.len());
            self.browsers.tabs.insert(at, tab);
        }
        let key = browser_key(sid, name);
        match to {
            Slot::Below => {
                self.dock.browser_below.insert(key);
            }
            Slot::Panel => {
                self.dock.browser_below.remove(&key);
                self.reveal_panel(cx);
            }
        }
        self.activate_browser_tab(sid, name, to, cx);
    }

    // ── Free card placement & ordering ─────────────────────────────────────

    fn persist_card_layout(&mut self) {
        self.layout.store(K_PANEL_ORDER, &encode_card_order(&self.dock.panel_order));
        self.layout.store(K_BELOW_ORDER, &encode_card_order(&self.dock.below_order));
        self.layout.store(K_PREVIEW_SLOT, match self.dock.preview_slot { Slot::Panel => "panel", Slot::Below => "below" });
        self.layout.store(K_TOOLS_SLOT, match self.dock.tools_slot {
            None => "drawer",
            Some(Slot::Panel) => "panel",
            Some(Slot::Below) => "below",
        });
    }

    pub(crate) fn set_tools_slot(&mut self, slot: Option<Slot>, cx: &mut Context<Self>) {
        self.dock.tools_slot = slot;
        if slot.is_some() {
            // Leaving the side-rail slide-out drawer collapses its animation cleanly.
            self.dock.tool_anim = 0.;
            self.dock.anim_start = None;
            self.dock.shown_tool = None;
            if self.dock.tool.is_none() {
                self.dock.tool = Some(Tool::Explorer);
            }
            if slot == Some(Slot::Panel) {
                self.reveal_panel(cx);
            }
        } else if let Some(t) = self.dock.tool {
            self.dock.shown_tool = Some(t);
            self.dock.animate_to(1.);
        }
        self.persist_card_layout();
        cx.notify();
    }

    /// Moves a whole card (`Preview`, `Browser`, `Terminal`, or `Tools`) into `to_slot`
    /// and orders it before/after `relative` (or at the end if `None`).
    pub(crate) fn move_card(
        &mut self,
        sid: &str,
        kind: CardKind,
        from: Option<Slot>,
        to_slot: Slot,
        relative: Option<(CardKind, bool)>,
        cx: &mut Context<Self>,
    ) {
        match kind {
            CardKind::Preview => {
                self.dock.preview_slot = to_slot;
            }
            CardKind::Tools => {
                self.dock.tools_slot = Some(to_slot);
                self.dock.tool_anim = 0.;
                self.dock.anim_start = None;
                self.dock.shown_tool = None;
            }
            CardKind::Terminal => {
                if from != Some(to_slot) {
                    let src = from.unwrap_or(match to_slot { Slot::Panel => Slot::Below, Slot::Below => Slot::Panel });
                    let pids: Vec<String> = self.slot_terms(sid, src).into_iter().map(|t| t.proc_id).collect();
                    for pid in &pids {
                        match to_slot {
                            Slot::Below => {
                                self.dock.bottom_terms.insert(pid.clone());
                            }
                            Slot::Panel => {
                                self.dock.bottom_terms.remove(pid);
                            }
                        }
                    }
                    match to_slot {
                        Slot::Below => {
                            if let Some(first) = pids.first() {
                                self.dock.bottom_active.entry(sid.to_owned()).or_insert_with(|| first.clone());
                            }
                            if self.slot_terms(sid, Slot::Panel).is_empty() {
                                self.terminals.open.remove(sid);
                                self.terminals.active.remove(sid);
                            }
                        }
                        Slot::Panel => {
                            self.terminals.open.insert(sid.to_owned());
                            if let Some(first) = pids.first() {
                                self.show_terminal(sid, first, cx);
                            }
                        }
                    }
                }
            }
            CardKind::Browser => {
                #[cfg(target_os = "macos")]
                if from != Some(to_slot) {
                    let src = from.unwrap_or(match to_slot { Slot::Panel => Slot::Below, Slot::Below => Slot::Panel });
                    let names = self.browser_slot_names(sid, src);
                    for name in &names {
                        let key = browser_key(sid, name);
                        match to_slot {
                            Slot::Below => {
                                self.dock.browser_below.insert(key);
                            }
                            Slot::Panel => {
                                self.dock.browser_below.remove(&key);
                            }
                        }
                    }
                    if let Some(first) = names.first() {
                        self.activate_browser_tab(sid, first, to_slot, cx);
                    }
                }
                #[cfg(not(target_os = "macos"))]
                let _ = (sid, from);
            }
        }

        let order = match to_slot {
            Slot::Panel => &mut self.dock.panel_order,
            Slot::Below => &mut self.dock.below_order,
        };
        reorder_card_list(order, kind, relative);
        if to_slot == Slot::Panel {
            self.reveal_panel(cx);
        }
        self.persist_card_layout();
        cx.notify();
    }

    // ── Unified split-pane & mixed-tab reconciliation ──────────────────────

    fn alloc_pane_id(&mut self) -> u64 {
        self.dock.next_pane_id += 1;
        self.dock.next_pane_id
    }

    pub(crate) fn pane_of_tab(&self, sid: &str, tab: &PaneTab) -> Option<(Slot, u64)> {
        self.dock.panes.get(sid)?.find_tab_slot(tab)
    }

    /// True when `tab` is currently the active tab of a visible pane in `sid`.
    pub(crate) fn is_pane_tab_visible(&self, sid: &str, tab: &PaneTab, panel_shown: bool, below_shown: bool) -> bool {
        let Some(sp) = self.dock.panes.get(sid) else {
            return false;
        };
        let in_panel = panel_shown && sp.panel.as_ref().is_some_and(|n| n.is_tab_active(tab));
        let in_below = below_shown && sp.below.as_ref().is_some_and(|n| n.is_tab_active(tab));
        in_panel || in_below
    }

    /// Inserts a newly created terminal `pid` straight into `pane_id` (or falls
    /// back to showing it normally if `pane_id` no longer exists).
    pub(crate) fn insert_term_into_pane(&mut self, sid: &str, pid: &str, pane_id: u64, cx: &mut Context<Self>) {
        let tab = PaneTab::Term(pid.to_owned());
        let slot_found = self.dock.panes.get_mut(sid).and_then(|sp| {
            let slot = sp.find_pane(pane_id).map(|(s, _)| s)?;
            if let Some(p) = sp.find_pane_mut(pane_id) {
                if !p.tabs.contains(&tab) {
                    p.tabs.push(tab.clone());
                }
                p.activate(&tab);
            }
            Some(slot)
        });
        match slot_found {
            Some(Slot::Below) => {
                self.dock.bottom_terms.insert(pid.to_owned());
                self.dock.bottom_active.insert(sid.to_owned(), pid.to_owned());
                self.ensure_live(sid, pid, cx);
            }
            Some(Slot::Panel) => {
                self.dock.bottom_terms.remove(pid);
                self.show_terminal(sid, pid, cx);
                self.reveal_panel(cx);
            }
            None => {
                self.show_terminal(sid, pid, cx);
            }
        }
        cx.notify();
    }

    /// Keeps `self.dock.bottom_terms` / `browser_below` / `preview_slot` / `tools_slot`
    /// synchronized with the authoritative `SessionPanes` tree for `sid`.
    fn sync_slot_flags_from_panes(&mut self, sid: &str) {
        let Some(sp) = self.dock.panes.get(sid) else { return };
        let mut panel_tabs = HashSet::new();
        let mut below_tabs = HashSet::new();
        if let Some(n) = &sp.panel {
            n.collect_tabs(&mut panel_tabs);
        }
        if let Some(n) = &sp.below {
            n.collect_tabs(&mut below_tabs);
        }
        let mut any_panel_term = false;
        for t in &panel_tabs {
            match t {
                PaneTab::Term(pid) => {
                    self.dock.bottom_terms.remove(pid);
                    any_panel_term = true;
                }
                PaneTab::Browser(name) => {
                    self.dock.browser_below.remove(&browser_key(sid, name));
                }
                PaneTab::Preview => self.dock.preview_slot = Slot::Panel,
                PaneTab::Tools => self.dock.tools_slot = Some(Slot::Panel),
                PaneTab::Notebook => self.notebooks.slot = Some(Slot::Panel),
            }
        }
        for t in &below_tabs {
            match t {
                PaneTab::Term(pid) => {
                    self.dock.bottom_terms.insert(pid.clone());
                }
                PaneTab::Browser(name) => {
                    self.dock.browser_below.insert(browser_key(sid, name));
                }
                PaneTab::Preview => self.dock.preview_slot = Slot::Below,
                PaneTab::Tools => self.dock.tools_slot = Some(Slot::Below),
                PaneTab::Notebook => self.notebooks.slot = Some(Slot::Below),
            }
        }
        if any_panel_term {
            self.terminals.open.insert(sid.to_owned());
        } else if self.terminals.lists.get(sid).is_some_and(|l| !l.is_empty()) {
            // All existing terminals live in `Below`, so no panel-slot terminal card needs to stay open.
            self.terminals.open.remove(sid);
        }
        self.persist_card_layout();
    }

    /// Reconciles live terminals, docked browsers/mockups, file preview, and docked
    /// tools into `self.dock.panes[sid]`: prunes closed items and inserts new ones.
    fn sync_session_panes(&mut self, sid: &str) {
        self.ensure_terminals_sync_check(sid);
        let mut alive: HashSet<PaneTab> = HashSet::new();
        let mut ordered_new: Vec<(PaneTab, Slot, bool)> = Vec::new();

        // 1. File preview
        if self.right.preview.is_some() {
            alive.insert(PaneTab::Preview);
            ordered_new.push((PaneTab::Preview, self.dock.preview_slot, true));
        }
        // 2. Docked browser / mockup tabs
        #[cfg(target_os = "macos")]
        if self.session_has_docked_browser(sid) {
            let names: Vec<String> = self.browsers.tabs_for(sid).map(|t| t.name.clone()).collect();
            for name in names {
                let slot = self.browser_slot(sid, &name);
                let tab = PaneTab::Browser(name);
                alive.insert(tab.clone());
                ordered_new.push((tab, slot, false));
            }
        }
        // 3. Terminals
        let panel_open = self.terminals.open.contains(sid);
        if let Some(list) = self.terminals.lists.get(sid).cloned() {
            for sh in list {
                let tab = PaneTab::Term(sh.proc_id.clone());
                let existing_slot = self.dock.panes.get(sid).and_then(|sp| sp.find_tab_slot(&tab)).map(|(s, _)| s);
                let slot = existing_slot.unwrap_or_else(|| self.slot_of(&sh.proc_id));
                if slot == Slot::Panel && !panel_open {
                    continue;
                }
                alive.insert(tab.clone());
                ordered_new.push((tab, slot, false));
            }
        }
        // 4. Docked Tools (Explorer / Search / Changes)
        if let (Some(slot), Some(_)) = (self.dock.tools_slot, self.dock.tool) {
            alive.insert(PaneTab::Tools);
            ordered_new.push((PaneTab::Tools, slot, false));
        }
        // 5. The session notebook
        if self.notebooks.open.contains(sid) {
            alive.insert(PaneTab::Notebook);
            ordered_new.push((PaneTab::Notebook, self.notebooks.slot.unwrap_or(Slot::Panel), true));
        }

        let mut next_id = self.dock.next_pane_id;
        let mut alloc = || {
            next_id += 1;
            next_id
        };

        let sp = self.dock.panes.entry(sid.to_owned()).or_default();
        if let Some(n) = &mut sp.panel {
            n.retain_tabs(&alive);
        }
        if let Some(n) = &mut sp.below {
            n.retain_tabs(&alive);
        }
        sp.prune_all();

        let mut placed = HashSet::new();
        if let Some(n) = &sp.panel {
            n.collect_tabs(&mut placed);
        }
        if let Some(n) = &sp.below {
            n.collect_tabs(&mut placed);
        }

        for (tab, slot, front) in ordered_new {
            if placed.contains(&tab) {
                continue;
            }
            placed.insert(tab.clone());
            // Group newly created tabs of the same kind into an existing pane in that slot.
            let same_kind = |p: &DockPane| match &tab {
                PaneTab::Term(_) => p.tabs.iter().any(|t| matches!(t, PaneTab::Term(_))),
                PaneTab::Browser(_) => p.tabs.iter().any(|t| matches!(t, PaneTab::Browser(_))),
                PaneTab::Preview => p.tabs.iter().any(|t| matches!(t, PaneTab::Preview)),
                PaneTab::Tools => p.tabs.iter().any(|t| matches!(t, PaneTab::Tools)),
                PaneTab::Notebook => p.tabs.iter().any(|t| matches!(t, PaneTab::Notebook)),
            };
            if let Some(existing) = sp.root_mut(slot).as_mut().and_then(|n| n.find_first_matching_mut(&same_kind)) {
                existing.tabs.push(tab.clone());
                existing.activate(&tab);
            } else {
                sp.append_pane(slot, DockPane::new(alloc(), vec![tab]), front);
            }
        }
        self.dock.next_pane_id = next_id;
    }

    fn ensure_terminals_sync_check(&mut self, _sid: &str) {}

    fn drop_tab_on_pane(
        &mut self,
        sid: &str,
        tab: PaneTab,
        target_pane: u64,
        edge: DropEdge,
        before_tab: Option<PaneTab>,
        cx: &mut Context<Self>,
    ) {
        let mut next_id = self.dock.next_pane_id;
        let mut alloc = || {
            next_id += 1;
            next_id
        };
        let mut changed = false;
        let mut target_slot = None;
        if let Some(sp) = self.dock.panes.get_mut(sid) {
            target_slot = sp.find_pane(target_pane).map(|(s, _)| s);
            changed = sp.drop_tab(tab.clone(), target_pane, edge, before_tab.as_ref(), &mut alloc);
        }
        self.dock.next_pane_id = next_id;
        if changed {
            if let PaneTab::Term(pid) = &tab {
                self.ensure_live(sid, pid, cx);
            }
            if tab == PaneTab::Tools {
                self.dock.tools_slot = target_slot;
                self.dock.tool_anim = 0.;
                self.dock.anim_start = None;
                self.dock.shown_tool = None;
            }
            if target_slot == Some(Slot::Panel) {
                self.reveal_panel(cx);
            }
            self.sync_slot_flags_from_panes(sid);
            cx.notify();
        }
    }

    fn drop_pane_on_pane(&mut self, sid: &str, from_pane: u64, target_pane: u64, edge: DropEdge, cx: &mut Context<Self>) {
        let mut next_id = self.dock.next_pane_id;
        let mut alloc = || {
            next_id += 1;
            next_id
        };
        let mut changed = false;
        let mut target_slot = None;
        if let Some(sp) = self.dock.panes.get_mut(sid) {
            target_slot = sp.find_pane(target_pane).map(|(s, _)| s);
            changed = sp.drop_pane(from_pane, target_pane, edge, &mut alloc);
        }
        self.dock.next_pane_id = next_id;
        if changed {
            if target_slot == Some(Slot::Panel) {
                self.reveal_panel(cx);
            }
            self.sync_slot_flags_from_panes(sid);
            cx.notify();
        }
    }

    fn drop_tab_to_slot(&mut self, sid: &str, tab: PaneTab, to_slot: Slot, mode: Option<PanelMode>, cx: &mut Context<Self>) {
        let new_id = self.alloc_pane_id();
        let sp = self.dock.panes.entry(sid.to_owned()).or_default();
        sp.remove_tab(&tab);
        sp.append_pane(to_slot, DockPane::new(new_id, vec![tab.clone()]), false);
        if let PaneTab::Term(pid) = &tab {
            self.ensure_live(sid, pid, cx);
        }
        if tab == PaneTab::Tools {
            self.dock.tools_slot = Some(to_slot);
            self.dock.tool_anim = 0.;
            self.dock.anim_start = None;
            self.dock.shown_tool = None;
        }
        if let Some(m) = mode {
            self.set_panel_mode(m, cx);
        } else if to_slot == Slot::Panel {
            self.reveal_panel(cx);
        }
        self.sync_slot_flags_from_panes(sid);
        cx.notify();
    }

    fn drop_pane_to_slot(&mut self, sid: &str, from_pane: u64, to_slot: Slot, mode: Option<PanelMode>, cx: &mut Context<Self>) {
        let new_id = self.alloc_pane_id();
        let taken = self.dock.panes.get_mut(sid).and_then(|sp| {
            let t = sp
                .panel
                .as_mut()
                .and_then(|n| n.take_pane_tabs(from_pane))
                .or_else(|| sp.below.as_mut().and_then(|n| n.take_pane_tabs(from_pane)));
            sp.prune_all();
            t
        });
        let Some((tabs, active)) = taken else { return };
        if tabs.is_empty() {
            return;
        }
        let mut new_pane = DockPane::new(new_id, tabs);
        new_pane.active = active;
        new_pane.clamp_active();
        let sp = self.dock.panes.entry(sid.to_owned()).or_default();
        sp.append_pane(to_slot, new_pane, false);
        if let Some(m) = mode {
            self.set_panel_mode(m, cx);
        } else if to_slot == Slot::Panel {
            self.reveal_panel(cx);
        }
        self.sync_slot_flags_from_panes(sid);
        cx.notify();
    }

    fn activate_pane_tab(&mut self, sid: &str, pane_id: u64, tab: PaneTab, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.dock.panes.get_mut(sid).and_then(|sp| sp.find_pane_mut(pane_id)) {
            p.activate(&tab);
        }
        match &tab {
            PaneTab::Term(pid) => {
                self.ensure_live(sid, pid, cx);
                if self.terminals.detached.contains_key(pid) {
                    self.detach_terminal(sid, pid, cx);
                } else if let Some(v) = self.live_terminal(pid).map(|l| l.view.clone()) {
                    window.focus(&v.focus_handle(cx), cx);
                }
            }
            PaneTab::Browser(name) => {
                #[cfg(target_os = "macos")]
                {
                    let slot = self.dock.panes.get(sid).and_then(|sp| sp.find_pane(pane_id)).map(|(s, _)| s).unwrap_or(Slot::Panel);
                    self.activate_browser_tab(sid, name, slot, cx);
                }
                #[cfg(not(target_os = "macos"))]
                let _ = name;
            }
            PaneTab::Preview | PaneTab::Tools | PaneTab::Notebook => {}
        }
        cx.notify();
    }

    /// Recursively renders a `PaneNode` split tree inside `slot`.
    fn render_pane_node(
        &mut self,
        sid: &str,
        node: &PaneNode,
        slot: Slot,
        top_right_id: Option<u64>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match node {
            PaneNode::Leaf(pane) => self.render_dock_pane(sid, pane, slot, Some(pane.id) == top_right_id, window, cx),
            PaneNode::Split { axis, children } => {
                let mut container = div().size_full().min_w_0().min_h_0().flex().map(|d| match axis {
                    SplitAxis::Row => d.flex_row(),
                    SplitAxis::Col => d.flex_col(),
                });
                let n = children.len();
                for (i, child) in children.iter().enumerate() {
                    let el = self.render_pane_node(sid, child, slot, top_right_id, window, cx);
                    container = container.child(div().flex_1().min_w_0().min_h_0().child(el));
                    if i + 1 < n {
                        container = container.child(match axis {
                            SplitAxis::Row => div().w(px(CARD_GAP)).h_full().flex_none(),
                            SplitAxis::Col => div().h(px(CARD_GAP)).w_full().flex_none(),
                        });
                    }
                }
                container.into_any_element()
            }
        }
    }

    /// Renders a single unified dock pane: shared mixed tab strip (draggable tabs,
    /// draggable header bar, context buttons), active tab body, and 5-zone split/merge overlay.
    fn render_dock_pane(
        &mut self,
        sid: &str,
        pane: &DockPane,
        slot: Slot,
        reserve_layout_btn: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pane_id = pane.id;
        let tab_count = pane.tabs.len();
        let active_tab = pane.active_tab().cloned();
        let has_term = pane.tabs.iter().any(|t| matches!(t, PaneTab::Term(_)));

        let mut strip = div()
            .id(SharedString::from(format!("pane-strip-{pane_id}")))
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .items_center()
            .gap(px(2.))
            .overflow_x_scroll();

        for tab in &pane.tabs {
            let is_active = active_tab.as_ref() == Some(tab);
            strip = strip.child(self.render_pane_tab_pill(sid, pane_id, tab_count, tab, is_active, cx));
        }

        // Inline `+` button on any pane that holds a terminal tab: spawns a new shell in THIS pane.
        if has_term {
            let sid_new = sid.to_owned();
            strip = strip.child(
                ui::pill_tab(SharedString::from(format!("pane-new-term-{pane_id}")), false)
                    .px(px(7.))
                    .child(icon(IconName::Plus, 13., theme::ink_muted()))
                    .tooltip(|window, cx| Tooltip::new("New terminal in this panel").build(window, cx))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let cwd = this.sessions.iter().find(|s| s.id == sid_new).map(|s| s.cwd.clone()).unwrap_or_default();
                        let cwd = if cwd.is_empty() { "/".to_owned() } else { cwd };
                        this.dock.spawn_pane.insert(sid_new.clone(), pane_id);
                        this.create_terminal(sid_new.clone(), serde_json::json!({"cwd": cwd}), cx);
                        this.focus_terminal(window, cx);
                    })),
            );
        }

        // Right-side contextual controls for active Terminal, Mockup, or Tools tab.
        let mut right_actions: Vec<AnyElement> = Vec::new();
        if let Some(PaneTab::Term(pid)) = &active_tab {
            if !self.terminals.detached.contains_key(pid) {
                let (sid_p, pid_p) = (sid.to_owned(), pid.clone());
                right_actions.push(
                    ui::bar_icon_button(SharedString::from(format!("pane-term-pop-{pane_id}")), IconName::SquareArrowOutUpRight, true)
                        .tooltip(|window, cx| Tooltip::new("Open in new window").build(window, cx))
                        .on_click(cx.listener(move |this, _, _, cx| this.detach_terminal(&sid_p, &pid_p, cx)))
                        .into_any_element(),
                );
            }
        }
        #[cfg(target_os = "macos")]
        if let Some(PaneTab::Browser(name)) = &active_tab {
            if let Some(idx) = self.browsers.find(sid, name) {
                if self.browsers.tabs[idx].is_mockup {
                    let (sid_r, name_r, sid_p) = (sid.to_owned(), name.clone(), sid.to_owned());
                    right_actions.push(
                        ui::bar_icon_button(SharedString::from(format!("pane-mock-reload-{pane_id}")), IconName::RotateCw, true)
                            .tooltip(|window, cx| Tooltip::new("Reload mockup").build(window, cx))
                            .on_click(cx.listener(move |this, _, _, _| {
                                if let Some(i) = this.browsers.find(&sid_r, &name_r) {
                                    this.browsers.tabs[i].reload();
                                }
                            }))
                            .into_any_element(),
                    );
                    right_actions.push(
                        ui::bar_icon_button(SharedString::from(format!("pane-mock-pop-{pane_id}")), IconName::SquareArrowOutUpRight, true)
                            .tooltip(|window, cx| Tooltip::new("Open in new window").build(window, cx))
                            .on_click(cx.listener(move |this, _, _, cx| this.detach_browser(&sid_p, cx)))
                            .into_any_element(),
                    );
                }
            }
        }
        if matches!(active_tab, Some(PaneTab::Tools)) {
            let cur_tool = self.dock.tool.unwrap_or(Tool::Explorer);
            for (suffix, glyph, label, t) in [
                ("exp", IconName::FolderTree, "Explorer", Tool::Explorer),
                ("src", IconName::Search, "Search", Tool::Search),
                ("chg", IconName::GitBranch, "Changes", Tool::Changes),
            ] {
                let active_t = cur_tool == t;
                right_actions.push(
                    ui::bar_icon_button(SharedString::from(format!("pane-tool-{pane_id}-{suffix}")), glyph, true)
                        .when(active_t, |d| d.bg(theme::card_surface_2()))
                        .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
                        .on_click(cx.listener(move |this, _, window, cx| this.open_tool(t, window, cx)))
                        .into_any_element(),
                );
            }
            right_actions.push(
                ui::bar_icon_button(SharedString::from(format!("pane-tools-rail-{pane_id}")), IconName::PanelRight, true)
                    .tooltip(|window, cx| Tooltip::new("Move to side rail").build(window, cx))
                    .on_click(cx.listener(|this, _, _, cx| this.set_tools_slot(None, cx)))
                    .into_any_element(),
            );
        }

        let (card_label, card_dot) = match &active_tab {
            Some(PaneTab::Term(_)) => ("Terminals".to_owned(), theme::card_green()),
            Some(PaneTab::Browser(n)) => {
                let mock = n.starts_with("mockup:");
                (if mock { "Mockup".to_owned() } else { "Browser".to_owned() }, if mock { theme::card_violet() } else { theme::card_blue() })
            }
            Some(PaneTab::Preview) => ("Preview".to_owned(), theme::amber()),
            Some(PaneTab::Tools) => ("Tools".to_owned(), theme::amber()),
            Some(PaneTab::Notebook) => ("Notebook".to_owned(), theme::card_violet()),
            None => ("Panel".to_owned(), theme::amber()),
        };
        let bar_drag = PaneCardDrag { sid: sid.to_owned(), pane_id, label: card_label, dot: card_dot };
        let bar_flag = self.dock.drag_kind.clone();
        let (sid_dt, sid_dp) = (sid.to_owned(), sid.to_owned());
        let bar = div()
            .id(SharedString::from(format!("pane-bar-{pane_id}")))
            .h(px(CARD_BAR_H))
            .flex_none()
            .px(px(9.))
            .flex()
            .items_center()
            .gap(px(4.))
            .cursor_grab()
            .on_drag(bar_drag, move |d, _, _, cx| {
                bar_flag.set(DragKind::PaneCard(pane_id));
                let (label, dot) = (d.label.clone(), d.dot);
                cx.new(move |_| DragGhost { label, dot })
            })
            .drag_over::<PaneTabDrag>(|s, _, _, _| s.bg(theme::alpha(theme::amber(), 0.12)))
            .drag_over::<PaneCardDrag>(move |s, d, _, _| {
                if d.pane_id != pane_id { s.bg(theme::alpha(theme::amber(), 0.12)) } else { s }
            })
            .on_drop(cx.listener(move |this, d: &PaneTabDrag, _, cx| {
                cx.stop_propagation();
                if d.sid == sid_dt {
                    this.drop_tab_on_pane(&d.sid, d.tab.clone(), pane_id, DropEdge::Center, None, cx);
                }
            }))
            .on_drop(cx.listener(move |this, d: &PaneCardDrag, _, cx| {
                cx.stop_propagation();
                if d.sid == sid_dp && d.pane_id != pane_id {
                    this.drop_pane_on_pane(&d.sid, d.pane_id, pane_id, DropEdge::Center, cx);
                }
            }))
            .child(strip)
            .children(right_actions)
            .when(reserve_layout_btn && slot == Slot::Panel, |d| d.child(div().w(px(30.)).flex_none()));

        let body: AnyElement = match active_tab {
            Some(PaneTab::Term(pid)) => self.render_term_body(sid, &pid, slot, window, cx),
            #[cfg(target_os = "macos")]
            Some(PaneTab::Browser(name)) => self
                .render_browser_body(sid, &name, window, cx)
                .unwrap_or_else(|| div().flex_1().into_any_element()),
            #[cfg(not(target_os = "macos"))]
            Some(PaneTab::Browser(_)) => div().flex_1().into_any_element(),
            Some(PaneTab::Preview) => match &self.right.preview {
                Some(p) => div().flex_1().min_h_0().child(self.render_preview_body(p, cx)).into_any_element(),
                None => div().flex_1().into_any_element(),
            },
            Some(PaneTab::Tools) => {
                let tool = self.dock.tool.unwrap_or(Tool::Explorer);
                let inner = match tool {
                    Tool::Search => self.render_search_card(cx).into_any_element(),
                    Tool::Explorer => self.render_files_card(cx).into_any_element(),
                    Tool::Changes => self.render_changes_card(cx).into_any_element(),
                };
                div().flex_1().min_h_0().flex().flex_col().child(inner).into_any_element()
            }
            Some(PaneTab::Notebook) => self.render_notebook_body(sid, cx),
            None => div().flex_1().into_any_element(),
        };

        // 5-zone split/merge drop overlay over the pane body while dragging any tab or pane.
        let dragging = self.drag_active(cx);
        let (show_overlay, allow_center) = match dragging {
            DragKind::PaneTab(from_id, from_count) => (from_id != pane_id || from_count >= 2, from_id != pane_id),
            DragKind::PaneCard(from_id) => (from_id != pane_id, true),
            _ => (false, false),
        };
        let overlay = show_overlay.then(|| self.render_pane_drop_overlay(sid, pane_id, allow_center, cx));

        card(theme::card_bg())
            .id(SharedString::from(format!("dock-pane-{pane_id}")))
            .size_full()
            .child(bar)
            .child(div().h(px(1.)).flex_none().bg(theme::card_line()))
            .child(div().relative().flex_1().min_h_0().flex().flex_col().child(body).children(overlay))
            .into_any_element()
    }

    /// Renders a single pill tab inside a unified dock pane (works for Term, Browser/Mockup,
    /// Preview, and Tools). Draggable to merge or split anywhere; dropping another tab onto
    /// this pill inserts right before it.
    fn render_pane_tab_pill(
        &self,
        sid: &str,
        pane_id: u64,
        pane_tab_count: usize,
        tab: &PaneTab,
        active: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (pill_id, group_name, label, dot_color, leading_el): (String, String, String, Rgba, AnyElement) = match tab {
            PaneTab::Term(pid) => {
                let sh = self.terminals.lists.get(sid).and_then(|l| l.iter().find(|t| t.proc_id == *pid));
                let running = sh.is_some_and(|s| s.exit_code.is_none());
                let detached = self.terminals.detached.contains_key(pid);
                let dot = if running {
                    theme::card_green()
                } else if sh.and_then(|s| s.exit_code) == Some(0) {
                    theme::ink_muted()
                } else {
                    theme::card_red()
                };
                let label: String = sh
                    .map(|s| self.terminal_label(s).chars().take(24).collect())
                    .unwrap_or_else(|| "shell".to_owned());
                let lead = if detached {
                    icon(IconName::AppWindow, 11., if running { theme::card_green() } else { theme::ink_muted() }).into_any_element()
                } else {
                    div().size(px(6.)).flex_none().rounded_full().bg(dot).into_any_element()
                };
                (format!("ptab-t-{pane_id}-{pid}"), format!("ptab-grp-t-{pid}"), label, theme::card_green(), lead)
            }
            PaneTab::Browser(name) => {
                #[cfg(target_os = "macos")]
                let (is_mockup, title) = self
                    .browsers
                    .find(sid, name)
                    .map(|i| {
                        let t = &self.browsers.tabs[i];
                        let title = if t.title.is_empty() {
                            if t.is_mockup { "Mockup".to_owned() } else { "New tab".to_owned() }
                        } else {
                            t.title.clone()
                        };
                        (t.is_mockup, title)
                    })
                    .unwrap_or_else(|| (name.starts_with("mockup:"), name.clone()));
                #[cfg(not(target_os = "macos"))]
                let (is_mockup, title) = (name.starts_with("mockup:"), name.clone());
                let fav = if is_mockup { theme::card_violet() } else { theme::card_blue() };
                let lead = div()
                    .size(px(14.))
                    .flex_none()
                    .rounded(px(4.))
                    .bg(theme::alpha(fav, 0.18))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(if is_mockup { IconName::LayoutGrid } else { IconName::Globe }, 10., fav))
                    .into_any_element();
                (format!("ptab-b-{pane_id}-{name}"), format!("ptab-grp-b-{name}"), title, fav, lead)
            }
            PaneTab::Preview => {
                let name = self
                    .right
                    .preview
                    .as_ref()
                    .map(|p| p.path.rsplit('/').next().unwrap_or(&p.path).to_owned())
                    .unwrap_or_else(|| "File".to_owned());
                let lead = icon(IconName::FileText, 11.5, theme::amber()).into_any_element();
                (format!("ptab-p-{pane_id}"), format!("ptab-grp-p-{pane_id}"), name, theme::amber(), lead)
            }
            PaneTab::Tools => {
                let (glyph, name) = match self.dock.tool.unwrap_or(Tool::Explorer) {
                    Tool::Explorer => (IconName::FolderTree, "Explorer"),
                    Tool::Search => (IconName::Search, "Search"),
                    Tool::Changes => (IconName::GitBranch, "Changes"),
                };
                let lead = icon(glyph, 11.5, theme::amber()).into_any_element();
                (format!("ptab-tools-{pane_id}"), format!("ptab-grp-tools-{pane_id}"), name.to_owned(), theme::amber(), lead)
            }
            PaneTab::Notebook => {
                let lead = icon(IconName::FileText, 11.5, theme::card_violet()).into_any_element();
                (format!("ptab-nb-{pane_id}"), format!("ptab-grp-nb-{pane_id}"), "Notebook".to_owned(), theme::card_violet(), lead)
            }
        };

        // Support inline terminal renaming right inside the mixed tab pill.
        let label_el: AnyElement = match tab {
            PaneTab::Term(pid) => {
                if let Some(ren) = self.terminals.renaming.as_ref().filter(|r| r.proc_id == *pid) {
                    let (sid_r, pid_r) = (sid.to_owned(), pid.clone());
                    let input = ren.input.clone();
                    div()
                        .w(px(130.))
                        .capture_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                            if ev.keystroke.key == "escape" {
                                this.finish_rename_terminal(&sid_r, &pid_r, None, window, cx);
                                cx.stop_propagation();
                            }
                        }))
                        .child(Input::new(&input).appearance(false).p_0().text_size(px(12.)).text_color(theme::ink()))
                        .into_any_element()
                } else {
                    div().min_w_0().truncate().child(label.clone()).into_any_element()
                }
            }
            _ => div().min_w_0().truncate().child(label.clone()).into_any_element(),
        };

        let drag = PaneTabDrag { sid: sid.to_owned(), tab: tab.clone(), label, dot: dot_color };
        let flag = self.dock.drag_kind.clone();
        let (sid_click, tab_click) = (sid.to_owned(), tab.clone());
        let (sid_close, tab_close) = (sid.to_owned(), tab.clone());
        let (sid_drop, tab_drop) = (sid.to_owned(), tab.clone());
        let close_id = SharedString::from(format!("{pill_id}-x"));
        let grp = SharedString::from(group_name);

        ui::pill_tab(SharedString::from(pill_id), active)
            .group(grp.clone())
            .max_w(px(200.))
            .pr(px(6.))
            .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                if ev.click_count() == 2 {
                    if let PaneTab::Term(pid) = &tab_click {
                        this.start_rename_terminal(&sid_click, pid, window, cx);
                        return;
                    }
                }
                this.activate_pane_tab(&sid_click, pane_id, tab_click.clone(), window, cx);
            }))
            .on_drag(drag, move |d, _, _, cx| {
                flag.set(DragKind::PaneTab(pane_id, pane_tab_count));
                let (label, dot) = (d.label.clone(), d.dot);
                cx.new(move |_| DragGhost { label, dot })
            })
            .drag_over::<PaneTabDrag>(|s, _, _, _| s.border_color(theme::amber_edge()))
            .on_drop(cx.listener(move |this, d: &PaneTabDrag, _, cx| {
                cx.stop_propagation();
                if d.sid == sid_drop && d.tab != tab_drop {
                    this.drop_tab_on_pane(&d.sid, d.tab.clone(), pane_id, DropEdge::Center, Some(tab_drop.clone()), cx);
                }
            }))
            .child(leading_el)
            .child(label_el)
            .child(
                div()
                    .id(close_id)
                    .size(px(16.))
                    .flex_none()
                    .rounded(px(5.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .invisible()
                    .group_hover(grp, |s| s.visible())
                    .when(active, |d| d.visible())
                    .hover(|s| s.bg(theme::alpha(theme::card_red(), 0.14)))
                    .child(icon(IconName::X, 11., theme::ink_muted()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        match &tab_close {
                            PaneTab::Term(pid) => this.kill_terminal(&sid_close, pid, cx),
                            PaneTab::Browser(name) => {
                                #[cfg(target_os = "macos")]
                                {
                                    let frame = json!({"sessionId": sid_close, "name": name});
                                    this.on_browser_frame("close_browser", &frame, cx);
                                    cx.notify();
                                }
                                #[cfg(not(target_os = "macos"))]
                                let _ = name;
                            }
                            PaneTab::Preview => {
                                this.right.preview = None;
                                cx.notify();
                            }
                            PaneTab::Tools => {
                                this.close_tool(cx);
                            }
                            PaneTab::Notebook => this.close_notebook(&sid_close, cx),
                        }
                    })),
            )
            .into_any_element()
    }

    /// 5-zone drop overlay over a pane's body: Left/Right/Top/Bottom split the
    /// pane in 2; Center combines the dragged tab(s) into this pane's tab strip.
    fn render_pane_drop_overlay(&self, sid: &str, pane_id: u64, allow_center: bool, cx: &mut Context<Self>) -> AnyElement {
        let make_zone = |edge: DropEdge, label: &'static str, glyph: IconName| {
            let sid_t = sid.to_owned();
            let sid_p = sid.to_owned();
            let hot = move |s: StyleRefinement| {
                let s = s.bg(theme::alpha(theme::amber(), 0.22)).border_color(theme::amber());
                match edge {
                    DropEdge::Top => s.border_t_2(),
                    DropEdge::Bottom => s.border_b_2(),
                    DropEdge::Left => s.border_l_2(),
                    DropEdge::Right => s.border_r_2(),
                    DropEdge::Center => s.border_2(),
                }
            };
            div()
                .id(SharedString::from(format!("pdrop-{pane_id}-{edge:?}")))
                .rounded(px(8.))
                .border_1()
                .border_dashed()
                .border_color(theme::alpha(theme::amber(), 0.35))
                .bg(theme::alpha(theme::amber(), 0.04))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(5.))
                .text_size(px(11.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::amber_hi())
                .child(icon(glyph, 13., theme::amber()))
                .child(label)
                .drag_over::<PaneTabDrag>(move |s, _, _, _| hot(s))
                .drag_over::<PaneCardDrag>(move |s, _, _, _| hot(s))
                .on_drop(cx.listener(move |this, d: &PaneTabDrag, _, cx| {
                    cx.stop_propagation();
                    if d.sid == sid_t {
                        this.drop_tab_on_pane(&d.sid, d.tab.clone(), pane_id, edge, None, cx);
                    }
                }))
                .on_drop(cx.listener(move |this, d: &PaneCardDrag, _, cx| {
                    cx.stop_propagation();
                    if d.sid == sid_p && d.pane_id != pane_id {
                        this.drop_pane_on_pane(&d.sid, d.pane_id, pane_id, edge, cx);
                    }
                }))
        };

        let center_el: AnyElement = if allow_center {
            make_zone(DropEdge::Center, "Combine tab", IconName::Layers).flex_1().h_full().into_any_element()
        } else {
            div().flex_1().h_full().into_any_element()
        };
        let middle_row = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_row()
            .gap(px(4.))
            .child(make_zone(DropEdge::Left, "Split", IconName::PanelLeft).flex_col().w(relative(0.28)).h_full())
            .child(center_el)
            .child(make_zone(DropEdge::Right, "Split", IconName::PanelRight).flex_col().w(relative(0.28)).h_full());

        div()
            .absolute()
            .inset(px(6.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(make_zone(DropEdge::Top, "Split top", IconName::PanelBottom).h(relative(0.22)).w_full())
            .child(middle_row)
            .child(make_zone(DropEdge::Bottom, "Split bottom", IconName::PanelBottom).h(relative(0.22)).w_full())
            .into_any_element()
    }

    // ── The session view ───────────────────────────────────────────────────

    /// The session's cards: chat (+ split panes under it) and the panel split tree,
    /// laid out by the panel mode.
    pub(crate) fn render_session_cards(
        &mut self,
        id: &str,
        header: Stateful<Div>,
        banner: Option<AnyElement>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let group = self.active_split_group();
        if self.is_session_empty(id) {
            self.ensure_stage_git(cx);
        }
        self.ensure_terminals(id, cx);
        self.sync_session_panes(id);
        let dragging = self.drag_active(cx);
        #[cfg(target_os = "macos")]
        self.sync_browser_visibility();

        let (panel_tree, below_tree) = self
            .dock
            .panes
            .get(id)
            .map(|sp| (sp.panel.clone(), sp.below.clone()))
            .unwrap_or((None, None));
        let top_right_panel_id = panel_tree.as_ref().and_then(PaneNode::top_right_leaf_id);
        let panel_el = panel_tree
            .as_ref()
            .map(|n| self.render_pane_node(id, n, Slot::Panel, top_right_panel_id, window, cx));
        let below_el = below_tree
            .as_ref()
            .map(|n| self.render_pane_node(id, n, Slot::Below, None, window, cx));

        let mode = if panel_el.is_none() { PanelMode::Hidden } else { self.dock.mode };

        let chat_area: AnyElement = match &group {
            Some(group) => {
                // Split view: each grouped agent gets its own standalone floating card.
                let sheet = self.render_drawer(true, cx);
                div()
                    .relative()
                    .size_full()
                    .child(self.render_split_chats(group, sheet, banner, window, cx))
                    .when(dragging != DragKind::None, |d| d.children(self.chat_drop_zones(id, dragging, mode, cx)))
                    .into_any_element()
            }
            None => {
                let chat = self.render_chat(id, window, cx).into_any_element();
                card(theme::chat_card_bg())
                    .relative()
                    .size_full()
                    .child(header)
                    .children(banner)
                    .child(div().flex_1().min_h_0().w_full().child(chat))
                    .when(dragging != DragKind::None, |d| d.children(self.chat_drop_zones(id, dragging, mode, cx)))
                    .into_any_element()
            }
        };

        // The chat column: the chat card (or split agent cards), and any split panes docked under it.
        let chat_col = |below: Option<AnyElement>, this: &Self, cx: &mut Context<Self>| {
            div()
                .relative()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .flex_col()
                .child(this.measure(Handle::DockChatCol))
                .child(div().flex_1().min_h_0().child(chat_area))
                .when_some(below, |d, b| {
                    d.child(this.gap_handle(Handle::DockBottom, cx))
                        .child(div().h(px(this.layout.dock_bottom_h)).flex_none().child(b))
                })
        };

        let wrap_panel_host = |inner: AnyElement, this: &Self, cx: &mut Context<Self>| {
            div()
                .relative()
                .size_full()
                .flex()
                .flex_col()
                .child(this.measure(Handle::DockPanelCol))
                .child(div().flex_1().min_w_0().min_h_0().child(inner))
                .child(this.layout_menu_button(cx))
                .children(this.layout_menu(cx))
        };

        let row = div().relative().size_full().flex().child(self.measure(Handle::DockArea));
        match mode {
            PanelMode::Hidden => row.child(chat_col(below_el, self, cx)),
            PanelMode::Left => {
                let col = wrap_panel_host(panel_el.unwrap(), self, cx);
                row.child(div().w(px(self.layout.dock_w)).flex_none().h_full().child(col))
                    .child(self.gap_handle(Handle::DockGap, cx))
                    .child(chat_col(below_el, self, cx))
            }
            PanelMode::Right => {
                let col = wrap_panel_host(panel_el.unwrap(), self, cx);
                row.child(chat_col(below_el, self, cx))
                    .child(self.gap_handle(Handle::DockGap, cx))
                    .child(div().w(px(self.layout.dock_w)).flex_none().h_full().child(col))
            }
            PanelMode::Max => {
                let mut cards: Vec<AnyElement> = Vec::new();
                if let Some(p) = panel_el {
                    cards.push(p);
                }
                if let Some(b) = below_el {
                    cards.push(b);
                }
                row.child(div().flex_1().min_w_0().h_full().child(self.panel_column(cards, cx)))
            }
            PanelMode::Below => {
                let mut cards: Vec<AnyElement> = Vec::new();
                if let Some(p) = panel_el {
                    cards.push(p);
                }
                if let Some(b) = below_el {
                    cards.push(b);
                }
                let mut strip = div().size_full().flex().relative();
                let n = cards.len();
                for (i, c) in cards.into_iter().enumerate() {
                    strip = strip.child(div().flex_1().min_w_0().h_full().child(c));
                    if i + 1 < n {
                        strip = strip.child(div().w(px(CARD_GAP)).flex_none());
                    }
                }
                let strip = strip.child(self.layout_menu_button(cx)).children(self.layout_menu(cx));
                row.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .flex()
                        .flex_col()
                        .child(div().flex_1().min_h_0().child(chat_col(None, self, cx)))
                        .child(self.gap_handle(Handle::DockRow, cx))
                        .child(div().h(px(self.layout.dock_row_h)).flex_none().child(strip)),
                )
            }
        }
    }

    /// Cards stacked in a column: the first keeps its dragged height with a
    /// handle under it, the rest share what is left.
    fn panel_column(&self, cards: Vec<AnyElement>, cx: &mut Context<Self>) -> Div {
        let n = cards.len();
        let mut col = div().relative().size_full().flex().flex_col().child(self.measure(Handle::DockPanelCol));
        for (i, c) in cards.into_iter().enumerate() {
            let slot = div().min_h_0().min_w_0().child(c);
            let slot = match (i, n, self.layout.dock_browser_h) {
                (0, n, Some(h)) if n > 1 => slot.h(px(h)).flex_none(),
                _ => slot.flex_1(),
            };
            col = col.child(slot);
            if i + 1 < n {
                col = col.child(if i == 0 { self.gap_handle(Handle::DockBrowser, cx) } else { div().h(px(CARD_GAP)).flex_none() });
            }
        }
        col.child(self.layout_menu_button(cx)).children(self.layout_menu(cx))
    }

    /// A gap between two cards that resizes them: invisible until hovered,
    /// then a rounded grip; double click puts the default size back.
    fn gap_handle(&self, handle: Handle, cx: &mut Context<Self>) -> Div {
        let held = self.layout.dragging(handle);
        let col = handle == Handle::DockGap;
        let group = SharedString::from(format!("gap-{handle:?}"));
        let grip = div()
            .rounded_full()
            .bg(if held { theme::amber() } else { theme::ink_muted() })
            .when(!held, |d| d.invisible().group_hover(group.clone(), |s| s.visible()))
            .map(|d| if col { d.w(px(4.)).h(px(40.)) } else { d.h(px(4.)).w(px(40.)) });
        let hit = self
            .resize_handle(handle, cx)
            .group(group)
            .absolute()
            .flex()
            .items_center()
            .justify_center()
            .map(|d| if col { d.top_0().bottom_0().left(px(-3.)).w(px(10.)) } else { d.left_0().right_0().top(px(-3.)).h(px(10.)) })
            .child(grip);
        div()
            .relative()
            .flex_none()
            .map(|d| if col { d.w(px(CARD_GAP)).h_full() } else { d.h(px(CARD_GAP)).w_full() })
            .child(hit)
    }

    /// While any card or tab is dragged: Left edge docks the panel on the left,
    /// Right edge docks on the right, and Bottom half docks under the chat.
    fn chat_drop_zones(&self, sid: &str, kind: DragKind, mode: PanelMode, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let zone = |id: &'static str, label: &'static str, glyph: IconName| {
            let hot = |s: StyleRefinement| s.bg(theme::alpha(theme::amber(), 0.14)).border_color(theme::amber());
            div()
                .id(id)
                .absolute()
                .rounded(px(9.))
                .border_2()
                .border_dashed()
                .border_color(theme::alpha(theme::amber(), 0.45))
                .bg(theme::alpha(theme::amber(), 0.05))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::amber_hi())
                .child(icon(glyph, 14., theme::amber()))
                .child(label)
                .drag_over::<PaneTabDrag>(move |s, _, _, _| hot(s))
                .drag_over::<PaneCardDrag>(move |s, _, _, _| hot(s))
                .drag_over::<CardDrag>(move |s, _, _, _| hot(s))
                .drag_over::<TermDrag>(move |s, _, _, _| hot(s))
                .drag_over::<BrowserDrag>(move |s, _, _, _| hot(s))
        };
        let label = match kind {
            DragKind::Browser | DragKind::Card(CardKind::Browser) => "Drop browser below chat",
            DragKind::Term | DragKind::Card(CardKind::Terminal) => "Drop terminal below chat",
            DragKind::Card(CardKind::Preview) => "Drop preview below chat",
            DragKind::Card(CardKind::Tools) => "Drop panel below chat",
            DragKind::PaneTab(..) => "Drop tab below chat",
            DragKind::PaneCard(_) => "Drop panel below chat",
            DragKind::None => "Drop below chat",
        };
        let mut out = Vec::new();
        // Bottom half: drop into Slot::Below.
        {
            let (sid_pt, sid_pc, sid_c, sid_t, sid_b) =
                (sid.to_owned(), sid.to_owned(), sid.to_owned(), sid.to_owned(), sid.to_owned());
            out.push(
                zone("drop-below-chat", label, IconName::PanelBottom)
                    .left(px(72.))
                    .right(px(72.))
                    .bottom(px(8.))
                    .h(relative(0.42))
                    .on_drop(cx.listener(move |this, d: &PaneTabDrag, _, cx| {
                        if d.sid == sid_pt {
                            this.drop_tab_to_slot(&d.sid, d.tab.clone(), Slot::Below, None, cx);
                        }
                    }))
                    .on_drop(cx.listener(move |this, d: &PaneCardDrag, _, cx| {
                        if d.sid == sid_pc {
                            this.drop_pane_to_slot(&d.sid, d.pane_id, Slot::Below, None, cx);
                        }
                    }))
                    .on_drop(cx.listener(move |this, d: &CardDrag, _, cx| {
                        if d.sid == sid_c {
                            this.move_card(&d.sid, d.kind, d.from, Slot::Below, None, cx);
                        }
                    }))
                    .on_drop(cx.listener(move |this, d: &TermDrag, _, cx| {
                        if d.sid == sid_t {
                            this.move_term(&d.sid, &d.pid, Slot::Below, None, cx);
                        }
                    }))
                    .on_drop(cx.listener(move |this, d: &BrowserDrag, _, cx| {
                        if d.sid == sid_b {
                            #[cfg(target_os = "macos")]
                            this.move_browser_tab(&d.sid, &d.name, Slot::Below, None, cx);
                            let _ = (this, cx);
                        }
                    }))
                    .into_any_element(),
            );
        }
        // Left edge: dock panel on the left of the chat.
        if mode != PanelMode::Left {
            let (sid_pt, sid_pc, sid_c, sid_t, sid_b) =
                (sid.to_owned(), sid.to_owned(), sid.to_owned(), sid.to_owned(), sid.to_owned());
            out.push(
                zone("drop-chat-left", "Left", IconName::PanelLeft)
                    .flex_col()
                    .top(px(CARD_BAR_H + 8.))
                    .bottom(px(8.))
                    .left(px(8.))
                    .w(px(56.))
                    .on_drop(cx.listener(move |this, d: &PaneTabDrag, _, cx| {
                        if d.sid == sid_pt {
                            this.drop_tab_to_slot(&d.sid, d.tab.clone(), Slot::Panel, Some(PanelMode::Left), cx);
                        }
                    }))
                    .on_drop(cx.listener(move |this, d: &PaneCardDrag, _, cx| {
                        if d.sid == sid_pc {
                            this.drop_pane_to_slot(&d.sid, d.pane_id, Slot::Panel, Some(PanelMode::Left), cx);
                        }
                    }))
                    .on_drop(cx.listener(move |this, d: &CardDrag, _, cx| {
                        if d.sid == sid_c {
                            this.move_card(&d.sid, d.kind, d.from, Slot::Panel, None, cx);
                            this.set_panel_mode(PanelMode::Left, cx);
                        }
                    }))
                    .on_drop(cx.listener(move |this, d: &TermDrag, _, cx| {
                        if d.sid == sid_t {
                            this.terminals.open.insert(d.sid.clone());
                            this.move_term(&d.sid, &d.pid, Slot::Panel, None, cx);
                            this.set_panel_mode(PanelMode::Left, cx);
                        }
                    }))
                    .on_drop(cx.listener(move |this, d: &BrowserDrag, _, cx| {
                        if d.sid == sid_b {
                            #[cfg(target_os = "macos")]
                            this.move_browser_tab(&d.sid, &d.name, Slot::Panel, None, cx);
                            this.set_panel_mode(PanelMode::Left, cx);
                        }
                    }))
                    .into_any_element(),
            );
        }
        // Right edge: dock panel on the right of the chat.
        if mode != PanelMode::Right {
            let (sid_pt, sid_pc, sid_c, sid_t, sid_b) =
                (sid.to_owned(), sid.to_owned(), sid.to_owned(), sid.to_owned(), sid.to_owned());
            out.push(
                zone("drop-chat-right", "Right", IconName::PanelRight)
                    .flex_col()
                    .top(px(CARD_BAR_H + 8.))
                    .bottom(px(8.))
                    .right(px(8.))
                    .w(px(56.))
                    .on_drop(cx.listener(move |this, d: &PaneTabDrag, _, cx| {
                        if d.sid == sid_pt {
                            this.drop_tab_to_slot(&d.sid, d.tab.clone(), Slot::Panel, Some(PanelMode::Right), cx);
                        }
                    }))
                    .on_drop(cx.listener(move |this, d: &PaneCardDrag, _, cx| {
                        if d.sid == sid_pc {
                            this.drop_pane_to_slot(&d.sid, d.pane_id, Slot::Panel, Some(PanelMode::Right), cx);
                        }
                    }))
                    .on_drop(cx.listener(move |this, d: &CardDrag, _, cx| {
                        if d.sid == sid_c {
                            this.move_card(&d.sid, d.kind, d.from, Slot::Panel, None, cx);
                            this.set_panel_mode(PanelMode::Right, cx);
                        }
                    }))
                    .on_drop(cx.listener(move |this, d: &TermDrag, _, cx| {
                        if d.sid == sid_t {
                            this.terminals.open.insert(d.sid.clone());
                            this.move_term(&d.sid, &d.pid, Slot::Panel, None, cx);
                            this.set_panel_mode(PanelMode::Right, cx);
                        }
                    }))
                    .on_drop(cx.listener(move |this, d: &BrowserDrag, _, cx| {
                        if d.sid == sid_b {
                            #[cfg(target_os = "macos")]
                            this.move_browser_tab(&d.sid, &d.name, Slot::Panel, None, cx);
                            this.set_panel_mode(PanelMode::Right, cx);
                        }
                    }))
                    .into_any_element(),
            );
        }
        out
    }

    // ── Arrangement menu ───────────────────────────────────────────────────

    fn layout_menu_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.dock.menu_open;
        div()
            .id("dock-layout-btn")
            .absolute()
            .top(px(10.))
            .right(px(9.))
            .size(px(26.))
            .rounded(px(7.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .when(open, |d| d.bg(theme::card_surface_2()))
            .hover(|s| s.bg(theme::card_surface_2()))
            .tooltip(|window, cx| Tooltip::new("Panel arrangement").build(window, cx))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(|this, _, _, cx| {
                this.dock.menu_open = !this.dock.menu_open;
                cx.notify();
            }))
            .child(icon(IconName::LayoutPanelLeft, 14., if open { theme::amber() } else { theme::ink_muted() }))
    }

    fn layout_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.dock.menu_open {
            return None;
        }
        let item = |id: &'static str, glyph: IconName, label: &'static str, mode: PanelMode, current: bool| {
            div()
                .id(id)
                .h(px(30.))
                .px(px(8.))
                .rounded(px(7.))
                .flex()
                .items_center()
                .gap(px(9.))
                .text_size(px(12.5))
                .text_color(if current { theme::ink() } else { theme::ink_2() })
                .cursor_pointer()
                .hover(|s| s.bg(theme::card_surface_2()))
                .child(icon(glyph, 14., if current { theme::amber() } else { theme::ink_muted() }))
                .child(div().flex_1().child(label))
                .when(current, |d| d.child(icon(IconName::Check, 13., theme::amber())))
                .on_click(cx.listener(move |this, _, _, cx| this.set_panel_mode(mode, cx)))
        };
        let m = self.dock.mode;
        let hide_shortcut = self.hide_shortcut_label();
        let hide_item = div()
            .id("dock-mode-hidden")
            .h(px(30.))
            .px(px(8.))
            .rounded(px(7.))
            .flex()
            .items_center()
            .gap(px(9.))
            .text_size(px(12.5))
            .text_color(if m == PanelMode::Hidden { theme::ink() } else { theme::ink_2() })
            .cursor_pointer()
            .hover(|s| s.bg(theme::card_surface_2()))
            .child(icon(IconName::EyeOff, 14., if m == PanelMode::Hidden { theme::amber() } else { theme::ink_muted() }))
            .child(div().flex_1().child("Hide"))
            .when_some(hide_shortcut, |d, sc| {
                d.child(ui::kbd(sc).text_size(px(10.5)).h(px(18.)).px(px(5.)).font_family(theme::FONT_MONO))
            })
            .on_click(cx.listener(|this, _, window, cx| this.hide_panel_action(window, cx)));
        Some(
            div()
                .id("dock-layout-menu")
                .occlude()
                .absolute()
                .top(px(40.))
                .right(px(8.))
                .w(px(190.))
                .p(px(5.))
                .rounded(px(10.))
                .bg(theme::card_surface())
                .border_1()
                .border_color(theme::card_line_2())
                .shadow_lg()
                .flex()
                .flex_col()
                .gap(px(1.))
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.dock.menu_open = false;
                    cx.notify();
                }))
                .child(item("dock-mode-left", IconName::PanelLeft, "Left", PanelMode::Left, m == PanelMode::Left))
                .child(item("dock-mode-right", IconName::PanelRight, "Right", PanelMode::Right, m == PanelMode::Right))
                .child(item("dock-mode-below", IconName::PanelBottom, "Below", PanelMode::Below, m == PanelMode::Below))
                .child(item("dock-mode-max", IconName::Maximize2, "Maximize", PanelMode::Max, m == PanelMode::Max))
                .child(hide_item)
                .into_any_element(),
        )
    }

    // ── Side rail and drawer ───────────────────────────────────────────────

    pub(crate) fn side_rail_visible(&self) -> bool {
        self.nav == NavView::Sessions && self.active.is_some()
    }

    pub(crate) fn open_tool(&mut self, tool: Tool, window: &mut Window, cx: &mut Context<Self>) {
        match tool {
            Tool::Explorer => {
                self.right.search_active = false;
                self.right.tab = Card::Files;
            }
            Tool::Search => {
                self.right.search_active = true;
                if let Some(i) = &self.right.search_input {
                    i.update(cx, |s, cx| s.focus(window, cx));
                }
            }
            Tool::Changes => {
                self.right.search_active = false;
                self.right.tab = Card::Changes;
                self.refresh_git(cx);
            }
        }
        self.right.collapsed = false;
        if self.dock.tools_slot.is_none() {
            if self.dock.tool.is_none() {
                self.dock.animate_to(1.);
            }
            self.dock.shown_tool = Some(tool);
        } else if self.dock.tools_slot == Some(Slot::Panel) {
            self.reveal_panel(cx);
        }
        self.dock.tool = Some(tool);
        cx.notify();
    }

    pub(crate) fn close_tool(&mut self, cx: &mut Context<Self>) {
        if self.dock.tool.take().is_some() {
            if self.dock.tools_slot.is_none() {
                self.dock.animate_to(0.);
            }
            cx.notify();
        }
    }

    /// The side rail at the window's right edge; opening a drawer tab widens
    /// it into the drawer card, which slides in from the right. Dropping a docked
    /// Tools card here returns it to the slide-out drawer.
    pub(crate) fn render_side_rail(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.side_rail_visible() {
            return None;
        }
        let p = if self.dock.tools_slot.is_some() { 0. } else { self.dock.tool_anim };
        let open_w = DRAWER_W + CARD_GAP + CARD_EDGE;
        let w = RAIL_W + (open_w - RAIL_W) * p;
        Some(
            div()
                .id("side-rail")
                .relative()
                .flex_none()
                .h_full()
                .w(px(w))
                .overflow_hidden()
                .drag_over::<CardDrag>(|s, d, _, _| {
                    if d.kind == CardKind::Tools {
                        s.bg(theme::alpha(theme::amber(), 0.12))
                    } else {
                        s
                    }
                })
                .drag_over::<PaneTabDrag>(|s, d, _, _| {
                    if d.tab == PaneTab::Tools {
                        s.bg(theme::alpha(theme::amber(), 0.12))
                    } else {
                        s
                    }
                })
                .on_drop(cx.listener(|this, d: &CardDrag, _, cx| {
                    if d.kind == CardKind::Tools {
                        this.set_tools_slot(None, cx);
                    }
                }))
                .on_drop(cx.listener(|this, d: &PaneTabDrag, _, cx| {
                    if d.tab == PaneTab::Tools {
                        this.set_tools_slot(None, cx);
                    }
                }))
                .when(p < 1., |d| d.child(self.rail_icons(1. - p, cx)))
                .when(p > 0., |d| d.children(self.render_tool_drawer(cx)))
                .into_any_element(),
        )
    }

    fn rail_icons(&self, opacity: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let sid = self.active.clone().unwrap_or_default();
        let shells = self.terminals.lists.get(&sid);
        let running = shells.is_some_and(|l| l.iter().any(|t| t.exit_code.is_none()));
        let term_on = self.terminals.open.contains(&sid) && self.dock.mode != PanelMode::Hidden;
        let tool = self.dock.tool;
        let changes = self.right.git.count();
        let btn = |id: &'static str, glyph: IconName, tip: &'static str, active: bool| {
            div()
                .id(id)
                .relative()
                .size(px(32.))
                .flex_none()
                .rounded(px(9.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .map(|d| if active { d.bg(theme::card_surface_2()) } else { d.hover(|s| s.bg(theme::alpha(theme::card_surface_2(), 0.7))) })
                .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
                .child(icon(glyph, 16., if active { theme::amber() } else { theme::ink_muted() }))
                .when(active, |d| d.child(div().absolute().left(px(-6.)).top(px(9.)).w(px(2.)).h(px(14.)).rounded_full().bg(theme::amber())))
        };
        div()
            .absolute()
            .top_0()
            .left_0()
            .bottom_0()
            .w(px(RAIL_W))
            .opacity(opacity)
            .py(px(4.))
            .flex()
            .flex_col()
            .items_center()
            .gap(px(6.))
            .child(
                btn("rail-terminal", IconName::SquareTerminal, "Terminal", term_on)
                    .when(running, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(6.))
                                .right(px(6.))
                                .size(px(6.))
                                .rounded_full()
                                .bg(theme::card_green())
                                .border_1()
                                .border_color(theme::base()),
                        )
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        if this.dock.mode == PanelMode::Hidden {
                            this.reveal_panel(cx);
                            if let Some(sid) = this.active.clone() {
                                if this.terminals.open.contains(&sid) {
                                    return;
                                }
                            }
                        }
                        this.toggle_terminals(window, cx);
                    })),
            )
            .child(btn("rail-explorer", IconName::FolderTree, "Explorer", tool == Some(Tool::Explorer)).on_click(cx.listener(|this, _, window, cx| this.open_tool(Tool::Explorer, window, cx))))
            .child(btn("rail-search", IconName::Search, "Search", tool == Some(Tool::Search)).on_click(cx.listener(|this, _, window, cx| this.open_tool(Tool::Search, window, cx))))
            .child(
                btn("rail-changes", IconName::GitBranch, "Changes", tool == Some(Tool::Changes))
                    .when(changes > 0, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(2.))
                                .right(px(1.))
                                .min_w(px(14.))
                                .h(px(14.))
                                .px(px(3.))
                                .rounded_full()
                                .bg(theme::amber())
                                .flex()
                                .items_center()
                                .justify_center()
                                .font_family(theme::FONT_MONO)
                                .text_size(px(8.5))
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme::rgb(0x0b0b0d))
                                .child(changes.to_string()),
                        )
                    })
                    .on_click(cx.listener(|this, _, window, cx| this.open_tool(Tool::Changes, window, cx))),
            )
            .child(div().w(px(18.)).h(px(1.)).my(px(2.)).bg(theme::card_line_2()))
            .child(btn("rail-add", IconName::Plus, "Add to panel", self.dock.spotlight.is_some()).on_click(cx.listener(|this, _, window, cx| this.open_spotlight(window, cx))))
            .child(div().flex_1())
            .child(btn("rail-settings", IconName::Settings, "Settings", false).on_click(cx.listener(|this, _, window, cx| {
                this.open_modal(crate::overlays::Modal::Settings, window, cx);
                cx.notify();
            })))
    }

    fn render_tools_card_inner(&self, sid: &str, slot: Option<Slot>, cx: &mut Context<Self>) -> Option<(Stateful<Div>, AnyElement)> {
        let tool = self.dock.tool.or(self.dock.shown_tool)?;
        let prefix = match slot {
            None => "drawer",
            Some(Slot::Panel) => "dpanel",
            Some(Slot::Below) => "dbelow",
        };
        let tab = |suffix: &'static str, glyph: IconName, label: &'static str, t: Tool| {
            let active = tool == t;
            ui::pill_tab(SharedString::from(format!("{prefix}-{suffix}")), active)
                .when(!active, |d| d.px(px(7.)))
                .child(icon(glyph, 14., if active { theme::amber() } else { theme::ink_muted() }))
                .when(active, |d| d.child(div().font_weight(FontWeight::MEDIUM).child(label)))
                .tooltip(move |window, cx| Tooltip::new(label).build(window, cx))
                .on_click(cx.listener(move |this, _, window, cx| this.open_tool(t, window, cx)))
        };
        let tool_label = match tool {
            Tool::Explorer => "Explorer",
            Tool::Search => "Search",
            Tool::Changes => "Changes",
        };
        let drag = PaneTabDrag {
            sid: sid.to_owned(),
            tab: PaneTab::Tools,
            label: tool_label.to_owned(),
            dot: theme::amber(),
        };
        let flag = self.dock.drag_kind.clone();
        let bar = div()
            .id(SharedString::from(format!("{prefix}-tools-bar")))
            .h(px(CARD_BAR_H))
            .flex_none()
            .px(px(9.))
            .flex()
            .items_center()
            .gap(px(3.))
            .cursor_grab()
            .on_drag(drag, move |d, _, _, cx| {
                flag.set(DragKind::PaneTab(0, 1));
                let (label, dot) = (d.label.clone(), d.dot);
                cx.new(move |_| DragGhost { label, dot })
            })
            .child(tab("explorer", IconName::FolderTree, "Explorer", Tool::Explorer))
            .child(tab("search", IconName::Search, "Search", Tool::Search))
            .child(tab("changes", IconName::GitBranch, "Changes", Tool::Changes))
            .child(div().flex_1())
            .when(slot.is_some(), |d| {
                d.child(
                    ui::bar_icon_button(SharedString::from(format!("{prefix}-undock")), IconName::PanelRight, true)
                        .tooltip(|window, cx| Tooltip::new("Move to side rail").build(window, cx))
                        .on_click(cx.listener(|this, _, _, cx| this.set_tools_slot(None, cx))),
                )
            })
            .child(
                ui::bar_icon_button(
                    SharedString::from(format!("{prefix}-collapse")),
                    if slot.is_some() { IconName::X } else { IconName::ChevronsRight },
                    true,
                )
                .tooltip(move |window, cx| Tooltip::new(if slot.is_some() { "Close panel" } else { "Collapse" }).build(window, cx))
                .on_click(cx.listener(|this, _, _, cx| this.close_tool(cx))),
            )
            .when(slot == Some(Slot::Panel), |d| d.child(div().w(px(30.)).flex_none()));
        let body = match tool {
            Tool::Search => self.render_search_card(cx).into_any_element(),
            Tool::Explorer => self.render_files_card(cx).into_any_element(),
            Tool::Changes => self.render_changes_card(cx).into_any_element(),
        };
        Some((bar, body))
    }

    fn render_tool_drawer(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let sid = self.active.as_deref().unwrap_or_default();
        let (bar, body) = self.render_tools_card_inner(sid, None, cx)?;
        Some(
            card(theme::card_bg())
                .id("tool-drawer")
                .absolute()
                .top_0()
                .bottom(px(0.))
                .right(px(CARD_EDGE))
                .w(px(DRAWER_W))
                .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                    if ev.keystroke.key == "escape" {
                        cx.stop_propagation();
                        this.close_tool(cx);
                    }
                }))
                .child(bar)
                .child(div().h(px(1.)).flex_none().bg(theme::card_line()))
                .child(div().flex_1().min_h_0().flex().flex_col().child(body))
                .into_any_element(),
        )
    }

    // ── Spotlight ──────────────────────────────────────────────────────────

    pub(crate) fn open_spotlight(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dock.spotlight.is_some() || self.active.is_none() {
            return;
        }
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Add to panel… type a URL or a command"));
        input.update(cx, |s, cx| s.focus(window, cx));
        self.dock.spotlight = Some(Spotlight { input, sel: 0 });
        cx.notify();
    }

    pub(crate) fn close_spotlight(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.dock.spotlight.take().is_some() {
            window.focus(&self.root_focus, cx);
            cx.notify();
        }
    }

    fn spotlight_choices(&self, cx: &App) -> Vec<Choice> {
        let q = self.dock.spotlight.as_ref().map(|s| s.input.read(cx).value().to_string()).unwrap_or_default();
        choices(&q, &self.dock.recents)
    }

    fn remember(&mut self, r: Recent) {
        self.dock.recents.retain(|x| *x != r);
        self.dock.recents.insert(0, r);
        self.dock.recents.truncate(MAX_RECENTS);
        let list: Vec<Value> = self
            .dock
            .recents
            .iter()
            .map(|r| match r {
                Recent::Url(u) => json!({"k": "url", "v": u}),
                Recent::Cmd(c) => json!({"k": "cmd", "v": c}),
            })
            .collect();
        self.layout.store(K_RECENTS, &Value::Array(list).to_string());
    }

    fn run_choice(&mut self, choice: Choice, window: &mut Window, cx: &mut Context<Self>) {
        self.close_spotlight(window, cx);
        let Some(s) = self.active_session() else { return };
        let (sid, cwd) = (s.id.clone(), if s.cwd.is_empty() { "/".to_owned() } else { s.cwd.clone() });
        self.reveal_panel(cx);
        match choice {
            Choice::Terminal => {
                self.create_terminal(sid, json!({"cwd": cwd}), cx);
                self.focus_terminal(window, cx);
            }
            Choice::RunCmd(c) | Choice::Recent(Recent::Cmd(c)) => {
                self.remember(Recent::Cmd(c.clone()));
                self.create_terminal(sid, json!({"cwd": cwd, "command": c}), cx);
                self.focus_terminal(window, cx);
            }
            Choice::Browser => self.open_browser_tab(&sid, "about:blank", cx),
            Choice::OpenUrl(u) | Choice::Recent(Recent::Url(u)) => {
                self.remember(Recent::Url(u.clone()));
                self.open_browser_tab(&sid, &u, cx);
            }
        }
        cx.notify();
    }

    /// A new browser tab in the session's panel, opened from this window.
    fn open_browser_tab(&mut self, sid: &str, url: &str, cx: &mut Context<Self>) {
        #[cfg(target_os = "macos")]
        {
            let url = crate::browser::normalize_url(url);
            let n = self.browsers.tabs_for(sid).count() + 1;
            let mut name = format!("tab-{n}");
            let mut k = n;
            while self.browsers.find(sid, &name).is_some() {
                k += 1;
                name = format!("tab-{k}");
            }
            let title = url.split("://").nth(1).unwrap_or(&url).split('/').next().unwrap_or("Browser").to_owned();
            let title = if url.starts_with("about:") { "New tab".to_owned() } else { title };
            self.on_browser_frame("open_browser", &json!({"sessionId": sid, "name": name, "url": url, "title": title}), cx);
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = (sid, url);
            cx.open_url(url);
        }
    }

    pub(crate) fn render_spotlight(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let sp = self.dock.spotlight.as_ref()?;
        let list = self.spotlight_choices(cx);
        let sel = sp.sel.min(list.len().saturating_sub(1));
        let mut rows = div().flex().flex_col().p(px(6.)).gap(px(1.));
        let mut recent_header = false;
        for (i, c) in list.iter().enumerate() {
            let (glyph, tint, title, hint): (IconName, Rgba, String, &'static str) = match c {
                Choice::OpenUrl(u) => (IconName::Globe, theme::card_blue(), format!("Open {u} in Browser"), "Browser"),
                Choice::RunCmd(cmd) => (IconName::SquareTerminal, theme::card_green(), format!("Run {cmd} in a new terminal"), "Terminal"),
                Choice::Terminal => (IconName::SquareTerminal, theme::card_green(), "Terminal".into(), "New shell in the session folder"),
                Choice::Browser => (IconName::Globe, theme::card_blue(), "Browser".into(), "New browser tab"),
                Choice::Recent(Recent::Url(u)) => (IconName::Globe, theme::card_blue(), u.clone(), "Browser"),
                Choice::Recent(Recent::Cmd(cmd)) => (IconName::SquareTerminal, theme::card_green(), cmd.clone(), "Terminal"),
            };
            if matches!(c, Choice::Recent(_)) && !recent_header {
                recent_header = true;
                rows = rows.child(
                    div()
                        .px(px(10.))
                        .pt(px(8.))
                        .pb(px(4.))
                        .text_size(px(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::ink_muted())
                        .child("RECENT"),
                );
            }
            let choice = c.clone();
            rows = rows.child(
                div()
                    .id(SharedString::from(format!("spot-{i}")))
                    .h(px(40.))
                    .px(px(10.))
                    .rounded(px(9.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .cursor_pointer()
                    .when(i == sel, |d| d.bg(theme::card_surface_2()))
                    .hover(|s| s.bg(theme::card_surface_2()))
                    .on_click(cx.listener(move |this, _, window, cx| this.run_choice(choice.clone(), window, cx)))
                    .child(
                        div()
                            .size(px(24.))
                            .flex_none()
                            .rounded(px(7.))
                            .bg(theme::alpha(tint, 0.15))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(glyph, 13., tint)),
                    )
                    .child(div().flex_1().min_w_0().truncate().text_size(px(13.)).text_color(theme::ink()).child(title))
                    .child(div().flex_none().text_size(px(11.)).text_color(theme::ink_muted()).child(hint))
                    .when(i == sel, |d| d.child(icon(IconName::CornerDownLeft, 12., theme::ink_muted()))),
            );
        }
        let count = list.len();
        let footer = div()
            .h(px(32.))
            .px(px(14.))
            .border_t_1()
            .border_color(theme::card_line())
            .flex()
            .items_center()
            .gap(px(14.))
            .text_size(px(11.))
            .text_color(theme::ink_muted())
            .child("↑↓ navigate")
            .child("↵ open")
            .child("esc close");
        Some(
            div()
                .id("spotlight")
                .absolute()
                .inset_0()
                .occlude()
                .bg(hsla(0., 0., 0., if theme::is_light() { 0.22 } else { 0.5 }))
                .flex()
                .flex_col()
                .items_center()
                .pt(relative(0.16))
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.close_spotlight(window, cx)))
                .child(
                    div()
                        .id("spotlight-box")
                        .w(px(560.))
                        .max_w(relative(0.9))
                        .rounded(px(14.))
                        .overflow_hidden()
                        .bg(theme::card_surface())
                        .border_1()
                        .border_color(theme::card_line_2())
                        .shadow(vec![BoxShadow {
                            color: hsla(0., 0., 0., 0.55),
                            offset: point(px(0.), px(18.)),
                            blur_radius: px(48.),
                            spread_radius: px(-8.),
                            inset: false,
                        }])
                        .flex()
                        .flex_col()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .capture_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                            let key = ev.keystroke.key.as_str();
                            match key {
                                "escape" => this.close_spotlight(window, cx),
                                "up" | "down" => {
                                    if let Some(sp) = this.dock.spotlight.as_mut() {
                                        let cur = sp.sel.min(count.saturating_sub(1));
                                        sp.sel = if key == "up" { cur.saturating_sub(1) } else { (cur + 1).min(count.saturating_sub(1)) };
                                    }
                                    cx.notify();
                                }
                                "enter" => {
                                    let list = this.spotlight_choices(cx);
                                    let sel = this.dock.spotlight.as_ref().map_or(0, |s| s.sel).min(list.len().saturating_sub(1));
                                    if let Some(c) = list.get(sel).cloned() {
                                        this.run_choice(c, window, cx);
                                    }
                                }
                                _ => {
                                    // Typing changes the list: back to its first row.
                                    if let Some(sp) = this.dock.spotlight.as_mut() {
                                        sp.sel = 0;
                                    }
                                    return;
                                }
                            }
                            cx.stop_propagation();
                        }))
                        .child(
                            div()
                                .h(px(52.))
                                .px(px(16.))
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .border_b_1()
                                .border_color(theme::card_line())
                                .child(icon(IconName::Plus, 16., theme::amber()))
                                .child(div().flex_1().min_w_0().child(Input::new(&sp.input).appearance(false).text_size(px(14.)))),
                        )
                        .child(rows)
                        .child(footer),
                )
                .into_any_element(),
        )
    }
}

#[cfg(feature = "snapshot")]
impl CodibyApp {
    /// Puts the dock in the state `CODIBY_SNAPSHOT_DOCK` names.
    pub(crate) fn snapshot_dock(&mut self, spec: &str, window: &mut Window, cx: &mut Context<Self>) {
        for part in spec.split(';').map(str::trim).filter(|p| !p.is_empty()) {
            let (k, v) = part.split_once('=').unwrap_or((part, ""));
            match k {
                "tool" => {
                    let t = match v {
                        "search" => Tool::Search,
                        "changes" => Tool::Changes,
                        _ => Tool::Explorer,
                    };
                    self.open_tool(t, window, cx);
                    self.dock.tool_anim = 1.;
                    self.dock.anim_start = None;
                }
                "mode" => self.set_panel_mode(PanelMode::from_key(v), cx),
                "menu" => self.dock.menu_open = true,
                "notebook" => {
                    if let Some(sid) = self.active.clone() {
                        self.open_notebook(&sid, cx);
                    }
                }
                "below" => {
                    if let Some(sid) = self.active.clone() {
                        if let Some(pid) = self.slot_active(&sid, Slot::Panel) {
                            self.move_term(&sid, &pid, Slot::Below, None, cx);
                        }
                    }
                }
                "spotlight" => {
                    self.open_spotlight(window, cx);
                    if let Some(sp) = &self.dock.spotlight {
                        let q = v.to_owned();
                        sp.input.update(cx, |s, cx| s.set_value(q, window, cx));
                    }
                }
                _ => {}
            }
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{CardKind, Choice, PanelMode, choices, decode_card_order, encode_card_order, looks_like_url, reorder_card_list};

    #[test]
    fn urls_and_commands_are_told_apart() {
        assert!(looks_like_url("https://example.com"));
        assert!(looks_like_url("localhost:3000"));
        assert!(looks_like_url("example.com/path"));
        assert!(!looks_like_url("npm run dev"));
        assert!(!looks_like_url("ls"));
        assert!(!looks_like_url("v1.2"));
    }

    #[test]
    fn first_choice_follows_the_query() {
        assert!(matches!(choices("", &[])[0], Choice::Terminal));
        assert!(matches!(&choices("example.com", &[])[0], Choice::OpenUrl(u) if u == "example.com"));
        assert!(matches!(&choices("npm test", &[])[0], Choice::RunCmd(c) if c == "npm test"));
    }

    #[test]
    fn mode_keys_round_trip() {
        for m in [PanelMode::Left, PanelMode::Right, PanelMode::Below, PanelMode::Max, PanelMode::Hidden] {
            assert_eq!(PanelMode::from_key(m.key()), m);
        }
    }

    #[test]
    fn card_order_round_trips_and_reorders_freely() {
        let mut order = decode_card_order("");
        assert_eq!(order, vec![CardKind::Preview, CardKind::Browser, CardKind::Terminal, CardKind::Tools]);

        // Move Terminal before Preview.
        reorder_card_list(&mut order, CardKind::Terminal, Some((CardKind::Preview, false)));
        assert_eq!(order, vec![CardKind::Terminal, CardKind::Preview, CardKind::Browser, CardKind::Tools]);

        // Move Preview after Browser.
        reorder_card_list(&mut order, CardKind::Preview, Some((CardKind::Browser, true)));
        assert_eq!(order, vec![CardKind::Terminal, CardKind::Browser, CardKind::Preview, CardKind::Tools]);

        let encoded = encode_card_order(&order);
        assert_eq!(decode_card_order(&encoded), order);
    }
}
