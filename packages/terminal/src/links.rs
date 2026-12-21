//! Link detection for terminal grids: OSC 8 hyperlinks and plain-text URLs,
//! including URLs soft-wrapped across multiple rows (`Flags::WRAPLINE`).

use std::ops::Range;

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::Flags;
use alacritty_terminal::term::Term;

/// A hyperlink located on the terminal grid (inclusive start/end cells).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinkMatch {
    pub url: String,
    pub start: Point,
    pub end: Point,
}

/// Returns the OSC 8 hyperlink or plain-text URL covering visible `(row, col)`.
pub(crate) fn find_link_at<T>(term: &Term<T>, row: usize, col: usize) -> Option<LinkMatch> {
    let screen_lines = term.screen_lines();
    let cols = term.columns();
    if row >= screen_lines || col >= cols {
        return None;
    }
    let grid = term.grid();
    let line = Line(row as i32 - grid.display_offset() as i32);
    let mut point = Point::new(line, Column(col));

    // If the pointer is on the trailing spacer of a wide glyph, step left onto the glyph.
    if grid[point].flags.contains(Flags::WIDE_CHAR_SPACER) && col > 0 {
        point.column = Column(col - 1);
    }

    if let Some(hl) = grid[point].hyperlink() {
        return Some(expand_osc8(term, point, hl.id(), hl.uri()));
    }

    find_url_at(term, point)
}

/// Expands an OSC 8 hyperlink across contiguous cells sharing `id` (or `uri`),
/// following soft-wrapped lines.
fn expand_osc8<T>(term: &Term<T>, origin: Point, id: &str, uri: &str) -> LinkMatch {
    let grid = term.grid();
    let cols = term.columns();
    let topmost = term.topmost_line();
    let bottommost = term.bottommost_line();

    let matches_hl = |p: Point| {
        grid[p]
            .hyperlink()
            .is_some_and(|h| h.id() == id && h.uri() == uri)
    };

    let mut start = origin;
    loop {
        let prev = if start.column.0 > 0 {
            Some(Point::new(start.line, Column(start.column.0 - 1)))
        } else if start.line > topmost {
            let prev_line = Line(start.line.0 - 1);
            let last = Point::new(prev_line, Column(cols - 1));
            if grid[last].flags.contains(Flags::WRAPLINE) {
                Some(last)
            } else {
                None
            }
        } else {
            None
        };
        match prev {
            Some(p) if matches_hl(p) => start = p,
            _ => break,
        }
    }

    let mut end = origin;
    loop {
        let next = if end.column.0 + 1 < cols {
            Some(Point::new(end.line, Column(end.column.0 + 1)))
        } else if end.line < bottommost && grid[end].flags.contains(Flags::WRAPLINE) {
            Some(Point::new(Line(end.line.0 + 1), Column(0)))
        } else {
            None
        };
        match next {
            Some(p) if matches_hl(p) => end = p,
            _ => break,
        }
    }

    // Include the trailing spacer if the link ends on a wide character.
    if grid[end].flags.contains(Flags::WIDE_CHAR) && end.column.0 + 1 < cols {
        end.column = Column(end.column.0 + 1);
    }

    LinkMatch { url: uri.to_owned(), start, end }
}

/// Collects the soft-wrapped logical line containing `origin`, scans it for
/// URLs, and returns the one covering `origin`.
fn find_url_at<T>(term: &Term<T>, origin: Point) -> Option<LinkMatch> {
    let grid = term.grid();
    let cols = term.columns();
    let topmost = term.topmost_line();
    let bottommost = term.bottommost_line();

    // Limit wrap walk to avoid scanning pathological megabyte unwrapped lines.
    const MAX_WRAP_LINES: i32 = 32;

    let mut first_line = origin.line;
    while first_line > topmost && (origin.line.0 - first_line.0) < MAX_WRAP_LINES {
        let prev = Line(first_line.0 - 1);
        if grid[Point::new(prev, Column(cols - 1))].flags.contains(Flags::WRAPLINE) {
            first_line = prev;
        } else {
            break;
        }
    }

    let mut last_line = origin.line;
    while last_line < bottommost && (last_line.0 - origin.line.0) < MAX_WRAP_LINES {
        if grid[Point::new(last_line, Column(cols - 1))].flags.contains(Flags::WRAPLINE) {
            last_line = Line(last_line.0 + 1);
        } else {
            break;
        }
    }

    let mut text = String::new();
    // Each entry maps a byte offset in `text` to its grid `Point` and width (1 or 2).
    let mut byte_map: Vec<(usize, usize, Point, bool)> = Vec::new();
    let mut target_byte: Option<usize> = None;

    for l in first_line.0..=last_line.0 {
        let line = Line(l);
        for c in 0..cols {
            let p = Point::new(line, Column(c));
            let cell = &grid[p];
            if cell.flags.intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER) {
                continue;
            }
            let start_b = text.len();
            if p == origin {
                target_byte = Some(start_b);
            }
            let ch = if cell.c == '\0' { ' ' } else { cell.c };
            text.push(ch);
            if let Some(zw) = cell.zerowidth() {
                text.extend(zw);
            }
            let end_b = text.len();
            byte_map.push((start_b, end_b, p, cell.flags.contains(Flags::WIDE_CHAR)));
        }
    }

    let target = target_byte?;
    for (range, url) in find_urls(&text) {
        if target >= range.start && target < range.end {
            let start_entry = byte_map.iter().find(|(s, e, _, _)| range.start >= *s && range.start < *e)?;
            let end_entry = byte_map.iter().rev().find(|(s, e, _, _)| range.end > *s && range.end <= *e)?;
            let mut end_pt = end_entry.2;
            if end_entry.3 && end_pt.column.0 + 1 < cols {
                end_pt.column = Column(end_pt.column.0 + 1);
            }
            return Some(LinkMatch { url, start: start_entry.2, end: end_pt });
        }
    }
    None
}

/// Finds plain-text URLs (`https://`, `http://`, `file://`, `mailto:`, `www.`)
/// in `text`, returning each match's byte range and normalized target URL.
pub fn find_urls(text: &str) -> Vec<(Range<usize>, String)> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;

    while i < bytes.len() {
        let rest = &text[i..];
        let (prefix_len, is_www) = if starts_with_ignore_ascii_case(rest, "https://") {
            (8, false)
        } else if starts_with_ignore_ascii_case(rest, "http://") {
            (7, false)
        } else if starts_with_ignore_ascii_case(rest, "file://") {
            (7, false)
        } else if starts_with_ignore_ascii_case(rest, "mailto:") {
            (7, false)
        } else if starts_with_ignore_ascii_case(rest, "www.") && clean_www_start(text, i) {
            (4, true)
        } else {
            i += rest.chars().next().map_or(1, char::len_utf8);
            continue;
        };

        let start_after = i + prefix_len;
        let mut end = start_after;
        for (off, ch) in text[start_after..].char_indices() {
            if is_url_stopper(ch) {
                end = start_after + off;
                break;
            }
            end = start_after + off + ch.len_utf8();
        }

        let trimmed_end = i + trim_trailing(&text[i..end]);
        if trimmed_end > i + prefix_len {
            let raw = &text[i..trimmed_end];
            let valid = if is_www {
                let host = &raw[4..];
                let host_part = host.split(['/', '?', '#']).next().unwrap_or("");
                host_part.contains('.') && !host_part.starts_with('.') && !host_part.ends_with('.')
            } else {
                let after = &raw[prefix_len..];
                !after.is_empty() && !after.starts_with('/') || raw.to_ascii_lowercase().starts_with("file:///")
            };
            if valid {
                let url = if is_www { format!("https://{raw}") } else { raw.to_owned() };
                out.push((i..trimmed_end, url));
                i = trimmed_end;
                continue;
            }
        }
        i += prefix_len;
    }

    out
}

fn starts_with_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    haystack.len() >= needle.len() && haystack.as_bytes()[..needle.len()].eq_ignore_ascii_case(needle.as_bytes())
}

fn clean_www_start(text: &str, at: usize) -> bool {
    text[..at]
        .chars()
        .next_back()
        .is_none_or(|c| !(c.is_ascii_alphanumeric() || "_@./-".contains(c)))
}

fn is_url_stopper(c: char) -> bool {
    c.is_whitespace()
        || c.is_control()
        || matches!(c, '<' | '>' | '"' | '\'' | '`')
        // Box-drawing characters commonly frame terminal tables and TUIs.
        || ('\u{2500}'..='\u{257F}').contains(&c)
}

fn trim_trailing(url: &str) -> usize {
    let mut end = url.len();
    while let Some(c) = url[..end].chars().next_back() {
        if matches!(c, '.' | ',' | '!' | '?' | ':' | ';' | '\'' | '"') {
            end -= c.len_utf8();
            continue;
        }
        let open = match c {
            ')' => Some('('),
            ']' => Some('['),
            '}' => Some('{'),
            _ => None,
        };
        if let Some(open) = open {
            let before = &url[..end - c.len_utf8()];
            if before.matches(open).count() <= before.matches(c).count() {
                end -= c.len_utf8();
                continue;
            }
        }
        break;
    }
    end
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::emu::Emu;

    fn urls(s: &str) -> Vec<String> {
        find_urls(s).into_iter().map(|(_, u)| u).collect()
    }

    #[test]
    fn detects_http_https_localhost_ipv6_file_mailto_and_www() {
        assert_eq!(urls("open http://localhost:5173/app?a=1#top now"), ["http://localhost:5173/app?a=1#top"]);
        assert_eq!(urls("url: http://[::1]:8080/health"), ["http://[::1]:8080/health"]);
        assert_eq!(urls("see https://example.com/a_(b) and (https://x.com/y)."), [
            "https://example.com/a_(b)",
            "https://x.com/y",
        ]);
        assert_eq!(urls("visit www.github.com/codiby/code!"), ["https://www.github.com/codiby/code"]);
        assert_eq!(urls("file:///Users/test/a.txt"), ["file:///Users/test/a.txt"]);
        assert_eq!(urls("mailto:hi@example.com"), ["mailto:hi@example.com"]);
    }

    #[test]
    fn stops_at_box_drawing_borders() {
        assert_eq!(urls("│ http://localhost:3000 │"), ["http://localhost:3000"]);
        assert_eq!(urls("│https://codiby.dev/docs│"), ["https://codiby.dev/docs"]);
    }

    #[test]
    fn ignores_bare_scheme_or_mid_word_www() {
        assert!(urls("https:// only").is_empty());
        assert!(urls("foo.www.example.com").is_empty());
        assert!(urls("www.only").is_empty());
    }

    #[test]
    fn finds_wrapped_url_across_terminal_rows() {
        let mut emu = Emu::new(20, 4, 100);
        emu.feed(b"see https://example.com/very/long/path here");
        // Row 0: "see https://example."
        // Row 1: "com/very/long/path h"
        let (url, spans) = emu.link_at(1, 5).expect("wrapped url");
        assert_eq!(url, "https://example.com/very/long/path");
        assert_eq!(spans.len(), 2);
        assert_eq!((spans[0].row, spans[0].start, spans[0].end), (0, 4, 20));
        assert_eq!((spans[1].row, spans[1].start, spans[1].end), (1, 0, 18));
        // Clicking outside the URL returns None.
        assert!(emu.link_at(0, 0).is_none());
        assert!(emu.link_at(1, 19).is_none());
    }

    #[test]
    fn finds_osc8_hyperlink_including_wrapped() {
        let mut emu = Emu::new(12, 4, 100);
        emu.feed(b"go \x1b]8;;https://codiby.dev\x07click here now\x1b]8;;\x07!");
        let (url, spans) = emu.link_at(0, 5).expect("osc8 row 0");
        assert_eq!(url, "https://codiby.dev");
        assert_eq!(spans.len(), 2);
        assert_eq!((spans[0].row, spans[0].start, spans[0].end), (0, 3, 12));
        assert_eq!((spans[1].row, spans[1].start, spans[1].end), (1, 0, 5));
        assert_eq!(emu.link_at(1, 2).map(|(u, _)| u).as_deref(), Some("https://codiby.dev"));
        assert!(emu.link_at(1, 5).is_none());
    }
}
