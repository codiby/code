//! The Edit card's diff: `old_string` → `new_string` as a unified line diff
//! (unchanged lines muted, removed red, added green, long unchanged runs
//! folded), instead of the two strings side by side in full, where a
//! one-line change hid among identical red and green text.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::theme;

/// Unchanged lines kept around each change.
const CONTEXT: usize = 2;
/// Past this many lines on either side, skip the O(n·m) table and show all
/// of old as removed and all of new as added.
const MAX_LINES: usize = 1500;
/// Rows shown before "N more lines".
const MAX_ROWS: usize = 400;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Op {
    Same,
    Del,
    Add,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Row<'a> {
    Line { op: Op, text: &'a str, old_no: Option<usize>, new_no: Option<usize> },
    /// `n` unchanged lines left out.
    Fold(usize),
}

/// Line ops turning `old` into `new` (longest common subsequence).
pub(crate) fn line_ops<'a>(old: &'a str, new: &'a str) -> Vec<(Op, &'a str)> {
    let a: Vec<&str> = old.split('\n').collect();
    let b: Vec<&str> = new.split('\n').collect();
    // Trim the common head and tail first: an edit usually touches a few lines.
    let head = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let tail = a[head..].iter().rev().zip(b[head..].iter().rev()).take_while(|(x, y)| x == y).count();
    let (am, bm) = (&a[head..a.len() - tail], &b[head..b.len() - tail]);
    let mut out: Vec<(Op, &str)> = a[..head].iter().map(|l| (Op::Same, *l)).collect();
    if am.len() > MAX_LINES || bm.len() > MAX_LINES {
        out.extend(am.iter().map(|l| (Op::Del, *l)));
        out.extend(bm.iter().map(|l| (Op::Add, *l)));
    } else {
        let (n, m) = (am.len(), bm.len());
        let mut t = vec![0u32; (n + 1) * (m + 1)];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                t[i * (m + 1) + j] =
                    if am[i] == bm[j] { t[(i + 1) * (m + 1) + j + 1] + 1 } else { t[(i + 1) * (m + 1) + j].max(t[i * (m + 1) + j + 1]) };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < n && j < m {
            if am[i] == bm[j] {
                out.push((Op::Same, am[i]));
                i += 1;
                j += 1;
            } else if t[(i + 1) * (m + 1) + j] >= t[i * (m + 1) + j + 1] {
                out.push((Op::Del, am[i]));
                i += 1;
            } else {
                out.push((Op::Add, bm[j]));
                j += 1;
            }
        }
        out.extend(am[i..].iter().map(|l| (Op::Del, *l)));
        out.extend(bm[j..].iter().map(|l| (Op::Add, *l)));
    }
    out.extend(a[a.len() - tail..].iter().map(|l| (Op::Same, *l)));
    out
}

/// Rows to draw: changes with `CONTEXT` unchanged lines around them, the
/// rest folded. Line numbers count from 1 within the edited snippet.
pub(crate) fn rows<'a>(old: &'a str, new: &'a str) -> Vec<Row<'a>> {
    let ops = line_ops(old, new);
    let near = |i: usize| {
        let lo = i.saturating_sub(CONTEXT);
        let hi = (i + CONTEXT).min(ops.len().saturating_sub(1));
        ops[lo..=hi].iter().any(|(op, _)| *op != Op::Same)
    };
    let mut out = Vec::new();
    let (mut o, mut n, mut folded) = (0usize, 0usize, 0usize);
    for (i, (op, text)) in ops.iter().enumerate() {
        let (old_no, new_no) = match op {
            Op::Same => {
                o += 1;
                n += 1;
                (Some(o), Some(n))
            }
            Op::Del => {
                o += 1;
                (Some(o), None)
            }
            Op::Add => {
                n += 1;
                (None, Some(n))
            }
        };
        if *op == Op::Same && !near(i) {
            folded += 1;
            continue;
        }
        if folded > 0 {
            out.push(Row::Fold(folded));
            folded = 0;
        }
        out.push(Row::Line { op: *op, text, old_no, new_no });
    }
    if folded > 0 {
        out.push(Row::Fold(folded));
    }
    out
}

/// The diff block for an Edit card (chat transcript and permission card).
pub(crate) fn render(old: &str, new: &str, max_h: f32) -> Div {
    let rows = rows(old, new);
    let (added, removed) = rows.iter().fold((0, 0), |(a, r), row| match row {
        Row::Line { op: Op::Add, .. } => (a + 1, r),
        Row::Line { op: Op::Del, .. } => (a, r + 1),
        _ => (a, r),
    });
    let total = rows.len();
    let mut list = div().w_full().flex().flex_col();
    for row in rows.into_iter().take(MAX_ROWS) {
        list = list.child(match row {
            Row::Fold(n) => div()
                .w_full()
                .px(px(10.))
                .py(px(2.))
                .bg(theme::rgba(0xffffff08))
                .text_color(theme::zinc_600())
                .child(format!("⋯ {n} unchanged line{}", if n == 1 { "" } else { "s" })),
            Row::Line { op, text, old_no, new_no } => {
                let (sign, fg, bg) = match op {
                    Op::Same => (" ", theme::zinc_500(), None),
                    Op::Del => ("-", theme::red_300(), Some(theme::alpha(theme::red_500(), 0.12))),
                    Op::Add => ("+", theme::green_300(), Some(theme::alpha(theme::green_500(), 0.12))),
                };
                let no = match op {
                    Op::Del => old_no,
                    _ => new_no,
                };
                div()
                    .w_full()
                    .flex()
                    .when_some(bg, |d, c| d.bg(c))
                    .child(
                        div()
                            .w(px(34.))
                            .flex_none()
                            .pr(px(6.))
                            .flex()
                            .justify_end()
                            .text_color(theme::zinc_700())
                            .child(no.map(|n| n.to_string()).unwrap_or_default()),
                    )
                    .child(div().w(px(14.)).flex_none().text_color(fg).child(sign))
                    .child(div().flex_1().min_w_0().pr(px(10.)).text_color(fg).child(if text.is_empty() { " ".to_owned() } else { text.to_owned() }))
            }
        });
    }
    if total > MAX_ROWS {
        list = list.child(div().px(px(10.)).py(px(2.)).text_color(theme::zinc_600()).child(format!("… {} more lines", total - MAX_ROWS)));
    }
    div()
        .w_full()
        .rounded(px(4.))
        .border_1()
        .border_color(theme::border())
        .bg(gpui_kit::rgb(0x0d0d0d))
        .font_family(theme::FONT_MONO)
        .text_size(px(12.))
        .line_height(px(17.))
        .flex()
        .flex_col()
        .child(
            div()
                .px(px(10.))
                .py(px(4.))
                .border_b_1()
                .border_color(theme::border())
                .flex()
                .gap(px(8.))
                .text_size(px(11.))
                .child(div().text_color(theme::green_400()).child(format!("+{added}")))
                .child(div().text_color(theme::red_400()).child(format!("−{removed}"))),
        )
        .child(div().w_full().max_h(px(max_h)).overflow_hidden().py(px(4.)).child(list))
}

#[cfg(test)]
mod tests {
    use super::{Op, Row, line_ops, rows};
    use std::prelude::v1::test;

    #[test]
    fn one_changed_line_among_many() {
        let old = "a\nb\nc\nd\ne\nf\ng\nh";
        let new = "a\nb\nc\nd\nE\nf\ng\nh";
        let r = rows(old, new);
        assert_eq!(r[0], Row::Fold(2));
        assert!(r.contains(&Row::Line { op: Op::Del, text: "e", old_no: Some(5), new_no: None }));
        assert!(r.contains(&Row::Line { op: Op::Add, text: "E", old_no: None, new_no: Some(5) }));
        assert_eq!(r.last(), Some(&Row::Fold(1)));
    }

    #[test]
    fn insertion_keeps_the_rest_unchanged() {
        let ops = line_ops("x\ny", "x\nnew\ny");
        assert_eq!(ops, vec![(Op::Same, "x"), (Op::Add, "new"), (Op::Same, "y")]);
    }

    #[test]
    fn identical_text_is_all_folded() {
        assert_eq!(rows("a\nb\nc\nd\ne\nf", "a\nb\nc\nd\ne\nf"), vec![Row::Fold(6)]);
    }

    #[test]
    fn rewrite_is_dels_then_adds() {
        assert_eq!(line_ops("a\nb", "c\nd"), vec![(Op::Del, "a"), (Op::Del, "b"), (Op::Add, "c"), (Op::Add, "d")]);
    }
}
