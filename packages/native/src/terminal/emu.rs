//! VT emulation for a bridge PTY: bytes from `terminal_data` go through
//! `alacritty_terminal`, the same emulator Zed's GPUI terminal is built on.
//! It keeps the grid, scrollback, alternate screen, cursor and modes; this
//! file adds the palette (xterm theme of `InteractiveTerminalBubble.tsx`)
//! and the key → byte encoding xterm.js does in the web UI.

use std::cell::RefCell;
use std::rc::Rc;

use alacritty_terminal::event::{Event as TermEvent, EventListener};
use alacritty_terminal::grid::{Dimensions, Scroll};
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::{Config, Term, TermMode};
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor, Processor, Rgb};
use gpui_kit::{Hsla, Rgba, rgb};

// ── Colours (`DARK_TERM_THEME`) ─────────────────────────────────────────────

pub(crate) const BG: u32 = 0x0f1012;
pub(crate) const FG: u32 = 0xd4d4d4;
pub(crate) const CURSOR: u32 = 0xd4d4d4;
const ANSI: [u32; 16] = [
    0x1e1e1e, 0xf87171, 0x4ade80, 0xfbbf24, 0x60a5fa, 0xc084fc, 0x22d3ee, 0xd4d4d4, // normal
    0x71717a, 0xfca5a5, 0x86efac, 0xfde68a, 0x93c5fd, 0xd8b4fe, 0x67e8f9, 0xf4f4f5, // bright
];

fn to_u32(c: Rgb) -> u32 {
    (c.r as u32) << 16 | (c.g as u32) << 8 | c.b as u32
}

/// xterm's 256-colour table: the 16 themed colours, the 6×6×6 cube, 24 greys.
pub(crate) fn indexed(i: u8) -> u32 {
    match i {
        0..=15 => ANSI[i as usize],
        16..=231 => {
            let i = i - 16;
            let level = |v: u8| if v == 0 { 0 } else { 55 + v as u32 * 40 };
            level(i / 36) << 16 | level((i / 6) % 6) << 8 | level(i % 6)
        }
        _ => {
            let v = 8 + (i as u32 - 232) * 10;
            v << 16 | v << 8 | v
        }
    }
}

/// A cell colour, honouring OSC 4/10/11 overrides the program set.
fn resolve(c: Color, colors: &alacritty_terminal::term::color::Colors, bold: bool) -> (u32, bool) {
    match c {
        Color::Spec(rgb) => (to_u32(rgb), false),
        Color::Indexed(i) => {
            // Bold text in a base colour goes bright, as xterm.js draws it.
            let i = if bold && i < 8 { i + 8 } else { i };
            (colors[i as usize].map(to_u32).unwrap_or_else(|| indexed(i)), false)
        }
        Color::Named(n) => {
            let idx = n as usize;
            if let Some(o) = colors[idx] {
                return (to_u32(o), false);
            }
            match n {
                NamedColor::Foreground | NamedColor::BrightForeground => (FG, false),
                NamedColor::Background => (BG, false),
                NamedColor::Cursor => (CURSOR, false),
                NamedColor::DimForeground => (FG, true),
                _ if idx < 16 => (indexed(if bold && idx < 8 { idx as u8 + 8 } else { idx as u8 }), false),
                // DimBlack … DimWhite follow Cursor (258) in the same order as 0–7.
                _ => (indexed((idx.saturating_sub(NamedColor::DimBlack as usize)) as u8 & 7), true),
            }
        }
    }
}

pub(crate) fn hsla(c: u32) -> Hsla {
    Hsla::from(rgb(c))
}

pub(crate) fn rgba(c: u32) -> Rgba {
    rgb(c)
}

// ── Emulator ────────────────────────────────────────────────────────────────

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

/// Collects what the emulator wants written back to the PTY (cursor
/// position reports, device attributes…): they go out as `terminal_input`.
#[derive(Clone, Default)]
struct Replies(Rc<RefCell<Vec<String>>>);

impl EventListener for Replies {
    fn send_event(&self, ev: TermEvent) {
        if let TermEvent::PtyWrite(s) = ev {
            self.0.borrow_mut().push(s);
        }
    }
}

/// One styled stretch of a row, all cells sharing colours and attributes.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Run {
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
pub(crate) enum CursorKind {
    Block,
    Underline,
    Beam,
    Hollow,
}

pub(crate) struct Cursor {
    pub row: usize,
    pub col: usize,
    pub kind: CursorKind,
}

pub(crate) struct Emu {
    term: Term<Replies>,
    parser: Processor,
    replies: Replies,
    pub(crate) cols: u16,
    pub(crate) rows: u16,
}

impl Emu {
    pub(crate) fn new(cols: u16, rows: u16, scrollback: usize) -> Self {
        let replies = Replies::default();
        let config = Config { scrolling_history: scrollback, ..Config::default() };
        let size = Size { cols: cols.max(2) as usize, rows: rows.max(1) as usize };
        Self { term: Term::new(config, &size, replies.clone()), parser: Processor::new(), replies, cols, rows }
    }

    /// Feeds PTY output; returns the replies the emulator generated.
    pub(crate) fn feed(&mut self, bytes: &[u8]) -> Vec<String> {
        self.parser.advance(&mut self.term, bytes);
        std::mem::take(&mut *self.replies.0.borrow_mut())
    }

    /// `terminal_reset`: wipe everything before the server replays the buffer.
    pub(crate) fn reset(&mut self) {
        let scrollback = self.term.grid().history_size().max(10_000);
        *self = Emu::new(self.cols, self.rows, scrollback);
    }

    pub(crate) fn resize(&mut self, cols: u16, rows: u16) {
        if cols == self.cols && rows == self.rows {
            return;
        }
        self.cols = cols;
        self.rows = rows;
        self.term.resize(Size { cols: cols.max(2) as usize, rows: rows.max(1) as usize });
    }

    pub(crate) fn mode(&self) -> TermMode {
        *self.term.mode()
    }

    pub(crate) fn scroll(&mut self, lines: i32) {
        self.term.scroll_display(Scroll::Delta(lines));
    }

    pub(crate) fn scroll_to_bottom(&mut self) {
        self.term.scroll_display(Scroll::Bottom);
    }

    pub(crate) fn display_offset(&self) -> usize {
        self.term.grid().display_offset()
    }

    /// Visible rows as styled runs. Default-background stretches carry no `bg`.
    pub(crate) fn rows(&self) -> Vec<Vec<Run>> {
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
            let (mut fg, dim_fg) = resolve(cell.fg, colors, bold);
            let (mut bg, _) = resolve(cell.bg, colors, false);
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
                bg: (bg != BG).then_some(bg),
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

    pub(crate) fn cursor(&self) -> Option<Cursor> {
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

    /// Plain text of a visible row, trailing blanks trimmed. For tests.
    #[allow(dead_code)]
    pub(crate) fn row_text(&self, row: usize) -> String {
        let grid = self.term.grid();
        let line = Line(row as i32 - grid.display_offset() as i32);
        let mut s: String = (0..self.term.columns()).map(|c| grid[Point::new(line, Column(c))].c).collect();
        s.truncate(s.trim_end().len());
        s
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

// ── Keys ────────────────────────────────────────────────────────────────────

/// The bytes xterm sends for a key press. `key` / `key_char` are GPUI's
/// `Keystroke` fields; `None` means the terminal does not handle it (⌘
/// shortcuts stay with the app).
pub(crate) fn encode_key(
    key: &str,
    key_char: Option<&str>,
    ctrl: bool,
    alt: bool,
    shift: bool,
    cmd: bool,
    app_cursor: bool,
) -> Option<String> {
    if cmd {
        return None;
    }
    let m = 1 + shift as u8 + 2 * alt as u8 + 4 * ctrl as u8;
    let esc = |s: &str| format!("\x1b{s}");
    // CSI with a modifier parameter when any modifier is held.
    let cursor_key = |c: char| {
        if m > 1 {
            format!("\x1b[1;{m}{c}")
        } else if app_cursor {
            format!("\x1bO{c}")
        } else {
            format!("\x1b[{c}")
        }
    };
    let tilde = |n: u8| if m > 1 { format!("\x1b[{n};{m}~") } else { format!("\x1b[{n}~") };
    let s = match key {
        "enter" => if alt { esc("\r") } else { "\r".into() },
        "backspace" => match (ctrl, alt) {
            (true, _) => "\x08".into(),
            (_, true) => esc("\x7f"),
            _ => "\x7f".into(),
        },
        "tab" => if shift { "\x1b[Z".into() } else { "\t".into() },
        "escape" => "\x1b".into(),
        "up" => cursor_key('A'),
        "down" => cursor_key('B'),
        "right" => cursor_key('C'),
        "left" => cursor_key('D'),
        "home" => cursor_key('H'),
        "end" => cursor_key('F'),
        "insert" => tilde(2),
        "delete" => tilde(3),
        "pageup" => tilde(5),
        "pagedown" => tilde(6),
        "f1" => if m > 1 { format!("\x1b[1;{m}P") } else { "\x1bOP".into() },
        "f2" => if m > 1 { format!("\x1b[1;{m}Q") } else { "\x1bOQ".into() },
        "f3" => if m > 1 { format!("\x1b[1;{m}R") } else { "\x1bOR".into() },
        "f4" => if m > 1 { format!("\x1b[1;{m}S") } else { "\x1bOS".into() },
        "f5" => tilde(15),
        "f6" => tilde(17),
        "f7" => tilde(18),
        "f8" => tilde(19),
        "f9" => tilde(20),
        "f10" => tilde(21),
        "f11" => tilde(23),
        "f12" => tilde(24),
        "space" if ctrl => "\0".into(),
        "space" => if alt { esc(" ") } else { " ".into() },
        k if ctrl => {
            let c = k.chars().next().filter(|_| k.chars().count() == 1)?;
            let b = match c.to_ascii_lowercase() {
                c @ 'a'..='z' => c as u8 - b'a' + 1,
                '@' | '2' => 0,
                '[' | '3' => 0x1b,
                '\\' | '4' => 0x1c,
                ']' | '5' => 0x1d,
                '^' | '6' => 0x1e,
                '_' | '-' | '7' => 0x1f,
                '/' => 0x1f,
                '8' | '?' => 0x7f,
                _ => return None,
            };
            let s = (b as char).to_string();
            if alt { esc(&s) } else { s }
        }
        // Option composes a character on macOS (xterm.js's default, no meta).
        _ => match key_char {
            Some(c) if !c.is_empty() => c.to_owned(),
            _ if alt && key.chars().count() == 1 => esc(key),
            _ => return None,
        },
    };
    Some(s)
}

/// Wraps pasted text in bracketed-paste markers when the program asked for them.
pub(crate) fn paste(text: &str, bracketed: bool) -> String {
    let text = text.replace("\r\n", "\r").replace('\n', "\r");
    if bracketed { format!("\x1b[200~{text}\x1b[201~") } else { text }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let rows = e.rows();
        let r = &rows[0];
        assert_eq!(r[0].text, "red");
        assert_eq!(r[0].fg, ANSI[1]);
        assert_eq!(r[1].text, " ok ");
        assert_eq!(r[1].fg, FG);
        // Bold green draws bright.
        assert_eq!(r[2].text, "B");
        assert_eq!(r[2].fg, ANSI[10]);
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
    fn cursor_position_report_is_replied() {
        let mut e = Emu::new(20, 5, 0);
        let out = e.feed(b"ab\x1b[6n");
        assert_eq!(out, vec!["\x1b[1;3R".to_string()]);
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
    fn hides_cursor_on_request() {
        let mut e = Emu::new(10, 3, 0);
        e.feed(b"\x1b[?25l");
        assert!(e.cursor().is_none());
    }

    #[test]
    fn palette() {
        assert_eq!(indexed(1), 0xf87171);
        assert_eq!(indexed(16), 0x000000);
        assert_eq!(indexed(231), 0xffffff);
        assert_eq!(indexed(232), 0x080808);
    }

    #[test]
    fn keys() {
        let k = |key: &str, ch: Option<&str>, ctrl, alt, shift| encode_key(key, ch, ctrl, alt, shift, false, false);
        assert_eq!(k("enter", None, false, false, false).as_deref(), Some("\r"));
        assert_eq!(k("backspace", None, false, false, false).as_deref(), Some("\x7f"));
        assert_eq!(k("tab", None, false, false, false).as_deref(), Some("\t"));
        assert_eq!(k("tab", None, false, false, true).as_deref(), Some("\x1b[Z"));
        assert_eq!(k("c", Some("c"), true, false, false).as_deref(), Some("\x03"));
        assert_eq!(k("d", Some("d"), true, false, false).as_deref(), Some("\x04"));
        assert_eq!(k("up", None, false, false, false).as_deref(), Some("\x1b[A"));
        assert_eq!(k("left", None, true, false, false).as_deref(), Some("\x1b[1;5D"));
        assert_eq!(k("a", Some("A"), false, false, true).as_deref(), Some("A"));
        assert_eq!(k("delete", None, false, false, false).as_deref(), Some("\x1b[3~"));
        assert_eq!(encode_key("up", None, false, false, false, false, true).as_deref(), Some("\x1bOA"));
        assert_eq!(encode_key("v", Some("v"), false, false, false, true, false), None);
        assert_eq!(paste("a\nb", true), "\x1b[200~a\rb\x1b[201~");
    }
}
