//! Terminal pane beside the chat (the web's expanded Terminals dock: tab
//! strip + xterm body), the collapsed "Terminals" bar under the composer,
//! and the inline bubble for `isTerminal` chat messages.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::emu::{self, CursorKind, Emu, Run};
use super::{LiveRef, TermInfo};
use crate::api::ChatMessage;
use crate::app::CodibyApp;
use crate::theme;
use crate::ui::icon;

// Colours the dock uses (Tailwind classes noted), local to this module.
fn violet_500() -> Rgba { rgb(0x8b5cf6) }
fn emerald_300() -> Rgba { rgb(0x5ee9b5) }
fn amber_400() -> Rgba { rgb(0xfbbf24) }
fn green_400() -> Rgba { rgb(0x4ade80) }
fn red_400() -> Rgba { rgb(0xf87171) }
/// Collapsed bar: `linear-gradient(180deg,#141519,#101113)`, flattened.
fn bar_bg() -> Rgba { rgb(0x121316) }

const FONT_SIZE: f32 = 12.;
/// xterm `lineHeight: 1.2` at 12px.
const LINE_HEIGHT: f32 = 14.4;
const PAD: f32 = 8.;

impl CodibyApp {
    /// The pane for the chat area's side slot, when this session has it open.
    pub(crate) fn render_terminal_pane(&mut self, sid: &str, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.ensure_terminals(sid, cx);
        if !self.terminals.open.contains(sid) {
            return None;
        }
        let shells = self.terminals.lists.get(sid).cloned().unwrap_or_default();
        let active = self.terminals.active.get(sid).cloned().filter(|a| shells.iter().any(|s| &s.proc_id == a));
        let focus = self.terminals.focus.get_or_insert_with(|| cx.focus_handle()).clone();
        let focused = focus.is_focused(window);

        let mut strip = div().id("term-tabs").flex().items_stretch().h_full().overflow_x_scroll();
        for sh in &shells {
            strip = strip.child(self.render_term_tab(sid, sh, active.as_deref() == Some(sh.proc_id.as_str()), cx));
        }
        let sid_new = sid.to_owned();
        let sid_hide = sid.to_owned();
        let header = div()
            .h(px(36.))
            .flex_none()
            .flex()
            .items_center()
            .border_b_1()
            .border_color(theme::border())
            .bg(theme::alpha(theme::surface(), 0.4))
            .child(strip)
            .child(
                div()
                    .ml_auto()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .px(px(6.))
                    .child(
                        tool_button("term-new", cx)
                            .px(px(8.))
                            .gap(px(4.))
                            .text_size(px(11.))
                            .text_color(theme::zinc_300())
                            .child(icon(IconName::Plus, 12., theme::zinc_300()))
                            .child("new")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let cwd = this.sessions.iter().find(|s| s.id == sid_new).map(|s| s.cwd.clone()).unwrap_or_default();
                                let cwd = if cwd.is_empty() { "/".to_owned() } else { cwd };
                                this.create_terminal(sid_new.clone(), serde_json::json!({"cwd": cwd}), cx);
                                this.focus_terminal(window, cx);
                            })),
                    )
                    .child(div().size(px(4.)).mx(px(6.)).rounded_full().bg(theme::zinc_700()))
                    .child(
                        tool_button("term-hide", cx)
                            .w(px(24.))
                            .justify_center()
                            .child(icon(IconName::PanelRightClose, 13., theme::zinc_400()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.terminals.open.remove(&sid_hide);
                                cx.notify();
                            })),
                    ),
            );

        let grid = self.terminals.grid.clone();
        let body = match active.and_then(|a| self.live_terminal(&a)) {
            Some(live) => self.render_term_body(live, focus, focused, cx).into_any_element(),
            None => {
                let sid_new = sid.to_owned();
                div()
                    .flex_1()
                    .relative()
                    .child(
                        canvas(|_, _, _| (), move |bounds, _, window, _| grid.set(Some(grid_size(bounds, window))))
                            .absolute()
                            .size_full(),
                    )
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(12.))
                    .text_size(px(12.))
                    .text_color(theme::zinc_500())
                    .child(if shells.is_empty() { "No terminals open." } else { "Select a terminal." })
                    .when(shells.is_empty(), |d| {
                        d.child(
                            div()
                                .id("term-empty-new")
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .px(px(10.))
                                .py(px(4.))
                                .rounded(px(6.))
                                .border_1()
                                .border_color(theme::alpha(violet_500(), 0.4))
                                .bg(theme::alpha(violet_500(), 0.1))
                                .text_size(px(11.5))
                                .text_color(rgb(0xddd6fe))
                                .cursor_pointer()
                                .hover(|s| s.bg(theme::alpha(violet_500(), 0.2)))
                                .child(icon(IconName::Plus, 12., rgb(0xddd6fe)))
                                .child("New shell")
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let cwd = this.sessions.iter().find(|s| s.id == sid_new).map(|s| s.cwd.clone()).unwrap_or_default();
                                    this.create_terminal(sid_new.clone(), serde_json::json!({"cwd": cwd}), cx);
                                    this.focus_terminal(window, cx);
                                })),
                        )
                    })
                    .into_any_element()
            }
        };

        Some(
            div()
                .size_full()
                .flex()
                .flex_col()
                .bg(emu::rgba(emu::BG))
                .border_t_2()
                .border_color(if focused { theme::alpha(theme::blue_400(), 0.6) } else { gpui_kit::transparent_black().into() })
                .child(header)
                .child(body)
                .into_any_element(),
        )
    }

    fn render_term_tab(&self, sid: &str, sh: &TermInfo, active: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let running = sh.exit_code.is_none();
        let dot = if running { theme::emerald_400() } else if sh.exit_code == Some(0) { theme::zinc_600() } else { red_400() };
        let name: String = sh.label().chars().take(24).collect();
        let (sid_a, pid_a) = (sid.to_owned(), sh.proc_id.clone());
        let (sid_x, pid_x) = (sid.to_owned(), sh.proc_id.clone());
        let group = SharedString::from(format!("term-tab-{}", sh.proc_id));
        div()
            .id(SharedString::from(format!("term-tab-{}", sh.proc_id)))
            .group(group.clone())
            .relative()
            .h_full()
            .max_w(px(220.))
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .cursor_pointer()
            .text_color(if active { theme::zinc_100() } else if running { theme::zinc_400() } else { theme::zinc_500() })
            .when(active, |d| d.bg(theme::alpha(violet_500(), 0.07)))
            .when(!active, |d| d.hover(|s| s.bg(theme::alpha(gpui_kit::white().into(), 0.02)).text_color(theme::zinc_100())))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.show_terminal(&sid_a, &pid_a, cx);
                this.focus_terminal(window, cx);
            }))
            .child(div().size(px(8.)).flex_none().rounded_full().bg(dot))
            .child(div().min_w_0().truncate().child(name))
            .child(
                div()
                    .id(SharedString::from(format!("term-kill-{}", sh.proc_id)))
                    .size(px(16.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .invisible()
                    .group_hover(group, |s| s.visible())
                    .when(active, |d| d.visible())
                    .hover(|s| s.bg(theme::alpha(red_400(), 0.1)))
                    .child(icon(IconName::X, 12., theme::zinc_500()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.kill_terminal(&sid_x, &pid_x, cx);
                    })),
            )
            .when(active, |d| d.child(div().absolute().bottom_0().left_0().right_0().h(px(2.)).bg(violet_500())))
    }

    fn render_term_body(&self, live: LiveRef, focus: FocusHandle, focused: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let (l_key, l_scroll, l_paint) = (live.clone(), live.clone(), live);
        let grid = self.terminals.grid.clone();
        let f = focus.clone();
        div()
            .id("term-body")
            .flex_1()
            .min_h_0()
            .relative()
            .key_context("Terminal")
            .track_focus(&focus)
            .on_mouse_down(MouseButton::Left, move |_, window, cx| window.focus(&f, cx))
            .on_key_down(cx.listener(move |_, ev: &KeyDownEvent, _, cx| {
                if terminal_key(&l_key, &ev.keystroke, cx) {
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .on_scroll(cx.listener(move |_, ev: &ScrollEvent, _, cx| {
                let dy = ev.delta.pixel_delta(px(LINE_HEIGHT)).y / px(LINE_HEIGHT);
                let lines = dy.round() as i32;
                if lines == 0 {
                    return;
                }
                let mut l = l_scroll.borrow_mut();
                let mode = l.emu.mode();
                // Full-screen programs get arrow keys, as xterm's alternate scroll does.
                if mode.contains(alacritty_terminal::term::TermMode::ALT_SCREEN) {
                    let app = mode.contains(alacritty_terminal::term::TermMode::APP_CURSOR);
                    let seq = match (lines > 0, app) {
                        (true, true) => "\x1bOA",
                        (true, false) => "\x1b[A",
                        (false, true) => "\x1bOB",
                        (false, false) => "\x1b[B",
                    };
                    l.send_input(&seq.repeat(lines.unsigned_abs() as usize));
                } else {
                    l.emu.scroll(lines);
                }
                cx.notify();
            }))
            .child(canvas(|_, _, _| (), move |bounds, _, window, cx| paint_terminal(&l_paint, &grid, bounds, focused, window, cx)).size_full())
    }

    /// The collapsed dock under the composer: shown while the session has
    /// terminals but the pane is closed.
    pub(crate) fn render_terminals_bar(&self, sid: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.terminals.open.contains(sid) {
            return None;
        }
        let shells = self.terminals.lists.get(sid).filter(|l| !l.is_empty())?;
        let running: Vec<&TermInfo> = shells.iter().filter(|s| s.exit_code.is_none()).collect();
        let idle = shells.len() - running.len();
        let summary = if idle > 0 { format!("{} running · {idle} idle", running.len()) } else { format!("{} running", running.len()) };
        let mut chips = div().flex().items_center().gap(px(6.)).ml(px(4.));
        for s in running.iter().rev().take(4).rev() {
            let label: String = s.label().chars().take(14).collect();
            chips = chips.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .px(px(6.))
                    .py(px(2.))
                    .rounded(px(4.))
                    .bg(theme::alpha(theme::emerald_500(), 0.1))
                    .border_1()
                    .border_color(theme::alpha(theme::emerald_500(), 0.3))
                    .font_family(theme::FONT_MONO)
                    .text_size(px(10.))
                    .text_color(emerald_300())
                    .child(div().size(px(4.)).rounded_full().bg(theme::emerald_400()))
                    .child(label),
            );
        }
        let sid_open = sid.to_owned();
        let sid_new = sid.to_owned();
        Some(
            div()
                .mx(px(6.))
                .mb(px(6.))
                .px(px(12.))
                .py(px(6.))
                .rounded(px(12.))
                .border_1()
                .border_color(theme::border())
                .bg(bar_bg())
                .flex()
                .items_center()
                .gap(px(10.))
                .child(
                    div()
                        .id("term-bar-open")
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let target = this
                                .terminals
                                .active
                                .get(&sid_open)
                                .cloned()
                                .or_else(|| this.terminals.lists.get(&sid_open).and_then(|l| l.last()).map(|t| t.proc_id.clone()));
                            match target {
                                Some(p) => this.show_terminal(&sid_open, &p, cx),
                                None => {
                                    this.terminals.open.insert(sid_open.clone());
                                }
                            }
                            this.focus_terminal(window, cx);
                            cx.notify();
                        }))
                        .child(icon(IconName::Terminal, 14., theme::emerald_400()))
                        .child(div().text_size(px(11.5)).font_weight(FontWeight::MEDIUM).text_color(theme::zinc_300()).child("Terminals"))
                        .child(div().font_family(theme::FONT_MONO).text_size(px(10.5)).text_color(theme::zinc_500()).child(summary))
                        .child(chips),
                )
                .child(
                    tool_button("term-bar-new", cx)
                        .px(px(8.))
                        .gap(px(4.))
                        .text_size(px(10.5))
                        .text_color(theme::zinc_300())
                        .child(icon(IconName::Plus, 12., theme::zinc_300()))
                        .child("new")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            let cwd = this.sessions.iter().find(|s| s.id == sid_new).map(|s| s.cwd.clone()).unwrap_or_default();
                            this.create_terminal(sid_new.clone(), serde_json::json!({"cwd": cwd}), cx);
                            this.focus_terminal(window, cx);
                        })),
                )
                .into_any_element(),
        )
    }
}

fn tool_button(id: &'static str, _cx: &mut Context<CodibyApp>) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(24.))
        .flex()
        .items_center()
        .rounded(px(4.))
        .cursor_pointer()
        .hover(|s| s.bg(theme::surface_light()))
}

/// Keys → `terminal_input`. Returns whether the terminal consumed the key.
fn terminal_key(live: &LiveRef, ks: &Keystroke, cx: &mut App) -> bool {
    let m = &ks.modifiers;
    let mut l = live.borrow_mut();
    if m.platform && ks.key == "v" {
        let text = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
        let bracketed = l.emu.mode().contains(alacritty_terminal::term::TermMode::BRACKETED_PASTE);
        l.emu.scroll_to_bottom();
        l.send_input(&emu::paste(&text, bracketed));
        return true;
    }
    let app_cursor = l.emu.mode().contains(alacritty_terminal::term::TermMode::APP_CURSOR);
    let Some(bytes) = emu::encode_key(&ks.key, ks.key_char.as_deref(), m.control, m.alt, m.shift, m.platform, app_cursor) else {
        return false;
    };
    l.emu.scroll_to_bottom();
    l.send_input(&bytes);
    true
}

fn mono(bold: bool, italic: bool) -> Font {
    let mut f = font(theme::FONT_MONO);
    if bold {
        f.weight = FontWeight::MEDIUM;
    }
    if italic {
        f.style = FontStyle::Italic;
    }
    f
}

fn text_run(r: &Run, color: Hsla) -> TextRun {
    TextRun {
        len: r.text.len(),
        font: mono(r.bold, r.italic),
        color: if r.dim { color.opacity(0.6) } else { color },
        background_color: None,
        underline: r.underline.then(|| UnderlineStyle { thickness: px(1.), color: Some(color), wavy: false }),
        strikethrough: r.strike.then(|| StrikethroughStyle { thickness: px(1.), color: Some(color) }),
    }
}

/// Paints the grid: fits it to `bounds` (resizing the PTY), then backgrounds,
/// glyphs and the cursor, one shaped line per styled run.
fn cell_width(window: &Window) -> Pixels {
    let font_id = window.text_system().resolve_font(&mono(false, false));
    window.text_system().advance(font_id, px(FONT_SIZE), 'm').map(|s| s.width).unwrap_or(px(7.2))
}

/// Columns × rows that fit `bounds` in the monospace cell.
fn grid_size(bounds: Bounds<Pixels>, window: &Window) -> (u16, u16) {
    let cols = (((bounds.size.width - px(2. * PAD)) / cell_width(window)).floor() as i32).clamp(2, 1000) as u16;
    let rows = (((bounds.size.height - px(2. * PAD)) / px(LINE_HEIGHT)).floor() as i32).clamp(1, 500) as u16;
    (cols, rows)
}

fn paint_terminal(live: &LiveRef, grid: &Rc<Cell<Option<(u16, u16)>>>, bounds: Bounds<Pixels>, focused: bool, window: &mut Window, cx: &mut App) {
    let size = px(FONT_SIZE);
    let line_h = px(LINE_HEIGHT);
    let cell_w = cell_width(window);
    let (cols, rows) = grid_size(bounds, window);
    grid.set(Some((cols, rows)));

    let mut l = live.borrow_mut();
    l.fit(cols, rows);
    let exited = l.exit_code.is_some();
    let grid = l.emu.rows();
    let cursor = if exited || l.emu.display_offset() > 0 { None } else { l.emu.cursor() };
    drop(l);

    window.paint_quad(fill(bounds, emu::hsla(emu::BG)));
    let origin = bounds.origin + point(px(PAD), px(PAD));
    let cell = |row: usize, col: usize, w: usize| {
        Bounds::new(origin + point(cell_w * col as f32, line_h * row as f32), gpui_kit::size(cell_w * w as f32, line_h))
    };
    for (i, runs) in grid.iter().enumerate() {
        for r in runs.iter().filter_map(|r| r.bg.map(|bg| (r, bg))) {
            window.paint_quad(fill(cell(i, r.0.col, r.0.width), emu::hsla(r.1)));
        }
    }
    let cursor_color = emu::hsla(emu::CURSOR);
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
            let mut color = emu::hsla(r.fg);
            if exited {
                color = color.opacity(0.85);
            }
            let line = window.text_system().shape_line(r.text.clone().into(), size, &[text_run(r, color)], None);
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
            let line = window.text_system().shape_line(run.text.clone().into(), size, &[text_run(&run, emu::hsla(emu::BG))], None);
            let _ = line.paint(cell(c.row, c.col, 1).origin, line_h, TextAlign::Left, None, window, cx);
        }
    }
}

// ── Inline chat bubble (`TerminalBubble` in MessageBubble.tsx) ─────────────

thread_local! {
    /// message id → (content length, emulated rows). Output only grows, so
    /// the length is enough to know when to re-run the emulator.
    static BUBBLES: RefCell<HashMap<String, (usize, Vec<Vec<Run>>)>> = RefCell::new(HashMap::new());
}

const BUBBLE_COLS: u16 = 160;
const BUBBLE_MAX_LINES: usize = 400;

fn bubble_rows(id: &str, content: &str) -> Vec<Vec<Run>> {
    BUBBLES.with(|cache| {
        let mut cache = cache.borrow_mut();
        if let Some((len, rows)) = cache.get(id) {
            if *len == content.len() {
                return rows.clone();
            }
        }
        // Piped (non-PTY) output has bare newlines; give them a carriage return.
        let text = content.replace("\r\n", "\n").replace('\n', "\r\n");
        let lines = text.matches('\n').count() + 1;
        let mut e = Emu::new(BUBBLE_COLS, lines.clamp(1, BUBBLE_MAX_LINES) as u16, 0);
        e.feed(text.as_bytes());
        let mut rows = e.rows();
        for r in &mut rows {
            while r.last().is_some_and(|x| x.bg.is_none() && x.text.trim().is_empty()) {
                r.pop();
            }
        }
        while rows.last().is_some_and(|r| r.is_empty()) {
            rows.pop();
        }
        cache.insert(id.to_owned(), (content.len(), rows.clone()));
        rows
    })
}

/// Agent-run terminals (`isManagedTerminal`) render inline; other
/// `isTerminal` history stays hidden, as in the web chat.
pub(crate) fn render_terminal_bubble(m: &ChatMessage) -> Option<AnyElement> {
    if !m.is_managed_terminal {
        return None;
    }
    let running = m.exit_code.is_none() && !m.terminal_exited;
    let code = m.exit_code.or(m.terminal_exit_code);
    let content = m.text();
    let command = m.terminal_command.clone().or_else(|| m.terminal_name.clone()).unwrap_or_default();
    let mut body = div()
        .id(SharedString::from(format!("term-bubble-{}", m.id)))
        .max_h(px(256.))
        .overflow_y_scroll()
        .px(px(12.))
        .py(px(8.))
        .font_family(theme::FONT_MONO)
        .text_size(px(12.))
        .line_height(relative(1.375))
        .text_color(theme::zinc_400());
    if content.is_empty() {
        body = body.child(div().text_size(px(11.)).text_color(theme::zinc_600()).child(if running { "Running..." } else { "" }));
    } else {
        for (i, runs) in bubble_rows(&m.id, &content).into_iter().enumerate() {
            let text: String = runs.iter().map(|r| r.text.as_str()).collect();
            if text.is_empty() {
                body = body.child(div().h(px(16.5)));
                continue;
            }
            let text_runs: Vec<TextRun> = runs
                .iter()
                .map(|r| {
                    let mut t = text_run(r, if r.fg == emu::FG { theme::zinc_400().into() } else { emu::hsla(r.fg) });
                    t.background_color = r.bg.map(emu::hsla);
                    t
                })
                .collect();
            body = body.child(div().id(("term-line", i)).child(StyledText::new(text).with_runs(text_runs)));
        }
    }
    Some(
        div()
            .py(px(4.))
            .child(
                div()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(theme::border_light())
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .px(px(12.))
                            .py(px(6.))
                            .bg(theme::surface_light())
                            .border_b_1()
                            .border_color(theme::border_light())
                            .child(icon(IconName::ChevronDown, 12., theme::zinc_500()))
                            .child(div().text_size(px(10.)).text_color(theme::zinc_500()).child("$"))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(theme::FONT_MONO)
                                    .text_size(px(12.))
                                    .text_color(theme::zinc_200())
                                    .child(command),
                            )
                            .when(running, |d| d.child(div().size(px(6.)).rounded_full().bg(amber_400())))
                            .when_some(code.filter(|_| !running), |d, c| {
                                d.child(
                                    div()
                                        .text_size(px(10.))
                                        .text_color(if c == 0 { green_400() } else { red_400() })
                                        .child(format!("exit {c}")),
                                )
                            }),
                    )
                    .child(body),
            )
            .into_any_element(),
    )
}
