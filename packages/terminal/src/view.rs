//! [`TerminalView`]: paints a [`Terminal`] and turns keys, mouse and wheel
//! into input, selection, scrolling or mouse reports. Several views may show
//! the same terminal (one per window); the grid follows the owner's size.

use std::cell::RefCell;
use std::rc::Rc;

use alacritty_terminal::index::Side;
use alacritty_terminal::term::TermMode;
use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::component::input::{Copy, Input, InputEvent, InputState, Paste, SelectAll};
use gpui_kit::*;

use crate::emu::{CursorKind, Run, SelectKind, Span};
use crate::keys::{encode_key, paste};
use crate::model::{FIND_LIMIT, Terminal};
use crate::mouse::{self, Action, Button, Mods};
use crate::theme::{TerminalTheme, hsla};

/// Where the grid was last painted, for turning pointer positions into cells.
#[derive(Clone, Copy)]
struct Layout {
    origin: Point<Pixels>,
    cell_w: Pixels,
    line_h: Pixels,
    cols: usize,
    rows: usize,
}

impl Layout {
    /// Cell under `pos`, clamped to the grid, and which half of it.
    fn cell(&self, pos: Point<Pixels>) -> (usize, usize, Side) {
        let x = (pos.x - self.origin.x) / self.cell_w;
        let y = (pos.y - self.origin.y) / self.line_h;
        let col = (x.max(0.) as usize).min(self.cols.saturating_sub(1));
        let row = (y.max(0.) as usize).min(self.rows.saturating_sub(1));
        let side = if x.fract() < 0.5 || x < 0. { Side::Left } else { Side::Right };
        (row, col, side)
    }
}

#[derive(Clone, PartialEq, Eq)]
struct HoveredLink {
    url: String,
    spans: Vec<Span>,
}

struct PressedLink {
    url: String,
    pos: Point<Pixels>,
    modifier_click: bool,
}

#[derive(Default)]
struct Pointer {
    layout: Option<Layout>,
    bounds: Option<Bounds<Pixels>>,
    /// A left-button drag is extending the selection.
    selecting: bool,
    /// Button held while the program is reporting the mouse.
    reported: Option<Button>,
    last_cell: Option<(usize, usize)>,
    /// Link currently highlighted under the pointer.
    hovered_link: Option<HoveredLink>,
    /// Link pressed on mouse-down, opened on a clean mouse-up.
    pressed_link: Option<PressedLink>,
    /// Sub-line wheel movement carried to the next event.
    wheel: f32,
}

pub struct TerminalView {
    terminal: Entity<Terminal>,
    theme: Rc<TerminalTheme>,
    focus: FocusHandle,
    find: Option<Entity<InputState>>,
    pointer: Rc<RefCell<Pointer>>,
    _subs: Vec<Subscription>,
}

impl Focusable for TerminalView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TerminalView {
    pub fn new(terminal: Entity<Terminal>, theme: TerminalTheme, cx: &mut Context<Self>) -> Self {
        let observe = cx.observe(&terminal, |_, _, cx| cx.notify());
        let id = cx.entity_id();
        let release = cx.on_release({
            let terminal = terminal.downgrade();
            move |_, cx| {
                if let Some(t) = terminal.upgrade() {
                    t.update(cx, |t, cx| t.release(id, cx));
                }
            }
        });
        Self {
            terminal,
            theme: Rc::new(theme),
            focus: cx.focus_handle(),
            find: None,
            pointer: Default::default(),
            _subs: vec![observe, release],
        }
    }

    pub fn terminal(&self) -> &Entity<Terminal> {
        &self.terminal
    }

    /// Returns the URL of any hyperlink or plain-text link under `pos` in window coordinates.
    pub fn link_at_point(&self, pos: Point<Pixels>, cx: &App) -> Option<String> {
        let p = self.pointer.borrow();
        let layout = p.layout?;
        if !p.bounds.is_some_and(|b| b.contains(&pos)) {
            return None;
        }
        let (row, col, _) = layout.cell(pos);
        self.terminal.read(cx).emu.link_at(row, col).map(|(url, _)| url)
    }

    pub fn set_theme(&mut self, theme: TerminalTheme, cx: &mut Context<Self>) {
        self.theme = Rc::new(theme);
        cx.notify();
    }

    /// Makes this view the one the grid size follows.
    pub fn claim(&mut self, cx: &mut Context<Self>) {
        let id = cx.entity_id();
        self.terminal.update(cx, |t, cx| t.claim(id, cx));
    }

    pub fn is_find_open(&self) -> bool {
        self.find.is_some()
    }

    /// Opens (or refocuses) the find bar.
    pub fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = match &self.find {
            Some(i) => i.clone(),
            None => {
                let input = cx.new(|cx| InputState::new(window, cx).placeholder("Find"));
                let query = self.terminal.read(cx).find_query().to_owned();
                if !query.is_empty() {
                    input.update(cx, |s, cx| s.set_value(query, window, cx));
                }
                let sub = cx.subscribe_in(&input, window, |this, input, ev: &InputEvent, _, cx| match ev {
                    InputEvent::Change => {
                        let q = input.read(cx).value().to_string();
                        this.terminal.update(cx, |t, cx| t.set_find_query(&q, cx));
                    }
                    InputEvent::PressEnter { shift, .. } => this.find_step(!*shift, cx),
                    _ => {}
                });
                self._subs.push(sub);
                self.find = Some(input.clone());
                input
            }
        };
        input.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    /// Opens the find bar on `query`.
    pub fn find(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_find(window, cx);
        if let Some(input) = &self.find {
            input.update(cx, |s, cx| s.set_value(query.to_owned(), window, cx));
        }
        self.terminal.update(cx, |t, cx| t.set_find_query(query, cx));
    }

    pub fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.take().is_some() {
            self.terminal.update(cx, |t, cx| t.clear_find(cx));
            window.focus(&self.focus, cx);
            cx.notify();
        }
    }

    /// Next match up (`older`) or down.
    pub fn find_step(&mut self, older: bool, cx: &mut Context<Self>) {
        self.terminal.update(cx, |t, cx| t.find_step(older, cx));
    }

    fn copy_selection(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(text) = self.terminal.read(cx).emu.selection_text() else {
            return false;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        #[cfg(not(target_os = "macos"))]
        self.terminal.update(cx, |t, cx| {
            t.emu.clear_selection();
            cx.notify();
        });
        true
    }

    fn paste_clipboard(&mut self, cx: &mut Context<Self>) {
        let text = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
        if text.is_empty() {
            return;
        }
        self.terminal.update(cx, |t, cx| {
            let bracketed = t.emu.mode().contains(TermMode::BRACKETED_PASTE);
            t.emu.clear_selection();
            t.input(&paste(&text, bracketed), cx);
        });
    }

    fn on_copy(&mut self, _: &Copy, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) {
            cx.propagate();
            return;
        }
        if self.copy_selection(cx) {
            return;
        }
        // On non-macOS, Root binds `ctrl-c` to `Copy`, so an empty selection must still send SIGINT.
        #[cfg(not(target_os = "macos"))]
        self.terminal.update(cx, |t, cx| t.input("\x03", cx));
    }

    fn on_paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) {
            cx.propagate();
            return;
        }
        self.paste_clipboard(cx);
    }

    fn on_select_all(&mut self, _: &SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) {
            cx.propagate();
            return;
        }
        self.terminal.update(cx, |t, cx| {
            t.emu.select_all();
            cx.notify();
        });
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // Keys typed into the find bar bubble through here; leave them be.
        if !self.focus.is_focused(window) {
            return;
        }
        let ks = &ev.keystroke;
        let m = ks.modifiers;
        #[cfg(target_os = "macos")]
        if m.platform {
            match ks.key.as_str() {
                "c" => {
                    self.copy_selection(cx);
                }
                "v" => self.paste_clipboard(cx),
                "a" => self.terminal.update(cx, |t, cx| {
                    t.emu.select_all();
                    cx.notify();
                }),
                "f" => self.open_find(window, cx),
                "g" if self.find.is_some() => self.find_step(!m.shift, cx),
                _ => return,
            }
            cx.stop_propagation();
            return;
        }
        #[cfg(not(target_os = "macos"))]
        if m.control && !m.alt && !m.platform {
            match ks.key.as_str() {
                "c" => {
                    if self.copy_selection(cx) {
                        cx.stop_propagation();
                        return;
                    } else if m.shift {
                        cx.stop_propagation();
                        return;
                    }
                    // No selection and plain Ctrl+C: fall through to send SIGINT (\x03).
                }
                "v" => {
                    self.paste_clipboard(cx);
                    cx.stop_propagation();
                    return;
                }
                "a" if m.shift => {
                    self.terminal.update(cx, |t, cx| {
                        t.emu.select_all();
                        cx.notify();
                    });
                    cx.stop_propagation();
                    return;
                }
                "f" => {
                    self.open_find(window, cx);
                    cx.stop_propagation();
                    return;
                }
                "g" if self.find.is_some() => {
                    self.find_step(!m.shift, cx);
                    cx.stop_propagation();
                    return;
                }
                _ => {}
            }
        }
        let handled = self.terminal.update(cx, |t, cx| {
            let app_cursor = t.emu.mode().contains(TermMode::APP_CURSOR);
            let Some(bytes) = encode_key(&ks.key, ks.key_char.as_deref(), m.control, m.alt, m.shift, m.platform, app_cursor)
            else {
                return false;
            };
            t.emu.clear_selection();
            t.input(&bytes, cx);
            true
        });
        if handled {
            cx.stop_propagation();
        }
    }

    fn on_modifiers_changed(&mut self, ev: &ModifiersChangedEvent, window: &mut Window, cx: &mut Context<Self>) {
        let pos = window.mouse_position();
        let next = {
            let p = self.pointer.borrow();
            let Some(layout) = p.layout else { return };
            if p.bounds.is_some_and(|b| b.contains(&pos)) {
                let t = self.terminal.read(cx);
                let reporting = mouse::reporting(t.emu.mode()) && t.exit_code().is_none();
                if !reporting || link_modifier(&ev.modifiers) {
                    let (row, col, _) = layout.cell(pos);
                    t.emu.link_at(row, col).map(|(url, spans)| HoveredLink { url, spans })
                } else {
                    None
                }
            } else {
                None
            }
        };
        let mut p = self.pointer.borrow_mut();
        if p.hovered_link != next {
            p.hovered_link = next;
            drop(p);
            cx.notify();
        }
    }

    fn on_mouse_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus, cx);
        let Some(layout) = self.pointer.borrow().layout else { return };
        let (row, col, side) = layout.cell(ev.position);
        let mode = self.terminal.read(cx).emu.mode();
        let exited = self.terminal.read(cx).exit_code().is_some();

        // Cmd+Click (macOS) / Ctrl+Click (other) opens links even in mouse-reporting programs.
        if ev.button == MouseButton::Left && link_modifier(&ev.modifiers) {
            if let Some((url, _)) = self.terminal.read(cx).emu.link_at(row, col) {
                let mut p = self.pointer.borrow_mut();
                p.pressed_link = Some(PressedLink { url, pos: ev.position, modifier_click: true });
                p.selecting = false;
                cx.stop_propagation();
                return;
            }
        }

        // Shift forces a selection even when the program wants the mouse.
        if mouse::reporting(mode) && !ev.modifiers.shift && !exited {
            let button = match ev.button {
                MouseButton::Left => Button::Left,
                MouseButton::Middle => Button::Middle,
                MouseButton::Right => Button::Right,
                _ => return,
            };
            if let Some(s) = mouse::encode(mode, button, Action::Press, col, row, mods(&ev.modifiers)) {
                self.terminal.update(cx, |t, cx| t.report(s, cx));
            }
            let mut p = self.pointer.borrow_mut();
            p.reported = Some(button);
            p.last_cell = Some((row, col));
            p.pressed_link = None;
            cx.stop_propagation();
            return;
        }
        if ev.button != MouseButton::Left {
            return;
        }
        let pressed_link = if ev.click_count == 1 {
            self.terminal
                .read(cx)
                .emu
                .link_at(row, col)
                .map(|(url, _)| PressedLink { url, pos: ev.position, modifier_click: false })
        } else {
            None
        };
        let kind = match ev.click_count {
            2 => SelectKind::Word,
            n if n >= 3 => SelectKind::Line,
            _ => SelectKind::Cell,
        };
        self.terminal.update(cx, |t, cx| {
            t.emu.start_selection(row, col, side, kind);
            cx.notify();
        });
        let mut p = self.pointer.borrow_mut();
        p.selecting = true;
        p.pressed_link = pressed_link;
    }

    fn on_scroll(&mut self, ev: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let line_h = px(self.theme.line_height);
        let lines = {
            let mut p = self.pointer.borrow_mut();
            p.hovered_link = None;
            p.wheel += ev.delta.pixel_delta(line_h).y / line_h;
            let whole = p.wheel.trunc();
            p.wheel -= whole;
            whole as i32
        };
        if lines == 0 {
            return;
        }
        let layout = self.pointer.borrow().layout;
        self.terminal.update(cx, |t, cx| {
            let mode = t.emu.mode();
            if mouse::reporting(mode) && !ev.modifiers.shift && t.exit_code().is_none() {
                let (row, col, _) = layout.map(|l| l.cell(ev.position)).unwrap_or((0, 0, Side::Left));
                let button = if lines > 0 { Button::WheelUp } else { Button::WheelDown };
                let mut out = String::new();
                for _ in 0..lines.unsigned_abs().min(10) {
                    out.extend(mouse::encode(mode, button, Action::Press, col, row, mods(&ev.modifiers)));
                }
                t.report(out, cx);
            } else if mode.contains(TermMode::ALT_SCREEN) {
                // Full-screen programs get arrow keys, as xterm's alternate scroll does.
                let app = mode.contains(TermMode::APP_CURSOR);
                let seq = match (lines > 0, app) {
                    (true, true) => "\x1bOA",
                    (true, false) => "\x1b[A",
                    (false, true) => "\x1bOB",
                    (false, false) => "\x1b[B",
                };
                t.input(&seq.repeat(lines.unsigned_abs() as usize), cx);
            } else {
                t.emu.scroll(lines);
                cx.notify();
            }
        });
    }

    fn render_find(&self, input: &Entity<InputState>, cx: &mut Context<Self>) -> AnyElement {
        let c = self.theme.chrome.clone();
        let (hover, muted) = (c.hover, c.muted);
        let (current, total) = self.terminal.read(cx).find_status();
        let has_query = !input.read(cx).value().is_empty();
        let status = match (current, total) {
            _ if !has_query => String::new(),
            (_, 0) => "No results".into(),
            (Some(i), n) if n >= FIND_LIMIT => format!("{i}/{n}+"),
            (Some(i), n) => format!("{i}/{n}"),
            (None, n) => format!("{n}"),
        };
        let button = |id: &'static str, icon: IconName| {
            div()
                .id(id)
                .size(px(22.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .child(Icon::new(icon).size(px(13.)).text_color(muted))
        };
        div()
            .id("terminal-find")
            .absolute()
            .top(px(6.))
            .right(px(10.))
            .w(px(300.))
            .h(px(32.))
            .pl(px(10.))
            .pr(px(4.))
            .flex()
            .items_center()
            .gap(px(4.))
            .rounded(px(6.))
            .border_1()
            .border_color(c.border)
            .bg(c.surface)
            .shadow_md()
            .font_family(c.font_family.clone())
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key == "escape" {
                    this.close_find(window, cx);
                    cx.stop_propagation();
                } else if ev.keystroke.modifiers.secondary(cx) && ev.keystroke.key == "g" {
                    this.find_step(!ev.keystroke.modifiers.shift, cx);
                    cx.stop_propagation();
                }
            }))
            .child(Icon::new(IconName::Search).size(px(12.)).text_color(c.muted))
            .child(div().flex_1().min_w_0().child(Input::new(input).appearance(false).text_size(px(12.)).text_color(c.text)))
            .child(div().flex_none().text_size(px(11.)).text_color(c.muted).child(status))
            .child(button("terminal-find-prev", IconName::ArrowUp).on_click(cx.listener(|this, _, _, cx| this.find_step(true, cx))))
            .child(button("terminal-find-next", IconName::ArrowDown).on_click(cx.listener(|this, _, _, cx| this.find_step(false, cx))))
            .child(button("terminal-find-close", IconName::X).on_click(cx.listener(|this, _, window, cx| this.close_find(window, cx))))
            .into_any_element()
    }
}

fn mods(m: &Modifiers) -> Mods {
    Mods { shift: m.shift, alt: m.alt, ctrl: m.control }
}

fn link_modifier(m: &Modifiers) -> bool {
    if cfg!(target_os = "macos") { m.platform } else { m.control }
}

impl Render for TerminalView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.find.is_some() {
            self.terminal.update(cx, |t, _| t.refresh_find());
        }
        let focused = self.focus.is_focused(window);
        let reporting = mouse::reporting(self.terminal.read(cx).emu.mode());
        let hovering_link = self.pointer.borrow().hovered_link.is_some();
        let find = self.find.clone().map(|i| self.render_find(&i, cx));
        let (terminal, theme, pointer, view_id, view) = (
            self.terminal.clone(),
            self.theme.clone(),
            self.pointer.clone(),
            cx.entity_id(),
            cx.weak_entity(),
        );
        div()
            .id("terminal")
            .size_full()
            .relative()
            .key_context("Terminal")
            .track_focus(&self.focus)
            .cursor(if hovering_link {
                CursorStyle::PointingHand
            } else if reporting {
                CursorStyle::Arrow
            } else {
                CursorStyle::IBeam
            })
            .on_action(cx.listener(Self::on_copy))
            .on_action(cx.listener(Self::on_paste))
            .on_action(cx.listener(Self::on_select_all))
            .on_key_down(cx.listener(Self::on_key))
            .on_modifiers_changed(cx.listener(Self::on_modifiers_changed))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::on_mouse_down))
            .on_mouse_down(MouseButton::Right, cx.listener(Self::on_mouse_down))
            .on_scroll(cx.listener(Self::on_scroll))
            .child(
                canvas(|_, _, _| (), move |bounds, _, window, cx| {
                    paint(&terminal, view_id, &view, &theme, &pointer, bounds, focused, window, cx)
                })
                .size_full(),
            )
            .children(find)
    }
}

pub(crate) fn mono(theme: &TerminalTheme, bold: bool, italic: bool) -> Font {
    let mut f = font(theme.font_family.clone());
    if bold {
        f.weight = theme.bold_weight;
    }
    if italic {
        f.style = FontStyle::Italic;
    }
    f
}

/// A shaped-text run for one styled stretch, in `color`.
pub fn text_run(r: &Run, color: Hsla, theme: &TerminalTheme) -> TextRun {
    TextRun {
        len: r.text.len(),
        font: mono(theme, r.bold, r.italic),
        color: if r.dim { color.opacity(0.6) } else { color },
        background_color: None,
        underline: r.underline.then(|| UnderlineStyle { thickness: px(1.), color: Some(color), wavy: false }),
        strikethrough: r.strike.then(|| StrikethroughStyle { thickness: px(1.), color: Some(color) }),
    }
}

/// Width of one monospace cell.
pub fn cell_width(theme: &TerminalTheme, window: &Window) -> Pixels {
    let font_id = window.text_system().resolve_font(&mono(theme, false, false));
    window
        .text_system()
        .advance(font_id, px(theme.font_size), 'm')
        .map(|s| s.width)
        .unwrap_or(px(theme.font_size * 0.6))
}

/// Columns × rows that fit `bounds` (padding included). `None` while the
/// bounds can't hold a 2×1 grid: a pane being laid out, collapsed or hidden
/// has no size worth telling the PTY.
pub fn grid_size(bounds: Bounds<Pixels>, theme: &TerminalTheme, window: &Window) -> Option<(u16, u16)> {
    let pad = px(2. * theme.padding);
    let cols = ((bounds.size.width - pad) / cell_width(theme, window)).floor();
    let rows = ((bounds.size.height - pad) / px(theme.line_height)).floor();
    if !(cols >= 2. && rows >= 1.) {
        return None;
    }
    Some((cols.min(1000.) as u16, rows.min(500.) as u16))
}

/// Fits the grid to `bounds` (when this view owns it), then paints
/// backgrounds, find matches, selection, cursor and glyphs, and listens for
/// the drag / release that may end outside the view.
#[allow(clippy::too_many_arguments)]
fn paint(
    terminal: &Entity<Terminal>,
    view_id: EntityId,
    view: &WeakEntity<TerminalView>,
    theme: &Rc<TerminalTheme>,
    pointer: &Rc<RefCell<Pointer>>,
    bounds: Bounds<Pixels>,
    focused: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let size = px(theme.font_size);
    let line_h = px(theme.line_height);
    let cell_w = cell_width(theme, window);
    if let Some((cols, rows)) = grid_size(bounds, theme, window) {
        terminal.update(cx, |t, cx| t.fit(view_id, cols, rows, cx));
    }

    let t = terminal.read(cx);
    let exited = t.exit_code().is_some();
    let grid = t.emu.rows(&theme.palette);
    let cursor = if exited || t.emu.display_offset() > 0 { None } else { t.emu.cursor() };
    let selection = t.emu.selection_spans();
    let (top, bottom) = (-(t.emu.display_offset() as i32), t.emu.rows as i32 - 1 - t.emu.display_offset() as i32);
    let mut matches = Vec::new();
    for (i, m) in t.find.matches.iter().enumerate() {
        if m.end().line.0 < top || m.start().line.0 > bottom {
            continue;
        }
        let current = t.find.current == Some(i);
        matches.extend(t.emu.visible_spans(m).into_iter().map(|s| (s, current)));
    }
    let (grid_cols, grid_rows) = (t.emu.cols as usize, t.emu.rows as usize);

    let origin = bounds.origin + point(px(theme.padding), px(theme.padding));
    let hovered_spans: Vec<Span> = {
        let mut p = pointer.borrow_mut();
        p.layout = Some(Layout { origin, cell_w, line_h, cols: grid_cols, rows: grid_rows });
        p.bounds = Some(bounds);
        p.hovered_link.as_ref().map(|h| h.spans.clone()).unwrap_or_default()
    };

    window.paint_quad(fill(bounds, hsla(theme.palette.background)));
    let cell = |row: usize, col: usize, w: usize| {
        Bounds::new(origin + point(cell_w * col as f32, line_h * row as f32), gpui_kit::size(cell_w * w as f32, line_h))
    };
    for (i, runs) in grid.iter().enumerate() {
        for r in runs.iter().filter_map(|r| r.bg.map(|bg| (r, bg))) {
            window.paint_quad(fill(cell(i, r.0.col, r.0.width), hsla(r.1)));
        }
    }
    for (s, current) in &matches {
        let color = if *current { theme.find_current } else { theme.find_match };
        window.paint_quad(fill(cell(s.row, s.start, s.end - s.start), color));
    }
    for s in &selection {
        window.paint_quad(fill(cell(s.row, s.start, s.end - s.start), theme.selection));
    }
    if !hovered_spans.is_empty() {
        let link_color = hsla(theme.palette.ansi[4]);
        for s in &hovered_spans {
            let b = cell(s.row, s.start, s.end - s.start);
            window.paint_quad(fill(
                Bounds::new(b.origin + point(px(0.), line_h - px(1.5)), gpui_kit::size(b.size.width, px(1.))),
                link_color,
            ));
        }
    }
    let cursor_color = hsla(theme.palette.cursor);
    if let Some(c) = &cursor {
        let b = cell(c.row, c.col, 1);
        match (c.kind, focused) {
            (CursorKind::Block, true) => window.paint_quad(fill(b, cursor_color)),
            (CursorKind::Beam, _) => window.paint_quad(fill(Bounds::new(b.origin, gpui_kit::size(px(1.5), line_h)), cursor_color)),
            (CursorKind::Underline, _) => window.paint_quad(fill(
                Bounds::new(b.origin + point(px(0.), line_h - px(1.5)), gpui_kit::size(cell_w, px(1.5))),
                cursor_color,
            )),
            _ => window.paint_quad(outline(b, cursor_color, BorderStyle::Solid)),
        }
    }
    for (i, runs) in grid.iter().enumerate() {
        for r in runs {
            if r.text.trim().is_empty() {
                continue;
            }
            let mut color = hsla(r.fg);
            if exited {
                color = color.opacity(0.85);
            }
            let line = window.text_system().shape_line(r.text.clone().into(), size, &[text_run(r, color, theme)], None);
            let _ = line.paint(cell(i, r.col, 1).origin, line_h, TextAlign::Left, None, window, cx);
        }
    }
    // The glyph under a solid block cursor flips to the background colour.
    if let Some(c) = cursor.filter(|c| c.kind == CursorKind::Block && focused) {
        let under = grid.get(c.row).and_then(|runs| {
            runs.iter().find(|r| c.col >= r.col && c.col < r.col + r.width).and_then(|r| {
                let ch = r.text.chars().nth(c.col - r.col)?;
                Some((ch, r.clone()))
            })
        });
        if let Some((ch, r)) = under.filter(|(ch, _)| !ch.is_whitespace()) {
            let run = Run { text: ch.to_string(), ..r };
            let line = window.text_system().shape_line(
                run.text.clone().into(),
                size,
                &[text_run(&run, hsla(theme.palette.background), theme)],
                None,
            );
            let _ = line.paint(cell(c.row, c.col, 1).origin, line_h, TextAlign::Left, None, window, cx);
        }
    }

    // Drags and releases are tracked window-wide: they often end outside.
    window.on_mouse_event({
        let (terminal, pointer, view) = (terminal.clone(), pointer.clone(), view.clone());
        move |ev: &MouseMoveEvent, phase, _, cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            let mut p = pointer.borrow_mut();
            let Some(layout) = p.layout else { return };
            let (row, col, side) = layout.cell(ev.position);
            if p.selecting && ev.pressed_button == Some(MouseButton::Left) {
                if let Some(pressed) = &p.pressed_link {
                    let moved = (ev.position.x - pressed.pos.x).abs() + (ev.position.y - pressed.pos.y).abs();
                    if moved >= px(4.) {
                        p.pressed_link = None;
                    }
                }
                terminal.update(cx, |t, cx| {
                    t.emu.update_selection(row, col, side);
                    cx.notify();
                });
                return;
            }
            let inside = bounds.contains(&ev.position);
            let t_read = terminal.read(cx);
            let mode = t_read.emu.mode();
            let exited = t_read.exit_code().is_some();
            if ev.pressed_button.is_none() {
                let next_hover = if inside && (!mouse::reporting(mode) || link_modifier(&ev.modifiers) || exited) {
                    t_read.emu.link_at(row, col).map(|(url, spans)| HoveredLink { url, spans })
                } else {
                    None
                };
                if p.hovered_link != next_hover {
                    p.hovered_link = next_hover;
                    let _ = view.update(cx, |_, cx| cx.notify());
                }
            }
            if !mouse::reporting(mode) || p.last_cell == Some((row, col)) {
                return;
            }
            let button = match p.reported {
                Some(b) => b,
                None if inside => Button::None,
                None => return,
            };
            if let Some(s) = mouse::encode(mode, button, Action::Motion, col, row, mods(&ev.modifiers)) {
                p.last_cell = Some((row, col));
                terminal.update(cx, |t, cx| t.report(s, cx));
            }
        }
    });
    window.on_mouse_event({
        let (terminal, pointer) = (terminal.clone(), pointer.clone());
        move |ev: &MouseUpEvent, phase, _, cx| {
            if phase != DispatchPhase::Bubble {
                return;
            }
            let mut p = pointer.borrow_mut();
            let pressed_link = p.pressed_link.take();
            if p.selecting {
                p.selecting = false;
                terminal.update(cx, |t, cx| {
                    if !t.emu.has_selection() {
                        t.emu.clear_selection();
                    }
                    cx.notify();
                });
            }
            if ev.button == MouseButton::Left {
                if let Some(pressed) = pressed_link {
                    let moved = (ev.position.x - pressed.pos.x).abs() + (ev.position.y - pressed.pos.y).abs();
                    let still_on_link = bounds.contains(&ev.position)
                        && p.layout.is_some_and(|l| {
                            let (r, c, _) = l.cell(ev.position);
                            terminal.read(cx).emu.link_at(r, c).is_some_and(|(u, _)| u == pressed.url)
                        });
                    if moved < px(4.) && still_on_link && (pressed.modifier_click || !terminal.read(cx).emu.has_selection()) {
                        cx.open_url(&pressed.url);
                    }
                }
            }
            if let Some(button) = p.reported.take() {
                let Some(layout) = p.layout else { return };
                let (row, col, _) = layout.cell(ev.position);
                let mode = terminal.read(cx).emu.mode();
                if let Some(s) = mouse::encode(mode, button, Action::Release, col, row, mods(&ev.modifiers)) {
                    terminal.update(cx, |t, cx| t.report(s, cx));
                }
                p.last_cell = None;
            }
        }
    });
}
