//! What the thread's text runs report about the window's text selection and
//! the quotes painted over them (`SelectionReply.tsx`, `ReplyHighlights.tsx`).
//!
//! Every `RichText` of a message knows its message (the "owner", captured
//! while the message's markdown is built). During prepaint each run files
//! its text here, so by paint the whole message's text is known and a quote
//! can be found across runs; during paint each run files the part of it the
//! selection covers. The app reads that after a drag ends to place the
//! Copy · Reply · Comment bar.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::*;

use crate::reply::locate_quote;

/// A quote painted over its message: a pending reply or an inline quote
/// in the draft. `n` numbers it when several replies are pending.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Mark {
    pub text: String,
    pub hot: bool,
    pub n: Option<usize>,
}

/// One run's share of a mark: the byte range, whether it is the hot one,
/// and the badge number when the mark ends in this run.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RunMark {
    pub range: Range<usize>,
    pub hot: bool,
    pub badge: Option<usize>,
}

#[derive(Clone)]
struct Run {
    order: u64,
    text: String,
    layout: Option<TextLayout>,
}

/// The part of one run the selection covers, as last painted.
#[derive(Clone)]
pub(crate) struct Piece {
    pub owner: SharedString,
    pub order: u64,
    pub text: String,
    /// The selected characters' first line: left, top, width, line height.
    pub head: Bounds<Pixels>,
}

#[derive(Default)]
struct Registry {
    frame: u64,
    owner: Option<(SharedString, u64)>,
    runs: HashMap<SharedString, (u64, Vec<Run>)>,
    pieces: HashMap<EntityId, (u64, Piece)>,
    marks: HashMap<SharedString, Rc<Vec<Mark>>>,
    /// Per owner, the marks located over its runs this frame.
    located: HashMap<SharedString, (u64, Rc<HashMap<u64, Vec<RunMark>>>)>,
}

thread_local! {
    static REG: RefCell<Registry> = RefCell::new(Registry::default());
}

/// Starts a frame: runs and pieces filed before it no longer count.
pub(crate) fn begin_frame() {
    REG.with(|r| r.borrow_mut().frame += 1);
}

/// While `f` builds a message's elements, its runs belong to `owner`; their
/// reading order starts at `base` so runs of different messages never tie.
pub(crate) fn with_owner<T>(owner: SharedString, base: u64, f: impl FnOnce() -> T) -> T {
    let prev = REG.with(|r| r.borrow_mut().owner.replace((owner, base)));
    let out = f();
    REG.with(|r| r.borrow_mut().owner = prev);
    out
}

/// The message being built, and its order base.
pub(crate) fn current_owner() -> Option<(SharedString, u64)> {
    REG.with(|r| r.borrow().owner.clone())
}

/// Reading-order base for row `i` of a thread.
pub(crate) fn order_base(i: usize) -> u64 {
    (i as u64 + 1) << 20
}

/// The quotes to paint, by message id; replaced every frame by the app.
pub(crate) fn set_marks(marks: HashMap<SharedString, Vec<Mark>>) {
    REG.with(|r| {
        let mut r = r.borrow_mut();
        let next: HashMap<SharedString, Rc<Vec<Mark>>> = marks.into_iter().map(|(k, v)| (k, Rc::new(v))).collect();
        if next.len() != r.marks.len() || next.iter().any(|(k, v)| r.marks.get(k) != Some(v)) {
            r.located.clear();
        }
        r.marks = next;
    });
}

pub(crate) fn prepaint_run(owner: &SharedString, order: u64, text: &str) {
    REG.with(|r| {
        let mut r = r.borrow_mut();
        let frame = r.frame;
        let entry = r.runs.entry(owner.clone()).or_insert_with(|| (frame, Vec::new()));
        if entry.0 != frame {
            *entry = (frame, Vec::new());
        }
        match entry.1.iter_mut().find(|run| run.order == order) {
            Some(run) => run.text = text.to_owned(),
            None => entry.1.push(Run { order, text: text.to_owned(), layout: None }),
        }
    });
}

/// Files a run's painted layout and its selected range; returns the marks
/// that fall in this run.
pub(crate) fn paint_run(
    handle: EntityId,
    owner: &SharedString,
    order: u64,
    text: &str,
    layout: &TextLayout,
    selected: Option<Range<usize>>,
) -> Vec<RunMark> {
    REG.with(|r| {
        let mut r = r.borrow_mut();
        let frame = r.frame;
        if let Some((f, runs)) = r.runs.get_mut(owner) {
            if *f == frame {
                if let Some(run) = runs.iter_mut().find(|run| run.order == order) {
                    run.layout = Some(layout.clone());
                }
            }
        }
        match selected.filter(|s| !s.is_empty()) {
            Some(range) => {
                let head = head_bounds(layout, text, range.clone());
                let piece = Piece { owner: owner.clone(), order, text: text[range].to_owned(), head };
                r.pieces.insert(handle, (frame, piece));
            }
            None => {
                r.pieces.remove(&handle);
            }
        }
        let Some(marks) = r.marks.get(owner).cloned() else { return Vec::new() };
        let located = match r.located.get(owner) {
            Some((f, l)) if *f == frame => l.clone(),
            _ => {
                let runs = r.runs.get(owner).filter(|(f, _)| *f == frame).map(|(_, v)| v.clone()).unwrap_or_default();
                let l = Rc::new(locate_marks(&runs, &marks));
                r.located.insert(owner.clone(), (frame, l.clone()));
                l
            }
        };
        located.get(&order).cloned().unwrap_or_default()
    })
}

fn locate_marks(runs: &[Run], marks: &[Mark]) -> HashMap<u64, Vec<RunMark>> {
    let mut runs = runs.to_vec();
    runs.sort_by_key(|r| r.order);
    let chunks: Vec<&str> = runs.iter().map(|r| r.text.as_str()).collect();
    let mut out: HashMap<u64, Vec<RunMark>> = HashMap::new();
    for m in marks {
        let Some(span) = locate_quote(&chunks, &m.text) else { continue };
        for c in span.start_chunk..=span.end_chunk {
            let start = if c == span.start_chunk { span.start_offset } else { 0 };
            let end = if c == span.end_chunk { span.end_offset } else { chunks[c].len() };
            if start < end {
                let badge = if c == span.end_chunk { m.n } else { None };
                out.entry(runs[c].order).or_default().push(RunMark { range: start..end, hot: m.hot, badge });
            }
        }
    }
    out
}

/// The first selected line of `range`: where it starts, to where that line
/// of the selection ends.
fn head_bounds(layout: &TextLayout, text: &str, range: Range<usize>) -> Bounds<Pixels> {
    let lh = layout.line_height();
    let Some(start) = layout.position_for_index(range.start) else { return Bounds::default() };
    let mut right = start.x;
    for (i, _) in text[range.clone()].char_indices().skip(1).map(|(i, c)| (range.start + i, c)).chain(std::iter::once((range.end, ' '))) {
        match layout.position_for_index(i) {
            Some(p) if p.y == start.y => right = right.max(p.x),
            _ => break,
        }
    }
    Bounds::new(start, size(right - start.x, lh))
}

/// What the selection covers right now, if it lies in exactly one message:
/// that message and where the selection starts. Text from more than one
/// message gets no bar, as a quote cites one message.
pub(crate) fn single_message_selection() -> Option<(SharedString, Bounds<Pixels>)> {
    REG.with(|r| {
        let r = r.borrow();
        let mut pieces: Vec<&Piece> = r.pieces.values().filter(|(f, _)| *f == r.frame).map(|(_, p)| p).collect();
        if pieces.is_empty() || pieces.iter().all(|p| p.text.trim().is_empty()) {
            return None;
        }
        pieces.sort_by_key(|p| p.order);
        let owner = pieces[0].owner.clone();
        if pieces.iter().any(|p| p.owner != owner) {
            return None;
        }
        let first = pieces.iter().find(|p| !p.text.trim().is_empty())?;
        Some((owner, first.head))
    })
}

/// Window positions of the first and last characters of `needle` in
/// `owner`'s runs as last painted, for driving a drag in snapshots.
#[cfg_attr(not(feature = "snapshot"), allow(dead_code))]
pub(crate) fn locate_on_screen(owner: &str, needle: &str) -> Option<(Point<Pixels>, Point<Pixels>)> {
    REG.with(|r| {
        let r = r.borrow();
        let (_, runs) = r.runs.get(owner)?;
        let mut runs = runs.clone();
        runs.sort_by_key(|r| r.order);
        let chunks: Vec<&str> = runs.iter().map(|r| r.text.as_str()).collect();
        let span = locate_quote(&chunks, needle)?;
        let a = runs[span.start_chunk].layout.as_ref()?.position_for_index(span.start_offset)?;
        let b = runs[span.end_chunk].layout.as_ref()?.position_for_index(span.end_offset)?;
        let lh = runs[span.end_chunk].layout.as_ref()?.line_height();
        Some((point(a.x + px(1.), a.y + lh / 2.), point(b.x - px(1.), b.y + lh / 2.)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    fn run(order: u64, text: &str) -> Run {
        Run { order, text: text.into(), layout: None }
    }

    #[test]
    fn marks_split_over_the_runs_they_cross() {
        let runs = [run(2, "Second "), run(1, "First paragraph."), run(3, "paragraph with more.")];
        let marks = [
            Mark { text: "paragraph.\nSecond paragraph".into(), hot: false, n: Some(1) },
            Mark { text: "more".into(), hot: true, n: Some(2) },
        ];
        let got = locate_marks(&runs, &marks);
        assert_eq!(got[&1], vec![RunMark { range: 6..16, hot: false, badge: None }]);
        assert_eq!(got[&2], vec![RunMark { range: 0..7, hot: false, badge: None }]);
        assert_eq!(
            got[&3],
            vec![RunMark { range: 0..9, hot: false, badge: Some(1) }, RunMark { range: 15..19, hot: true, badge: Some(2) }]
        );
    }

    #[test]
    fn a_quote_no_longer_in_the_message_paints_nothing() {
        let got = locate_marks(&[run(1, "Hello")], &[Mark { text: "Bye".into(), hot: false, n: None }]);
        assert!(got.is_empty());
    }
}
