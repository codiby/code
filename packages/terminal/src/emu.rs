//! VT emulation on `alacritty_terminal`, the emulator Zed's terminal is
//! built on: grid, scrollback, alternate screen, cursor and modes. This file
//! turns its grid into styled runs for painting and adds the selection and
//! search operations the view needs, all in grid terms (row = visible row,
//! col = column) so they can be tested without a window.

use std::cell::RefCell;
use std::ops::RangeInclusive;
use std::rc::Rc;

use alacritty_terminal::event::{Event as TermEvent, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Direction, Line, Point, Side};
use alacritty_terminal::selection::{Selection, SelectionRange, SelectionType};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::search::{RegexIter, RegexSearch};
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor, Processor, Rgb};

use crate::theme::Palette;

pub use alacritty_terminal::index::Side as CellSide;
pub use alacritty_terminal::term::TermMode as Mode;

/// A match or selection in grid coordinates, scrollback included.
pub type GridRange = RangeInclusive<Point>;

fn to_u32(c: Rgb) -> u32 {
    (c.r as u32) << 16 | (c.g as u32) << 8 | c.b as u32
}

/// A cell colour, honouring OSC 4/10/11 overrides the program set. The bool
/// is "dim".
fn resolve(c: Color, colors: &alacritty_terminal::term::color::Colors, bold: bool, p: &Palette) -> (u32, bool) {
    match c {
        Color::Spec(rgb) => (to_u32(rgb), false),
        Color::Indexed(i) => {
            // Bold text in a base colour goes bright, as xterm.js draws it.
            let i = if bold && i < 8 { i + 8 } else { i };
            (colors[i as usize].map(to_u32).unwrap_or_else(|| p.indexed(i)), false)
        }
        Color::Named(n) => {
            let idx = n as usize;
            if let Some(o) = colors[idx] {
                return (to_u32(o), false);
            }
            match n {
                NamedColor::Foreground | NamedColor::BrightForeground => (p.foreground, false),
                NamedColor::Background => (p.background, false),
                NamedColor::Cursor => (p.cursor, false),
                NamedColor::DimForeground => (p.foreground, true),
                _ if idx < 16 => (p.indexed(if bold && idx < 8 { idx as u8 + 8 } else { idx as u8 }), false),
                // DimBlack … DimWhite follow Cursor (258) in the same order as 0–7.
                _ => (p.indexed((idx.saturating_sub(NamedColor::DimBlack as usize)) as u8 & 7), true),
            }
        }
    }
}

#[derive(Clone, Copy)]
struct Size {
    cols: usize,
    rows: usize,
}

impl Dimensions for Size {
    fn total_lines(&self) -> usize {
        self.rows
    }
    fn screen_lines(&self) -> usize {
        self.rows
    }
    fn columns(&self) -> usize {
        self.cols
    }
}

/// What feeding bytes produced besides grid changes.
#[derive(Clone, Debug, PartialEq)]
pub enum Output {
    /// Bytes for the PTY (cursor position reports, device attributes…).
    Reply(String),
    /// OSC 0/2 window title; `None` resets it.
    Title(Option<String>),
    Bell,
}

#[derive(Clone, Default)]
struct Listener(Rc<RefCell<Vec<Output>>>);

impl EventListener for Listener {
    fn send_event(&self, ev: TermEvent) {
        let out = match ev {
            TermEvent::PtyWrite(s) => Output::Reply(s),
            TermEvent::Title(t) => Output::Title(Some(t)),
            TermEvent::ResetTitle => Output::Title(None),
            TermEvent::Bell => Output::Bell,
            _ => return,
        };
        self.0.borrow_mut().push(out);
    }
}

/// One styled stretch of a row, all cells sharing colours and attributes.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub col: usize,
    /// Columns the run covers (a wide glyph counts two).
    pub width: usize,
    pub text: String,
    pub fg: u32,
    pub bg: Option<u32>,
    pub bold: bool,
    pub italic: bool,
    pub dim: bool,
    pub underline: bool,
    pub strike: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum CursorKind {
    Block,
    Underline,
    Beam,
    Hollow,
}

pub struct Cursor {
    pub row: usize,
    pub col: usize,
    pub kind: CursorKind,
}

/// Columns `start..end` of visible row `row`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub row: usize,
    pub start: usize,
    pub end: usize,
}

/// How a mouse press starts a selection: by cell, by word, by line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectKind {
    Cell,
    Word,
    Line,
}

pub struct Emu {
    term: Term<Listener>,
    parser: Processor,
    listener: Listener,
    pub cols: u16,
    pub rows: u16,
}

impl Emu {
    pub fn new(cols: u16, rows: u16, scrollback: usize) -> Self {
        let listener = Listener::default();
        let config = Config { scrolling_history: scrollback, ..Config::default() };
        let size = Size { cols: cols.max(2) as usize, rows: rows.max(1) as usize };
        Self { term: Term::new(config, &size, listener.clone()), parser: Processor::new(), listener, cols, rows }
    }

    /// Feeds PTY output; returns what the emulator wants to tell the host.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Output> {
        self.parser.advance(&mut self.term, bytes);
        std::mem::take(&mut *self.listener.0.borrow_mut())
    }

    /// Only the replies for the PTY, for hosts that ignore titles and bells.
    pub fn feed_replies(&mut self, bytes: &[u8]) -> Vec<String> {
        self.feed(bytes)
            .into_iter()
            .filter_map(|o| match o {
                Output::Reply(s) => Some(s),
                _ => None,
            })
            .collect()
    }

    /// Wipes everything (e.g. before the far end replays its buffer).
    pub fn reset(&mut self) {
        let scrollback = self.term.grid().history_size().max(10_000);
        *self = Emu::new(self.cols, self.rows, scrollback);
    }

    pub fn resize(&mut self, cols: u16, rows: u16) {
        if cols == self.cols && rows == self.rows {
            return;
        }
        let history = self.history_size();
        self.cols = cols;
        self.rows = rows;
        let size = Size { cols: cols.max(2) as usize, rows: rows.max(1) as usize };
        self.term.resize(size);
        self.unscroll_rewrap(history, size);
    }

    /// Narrowing rewraps long lines into more rows, and alacritty makes room
    /// for them by pushing the top of the screen into scrollback even when the
    /// screen is mostly empty below the cursor. Like xterm.js, keep those rows
    /// on screen while they fit: pull them back by growing the grid by that
    /// many rows (which takes them from scrollback) and shrinking it again
    /// (which drops the same number of blank rows from the bottom).
    fn unscroll_rewrap(&mut self, history_before: usize, size: Size) {
        let mode = *self.term.mode();
        if mode.contains(TermMode::ALT_SCREEN) || self.display_offset() != 0 {
            return;
        }
        let pushed = self.history_size().saturating_sub(history_before);
        if pushed == 0 {
            return;
        }
        let cursor = self.term.grid().cursor.point.line.0.max(0) as usize;
        let blank_below = (cursor + 1..size.rows).rev().take_while(|&r| self.line_is_blank(r as i32)).count();
        let n = pushed.min(blank_below);
        if n == 0 {
            return;
        }
        self.term.resize(Size { rows: size.rows + n, ..size });
        self.term.resize(size);
    }

    fn line_is_blank(&self, line: i32) -> bool {
        let grid = self.term.grid();
        (0..self.term.columns()).all(|c| {
            let cell = &grid[Point::new(Line(line), Column(c))];
            (cell.c == ' ' || cell.c == '\0') && cell.bg == Color::Named(NamedColor::Background)
        })
    }

    pub fn mode(&self) -> TermMode {
        *self.term.mode()
    }

    pub fn scroll(&mut self, lines: i32) {
        self.term.scroll_display(Scroll::Delta(lines));
    }

    pub fn scroll_to_bottom(&mut self) {
        self.term.scroll_display(Scroll::Bottom);
    }

    pub fn display_offset(&self) -> usize {
        self.term.grid().display_offset()
    }

    pub fn history_size(&self) -> usize {
        self.term.grid().history_size()
    }

    /// Visible rows as styled runs. Default-background stretches carry no `bg`.
    pub fn rows(&self, palette: &Palette) -> Vec<Vec<Run>> {
        let content = self.term.renderable_content();
        let colors = content.colors;
        let offset = content.display_offset as i32;
        let mut rows: Vec<Vec<Run>> = vec![Vec::new(); self.term.screen_lines()];
        for item in content.display_iter {
            let row = (item.point.line.0 + offset) as usize;
            let Some(out) = rows.get_mut(row) else { continue };
            let cell = &item.cell;
            let flags = cell.flags;
            if flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                continue;
            }
            let bold = flags.contains(Flags::BOLD);
            let (mut fg, dim_fg) = resolve(cell.fg, colors, bold, palette);
            let (mut bg, _) = resolve(cell.bg, colors, false, palette);
            if flags.contains(Flags::INVERSE) {
                std::mem::swap(&mut fg, &mut bg);
            }
            let hidden = flags.contains(Flags::HIDDEN);
            let wide = flags.contains(Flags::WIDE_CHAR);
            let mut run = Run {
                col: item.point.column.0,
                width: if wide { 2 } else { 1 },
                text: String::new(),
                fg,
                bg: (bg != palette.background).then_some(bg),
                bold,
                italic: flags.contains(Flags::ITALIC),
                dim: dim_fg || flags.contains(Flags::DIM),
                underline: flags.intersects(Flags::ALL_UNDERLINES),
                strike: flags.contains(Flags::STRIKEOUT),
            };
            let ch = if hidden || cell.c == '\0' { ' ' } else { cell.c };
            run.text.push(ch);
            if let Some(zw) = cell.zerowidth() {
                run.text.extend(zw);
            }
            // Wide glyphs stand alone so the next run starts on its own column.
            match out.last_mut() {
                Some(last)
                    if !wide
                        && last.width == last.text.chars().count()
                        && last.col + last.width == run.col
                        && same_style(last, &run) =>
                {
                    last.text.push_str(&run.text);
                    last.width += 1;
                }
                _ => out.push(run),
            }
        }
        rows
    }

    pub fn cursor(&self) -> Option<Cursor> {
        let content = self.term.renderable_content();
        if !content.mode.contains(TermMode::SHOW_CURSOR) {
            return None;
        }
        let kind = match content.cursor.shape {
            CursorShape::Block => CursorKind::Block,
            CursorShape::Underline => CursorKind::Underline,
            CursorShape::Beam => CursorKind::Beam,
            CursorShape::HollowBlock => CursorKind::Hollow,
            CursorShape::Hidden => return None,
        };
        let row = content.cursor.point.line.0 + content.display_offset as i32;
        (row >= 0 && (row as usize) < self.term.screen_lines()).then(|| Cursor {
            row: row as usize,
            col: content.cursor.point.column.0,
            kind,
        })
    }

    /// Plain text of a visible row, trailing blanks trimmed.
    pub fn row_text(&self, row: usize) -> String {
        let grid = self.term.grid();
        let line = Line(row as i32 - grid.display_offset() as i32);
        let mut s: String = (0..self.term.columns()).map(|c| grid[Point::new(line, Column(c))].c).collect();
        s.truncate(s.trim_end().len());
        s
    }

    /// The grid point under visible row / column.
    pub fn point(&self, row: usize, col: usize) -> Point {
        let row = row.min(self.term.screen_lines().saturating_sub(1));
        let col = col.min(self.term.columns().saturating_sub(1));
        Point::new(Line(row as i32 - self.display_offset() as i32), Column(col))
    }

    // ── Selection ──────────────────────────────────────────────────────────

    pub fn start_selection(&mut self, row: usize, col: usize, side: Side, kind: SelectKind) {
        let ty = match kind {
            SelectKind::Cell => SelectionType::Simple,
            SelectKind::Word => SelectionType::Semantic,
            SelectKind::Line => SelectionType::Lines,
        };
        let p = self.point(row, col);
        self.term.selection = Some(Selection::new(ty, p, side));
    }

    pub fn update_selection(&mut self, row: usize, col: usize, side: Side) {
        let p = self.point(row, col);
        if let Some(s) = self.term.selection.as_mut() {
            s.update(p, side);
        }
    }

    pub fn clear_selection(&mut self) {
        self.term.selection = None;
    }

    pub fn select_all(&mut self) {
        let top = Point::new(self.term.topmost_line(), Column(0));
        let bottom = Point::new(self.term.bottommost_line(), self.term.last_column());
        let mut s = Selection::new(SelectionType::Simple, top, Side::Left);
        s.update(bottom, Side::Right);
        self.term.selection = Some(s);
    }

    /// The selected range, `None` when nothing (or an empty range) is selected.
    pub fn selection_range(&self) -> Option<SelectionRange> {
        self.term.selection.as_ref().filter(|s| !s.is_empty()).and_then(|s| s.to_range(&self.term))
    }

    pub fn has_selection(&self) -> bool {
        self.selection_range().is_some()
    }

    pub fn selection_text(&self) -> Option<String> {
        self.selection_range()?;
        self.term.selection_to_string().filter(|s| !s.is_empty())
    }

    /// Visible parts of the selection.
    pub fn selection_spans(&self) -> Vec<Span> {
        match self.selection_range() {
            Some(r) if r.is_block => self
                .visible_spans(&(r.start..=r.end))
                .into_iter()
                .map(|s| Span { start: r.start.column.0, end: r.end.column.0 + 1, ..s })
                .collect(),
            Some(r) => self.visible_spans(&(r.start..=r.end)),
            None => Vec::new(),
        }
    }

    /// Clips a grid range to the visible rows.
    pub fn visible_spans(&self, range: &GridRange) -> Vec<Span> {
        let offset = self.display_offset() as i32;
        let screen = self.term.screen_lines() as i32;
        let cols = self.term.columns();
        let (start, end) = (range.start(), range.end());
        let mut out = Vec::new();
        for line in start.line.0.max(-offset)..=end.line.0.min(screen - 1 - offset) {
            let s = if line == start.line.0 { start.column.0 } else { 0 };
            let e = if line == end.line.0 { end.column.0 + 1 } else { cols };
            if e > s {
                out.push(Span { row: (line + offset) as usize, start: s, end: e.min(cols) });
            }
        }
        out
    }

    // ── Find ───────────────────────────────────────────────────────────────

    /// Every match of `query` (literal; case-insensitive unless it has a
    /// capital letter) in scrollback and screen, top to bottom, at most `limit`.
    pub fn find_all(&self, query: &str, limit: usize) -> Vec<GridRange> {
        if query.is_empty() {
            return Vec::new();
        }
        let Ok(mut regex) = RegexSearch::new(&escape_regex(query)) else { return Vec::new() };
        let start = Point::new(self.term.topmost_line(), Column(0));
        let end = Point::new(self.term.bottommost_line(), self.term.last_column());
        RegexIter::new(start, end, Direction::Right, &self.term, &mut regex).take(limit).collect()
    }

    /// Scrolls just enough to bring `p` into view.
    pub fn scroll_to(&mut self, p: Point) {
        self.term.scroll_to_point(p);
    }

    /// The OSC 8 hyperlink or plain-text URL under visible `(row, col)`, with
    /// its visible highlight spans.
    pub fn link_at(&self, row: usize, col: usize) -> Option<(String, Vec<Span>)> {
        let m = crate::links::find_link_at(&self.term, row, col)?;
        let spans = self.visible_spans(&(m.start..=m.end));
        (!spans.is_empty()).then_some((m.url, spans))
    }
}

fn same_style(a: &Run, b: &Run) -> bool {
    a.fg == b.fg
        && a.bg == b.bg
        && a.bold == b.bold
        && a.italic == b.italic
        && a.dim == b.dim
        && a.underline == b.underline
        && a.strike == b.strike
}

fn escape_regex(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if "\\.+*?()|[]{}^$#&-~".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p() -> Palette {
        Palette::default()
    }

    #[test]
    fn plain_text_and_cursor() {
        let mut e = Emu::new(20, 4, 100);
        e.feed(b"hello\r\nworld");
        assert_eq!(e.row_text(0), "hello");
        assert_eq!(e.row_text(1), "world");
        let c = e.cursor().unwrap();
        assert_eq!((c.row, c.col), (1, 5));
    }

    #[test]
    fn sgr_colours_make_runs() {
        let mut e = Emu::new(20, 2, 0);
        e.feed(b"\x1b[31mred\x1b[0m ok \x1b[1;32mB\x1b[0m\x1b[48;2;1;2;3mX");
        let rows = e.rows(&p());
        let r = &rows[0];
        assert_eq!(r[0].text, "red");
        assert_eq!(r[0].fg, p().ansi[1]);
        assert_eq!(r[1].text, " ok ");
        assert_eq!(r[1].fg, p().foreground);
        // Bold green draws bright.
        assert_eq!(r[2].text, "B");
        assert_eq!(r[2].fg, p().ansi[10]);
        assert!(r[2].bold);
        assert_eq!(r[3].bg, Some(0x010203));
    }

    #[test]
    fn alternate_screen_restores_primary() {
        let mut e = Emu::new(20, 3, 100);
        e.feed(b"prompt$ ");
        e.feed(b"\x1b[?1049h\x1b[H\x1b[2Jfullscreen");
        assert!(e.mode().contains(TermMode::ALT_SCREEN));
        assert_eq!(e.row_text(0), "fullscreen");
        e.feed(b"\x1b[?1049l");
        assert_eq!(e.row_text(0), "prompt$");
    }

    #[test]
    fn replies_titles_and_bells() {
        let mut e = Emu::new(20, 5, 0);
        assert_eq!(e.feed(b"ab\x1b[6n"), vec![Output::Reply("\x1b[1;3R".into())]);
        assert_eq!(e.feed(b"\x1b]2;vim notes\x07"), vec![Output::Title(Some("vim notes".into()))]);
        assert_eq!(e.feed(b"\x07"), vec![Output::Bell]);
    }

    #[test]
    fn resize_rewraps() {
        let mut e = Emu::new(10, 3, 100);
        e.resize(40, 10);
        assert_eq!((e.cols, e.rows), (40, 10));
        e.feed(b"0123456789abcdef");
        assert_eq!(e.row_text(0), "0123456789abcdef");
    }

    #[test]
    fn narrowing_rewraps_a_long_line_and_widening_joins_it() {
        let mut e = Emu::new(30, 6, 100);
        e.feed(b"$ echo\r\n0123456789abcdefghijklmnopqrst\r\n$ ");
        e.resize(10, 6);
        // The rewrapped rows stay on screen while there is room below, as
        // in xterm.js, instead of pushing the top into scrollback.
        assert_eq!(e.history_size(), 0);
        assert_eq!(e.row_text(0), "$ echo");
        assert_eq!(e.row_text(1), "0123456789");
        assert_eq!(e.row_text(2), "abcdefghij");
        assert_eq!(e.row_text(3), "klmnopqrst");
        let c = e.cursor().unwrap();
        assert_eq!((c.row, c.col), (4, 2));
        e.resize(30, 6);
        assert_eq!(e.history_size(), 0);
        assert_eq!(e.row_text(0), "$ echo");
        assert_eq!(e.row_text(1), "0123456789abcdefghijklmnopqrst");
        let c = e.cursor().unwrap();
        assert_eq!((c.row, c.col), (2, 2));
    }

    #[test]
    fn narrowing_a_full_screen_scrolls_what_no_longer_fits() {
        let mut e = Emu::new(20, 3, 100);
        e.feed(b"aaaaaaaaaaaaaaaaaaaa\r\nbbbb\r\n$ ");
        e.resize(10, 3);
        // No blank rows below the cursor: the top goes to scrollback.
        assert_eq!(e.history_size(), 1);
        assert_eq!(e.row_text(0), "aaaaaaaaaa");
        assert_eq!(e.row_text(1), "bbbb");
        assert_eq!(e.row_text(2), "$");
        let c = e.cursor().unwrap();
        assert_eq!((c.row, c.col), (2, 2));
    }

    #[test]
    fn narrowing_keeps_rows_the_program_drew_below_the_cursor() {
        let mut e = Emu::new(20, 4, 100);
        e.feed(b"aaaaaaaaaaaaaaaaaaaa\r\n\r\n\r\nstatus\x1b[2;1H");
        e.resize(10, 4);
        assert_eq!(e.row_text(3), "status");
    }

    #[test]
    fn alternate_screen_is_not_rewrapped() {
        let mut e = Emu::new(20, 4, 100);
        e.feed(b"\x1b[?1049h\x1b[Hfull screen app line");
        e.resize(10, 4);
        assert!(e.mode().contains(TermMode::ALT_SCREEN));
        assert_eq!(e.history_size(), 0);
        assert_eq!(e.row_text(0), "full scree");
        e.feed(b"\x1b[?1049l");
        let c = e.cursor().unwrap();
        assert_eq!(c.row, 0);
    }

    #[test]
    fn resize_keeps_scrollback() {
        let mut e = Emu::new(20, 3, 100);
        for i in 0..10 {
            e.feed(format!("line {i}\r\n").as_bytes());
        }
        let before = e.history_size();
        assert!(before > 0);
        e.resize(12, 3);
        e.resize(20, 6);
        e.select_all();
        let all = e.selection_text().unwrap();
        for i in 0..10 {
            assert!(all.contains(&format!("line {i}")), "line {i} lost: {all:?}");
        }
    }

    #[test]
    fn hides_cursor_on_request() {
        let mut e = Emu::new(10, 3, 0);
        e.feed(b"\x1b[?25l");
        assert!(e.cursor().is_none());
    }

    #[test]
    fn palette() {
        assert_eq!(p().indexed(1), 0xf87171);
        assert_eq!(p().indexed(16), 0x000000);
        assert_eq!(p().indexed(231), 0xffffff);
        assert_eq!(p().indexed(232), 0x080808);
    }

    #[test]
    fn drag_selection_copies_across_lines() {
        let mut e = Emu::new(20, 4, 100);
        e.feed(b"hello world\r\nsecond line");
        e.start_selection(0, 6, Side::Left, SelectKind::Cell);
        e.update_selection(1, 5, Side::Right);
        assert_eq!(e.selection_text().as_deref(), Some("world\nsecond"));
        assert_eq!(e.selection_spans(), vec![Span { row: 0, start: 6, end: 20 }, Span { row: 1, start: 0, end: 6 }]);
        e.clear_selection();
        assert!(!e.has_selection());
        assert!(e.selection_spans().is_empty());
    }

    #[test]
    fn click_without_drag_selects_nothing() {
        let mut e = Emu::new(20, 4, 100);
        e.feed(b"hello");
        e.start_selection(0, 1, Side::Left, SelectKind::Cell);
        assert!(e.selection_text().is_none());
    }

    #[test]
    fn double_click_selects_a_word() {
        let mut e = Emu::new(30, 2, 0);
        e.feed(b"git push origin main");
        e.start_selection(0, 11, Side::Left, SelectKind::Word);
        assert_eq!(e.selection_text().as_deref(), Some("origin"));
        e.start_selection(0, 2, Side::Left, SelectKind::Line);
        // A line selection carries its newline, as in other terminals.
        assert_eq!(e.selection_text().as_deref(), Some("git push origin main\n"));
    }

    #[test]
    fn select_all_covers_scrollback() {
        let mut e = Emu::new(10, 2, 100);
        e.feed(b"one\r\ntwo\r\nthree");
        e.select_all();
        assert_eq!(e.selection_text().as_deref(), Some("one\ntwo\nthree"));
    }

    #[test]
    fn find_reaches_scrollback_and_scrolls_to_it() {
        let mut e = Emu::new(20, 3, 100);
        e.feed(b"needle here\r\nb\r\nc\r\nd\r\nNeedle again");
        let all = e.find_all("needle", 100);
        assert_eq!(all.len(), 2, "smart case: lowercase query matches both");
        assert_eq!(e.find_all("Needle", 100).len(), 1, "a capital makes it case-sensitive");
        // The first match is in scrollback: not visible until scrolled to.
        assert!(e.visible_spans(&all[0]).is_empty());
        e.scroll_to(*all[0].start());
        assert_eq!(e.visible_spans(&all[0]), vec![Span { row: 0, start: 0, end: 6 }]);
        assert_eq!(e.row_text(0), "needle here");
    }

    #[test]
    fn find_is_literal() {
        let mut e = Emu::new(30, 2, 0);
        e.feed(b"a.b axb (x) [y]");
        assert_eq!(e.find_all("a.b", 10).len(), 1);
        assert_eq!(e.find_all("(x)", 10).len(), 1);
        assert_eq!(e.find_all("[y]", 10).len(), 1);
        assert!(e.find_all("", 10).is_empty());
    }
}
