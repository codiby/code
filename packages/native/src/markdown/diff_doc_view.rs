//! A ```diffdoc block as a typeset figure (`components/DiffDoc.tsx`, styles
//! `.dd*` in global.css): a margin hairline, a caption with the path and the
//! +/− count, two line-number gutters, and prose notes between the hunks.

use std::ops::Range;
use std::time::Duration;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::diff_doc::{CodeKind, CodeRow, Row, diff_doc_to_code, parse_diff_doc};
use super::highlight::{self, Palette};
use super::inline::{mono, push_subset};
use super::text::{RichText, RunBuilder, SegStyle};
use super::{Ids, MdCtx, colors, copy_with_flash, detect, flashed};
use crate::theme;

const GUTTER: f32 = 28.;
const TEXT_INDENT: f32 = 2. * GUTTER + 27.2;

struct Tints {
    add_bg: Rgba,
    add_bar: Rgba,
    add_mark: Rgba,
    del_bg: Rgba,
    del_bar: Rgba,
    del_mark: Rgba,
    hairline: Rgba,
    code: Rgba,
    ctx: Rgba,
    stat_add: Rgba,
    stat_del: Rgba,
    note_bg: Rgba,
}

fn tints() -> Tints {
    if theme::is_light() {
        Tints {
            add_bg: rgba(0x1a7f371a),
            add_bar: rgb(0x1a7f37),
            add_mark: rgba(0x1a7f3738),
            del_bg: rgba(0xcf222e17),
            del_bar: rgb(0xcf222e),
            del_mark: rgba(0xcf222e33),
            hairline: rgb(0xd0d3d9),
            code: rgb(0x24292f),
            ctx: rgb(0x57606a),
            stat_add: rgb(0x1a7f37),
            stat_del: rgb(0xcf222e),
            note_bg: rgba(0x00000004),
        }
    } else {
        Tints {
            add_bg: rgba(0x2ea04321),
            add_bar: rgb(0x2ea043),
            add_mark: rgba(0x2ea04347),
            del_bg: rgba(0xf851491c),
            del_bar: rgb(0xf85149),
            del_mark: rgba(0xf8514942),
            hairline: theme::border_light(),
            code: rgb(0xc9d1d9),
            ctx: rgb(0x9aa0a8),
            stat_add: rgb(0x7ee787),
            stat_del: rgb(0xffa198),
            note_bg: rgba(0xffffff05),
        }
    }
}

/// `.dd`: margin .85rem, padding-left .85rem, and the inset hairline.
fn figure(t: &Tints) -> Div {
    div()
        .relative()
        .w_full()
        .min_w_0()
        .my(px(13.6))
        .pl(px(13.6))
        .child(div().absolute().left(px(0.)).top(px(4.8)).bottom(px(4.8)).w(px(1.)).bg(t.hairline))
}

/// Byte range of the chars `[s, e)` of `text`.
fn char_range(text: &str, (s, e): (usize, usize)) -> Range<usize> {
    let at = |n: usize| text.char_indices().nth(n).map_or(text.len(), |(i, _)| i);
    at(s)..at(e)
}

/// Lays a background over `r` on top of ordered, disjoint highlights.
fn overlay_bg(hl: Vec<(Range<usize>, HighlightStyle)>, r: Range<usize>, bg: Hsla) -> Vec<(Range<usize>, HighlightStyle)> {
    let mut out = Vec::new();
    let mut at = r.start;
    let with_bg = |s: HighlightStyle| HighlightStyle { background_color: Some(bg), ..s };
    for (h, s) in hl {
        if h.end <= r.start || h.start >= r.end {
            if h.start >= r.end && at < r.end {
                out.push((at..r.end, with_bg(HighlightStyle::default())));
                at = r.end;
            }
            out.push((h, s));
            continue;
        }
        if h.start < r.start {
            out.push((h.start..r.start, s));
        }
        let s0 = h.start.max(r.start);
        if at < s0 {
            out.push((at..s0, with_bg(HighlightStyle::default())));
        }
        let e0 = h.end.min(r.end);
        out.push((s0..e0, with_bg(s)));
        at = e0;
        if h.end > r.end {
            out.push((r.end..h.end, s));
        }
    }
    if at < r.end {
        out.push((at..r.end, with_bg(HighlightStyle::default())));
    }
    out
}

fn code_row(row: &CodeRow, grammar: &str, path: &str, t: &Tints, ctx: &MdCtx, ids: &Ids) -> AnyElement {
    let palette = if theme::is_light() { Palette::Light } else { Palette::Dark };
    let mut b = RunBuilder::default();
    b.push(if row.code.is_empty() { " " } else { &row.code }, &SegStyle::default());
    let mut runs = b.finish();
    if !row.code.is_empty() {
        runs.highlights = highlight::tokens(grammar, &row.code).into_iter().map(|(r, tok)| (r, highlight::style(tok, palette))).collect();
    }
    if let Some(m) = row.mark {
        let mark = if row.kind == CodeKind::Add { t.add_mark } else { t.del_mark };
        runs.highlights = overlay_bg(std::mem::take(&mut runs.highlights), char_range(&row.code, m), mark.into());
    }
    let (bg, bar, sigil) = match row.kind {
        CodeKind::Add => (Some(t.add_bg), Some(t.add_bar), "+"),
        CodeKind::Del => (Some(t.del_bg), Some(t.del_bar), "−"),
        CodeKind::Ctx => (None, None, " "),
    };
    let ln = |n: Option<u32>| {
        div()
            .flex_none()
            .w(px(GUTTER))
            .pr(px(8.8))
            .flex()
            .justify_end()
            .text_size(px(10.5))
            .text_color(theme::zinc_600())
            .when(row.kind == CodeKind::Del, |d| d.opacity(0.55))
            .child(n.map(|n| n.to_string()).unwrap_or_default())
    };
    let new_no = match (row.new_no, ctx.actions.clone()) {
        (Some(n), Some(actions)) => {
            let path = path.to_owned();
            ln(None)
                .child(
                    div()
                        .id(ids.next())
                        .cursor_pointer()
                        .hover(|s| s.text_color(theme::zinc_300()))
                        .on_click(move |_, window, cx| (actions.open_file)(path.clone(), Some(n), window, cx))
                        .child(n.to_string()),
                )
                .into_any_element()
        }
        (n, _) => ln(n).into_any_element(),
    };
    div()
        .relative()
        .w_full()
        .flex()
        .whitespace_nowrap()
        .when_some(bg, |d, bg| d.bg(bg))
        .when_some(bar, |d, bar| d.child(div().absolute().left(px(0.)).top(px(0.)).bottom(px(0.)).w(px(2.)).bg(bar)))
        .child(ln(row.old_no))
        .child(new_no)
        .child(
            div()
                .flex_none()
                .w(px(13.6))
                .text_color(match row.kind {
                    CodeKind::Ctx => theme::zinc_600(),
                    _ => bar.unwrap_or(theme::zinc_600()),
                })
                .child(sigil),
        )
        .child(
            div()
                .flex_1()
                .pr(px(12.))
                .text_color(if row.kind == CodeKind::Ctx { t.ctx } else { t.code })
                .child(RichText::new(ids.next(), runs).order(ids.order())),
        )
        .into_any_element()
}

/// The inline subset a note may hold, in `.dd-note-*` styles.
fn note_runs(text: &str) -> super::text::Runs {
    let mut b = RunBuilder::default();
    let code = SegStyle { font: Some(mono()), color: Some(theme::zinc_300().into()), pill: Some(theme::surface_light().into()), ..Default::default() };
    let strong = SegStyle { color: Some(theme::zinc_200().into()), weight: Some(FontWeight::SEMIBOLD), ..Default::default() };
    push_subset(text, &SegStyle::default(), &code, &strong, &mut b);
    b.finish()
}

fn caption_button(id: ElementId, label: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .px(px(6.))
        .py(px(2.))
        .rounded(px(4.))
        .text_size(px(10.5))
        .text_color(theme::zinc_500())
        .cursor_pointer()
        .hover(|s| s.text_color(theme::zinc_200()).bg(theme::surface_light()))
        .child(label)
}

pub fn render(source: &str, ctx: &MdCtx, ids: &Ids) -> AnyElement {
    let block = super::memo::memo("diffdoc", source, parse_diff_doc);
    let t = tints();
    if block.error.is_some() {
        // A broken figure would lose the agent's content; show it as a diff.
        let mut b = RunBuilder::default();
        b.push(source, &SegStyle::default());
        let mut runs = b.finish();
        runs.highlights = highlight::highlights("diff", source, Palette::Dark);
        return div()
            .my(px(8.))
            .w_full()
            .bg(colors::code_canvas())
            .border_1()
            .border_color(theme::border())
            .rounded(px(4.))
            .px(px(12.))
            .py(px(8.))
            .font_family(theme::FONT_MONO)
            .text_size(px(11.))
            .line_height(relative(1.375))
            .text_color(theme::zinc_300())
            .child(RichText::new(ids.next(), runs))
            .into_any_element();
    }
    let grammar = detect::normalize_lang(&block.lang);
    let grammar = if grammar.is_empty() { block.lang.clone() } else { grammar };
    let (dir, name) = match block.path.rfind('/') {
        Some(i) => (&block.path[..=i], &block.path[i + 1..]),
        None => ("", block.path.as_str()),
    };
    let copy_key = ids.key(&format!("dd-{}", ids.order()));
    let copied = flashed(&copy_key);
    let open = |id: ElementId, label: &'static str, line: Option<u32>| {
        let actions = ctx.actions.clone();
        let path = block.path.clone();
        caption_button(id, label).on_click(move |_, window, cx| {
            if let Some(a) = &actions {
                (a.open_file)(path.clone(), line, window, cx);
            }
        })
    };
    let code = diff_doc_to_code(&block);
    let caption = div()
        .w_full()
        .flex()
        .items_center()
        .gap(px(10.))
        .mb(px(6.))
        .child({
            let actions = ctx.actions.clone();
            let path = block.path.clone();
            div()
                .id(ids.next())
                .min_w_0()
                .truncate()
                .font_family(theme::FONT_MONO)
                .text_size(px(11.))
                .text_color(theme::zinc_500())
                .cursor_pointer()
                .hover(|s| s.text_color(theme::zinc_300()))
                .on_click(move |_, window, cx| {
                    if let Some(a) = &actions {
                        (a.open_file)(path.clone(), None, window, cx);
                    }
                })
                .child(dir.to_owned())
                .child(div().flex_none().text_color(theme::zinc_300()).font_weight(FontWeight::MEDIUM).child(name.to_owned()))
                .flex()
        })
        .child(
            div()
                .flex_none()
                .flex()
                .gap(px(6.))
                .font_family(theme::FONT_MONO)
                .text_size(px(10.5))
                .child(div().text_color(t.stat_add).child(format!("+{}", block.added)))
                .child(div().text_color(t.stat_del).child(format!("−{}", block.removed))),
        )
        .child(
            div()
                .ml_auto()
                .flex_none()
                .flex()
                .gap(px(2.))
                .opacity(if copied { 1. } else { 0. })
                .group_hover("md-dd", |s| s.opacity(1.))
                .child(caption_button(ids.next(), if copied { "Copied" } else { "Copy" }).on_click(move |_, _, cx| copy_with_flash(code.clone(), copy_key.clone(), cx)))
                .child(open(ids.next(), "Open", None)),
        );

    let mut rows = div().flex().flex_col().min_w_full();
    for row in &block.rows {
        rows = rows.child(match row {
            Row::Code(c) => code_row(c, &grammar, &block.path, &t, ctx, ids),
            Row::Note(text) => div()
                .w_full()
                .flex()
                .gap(px(9.6))
                .pt(px(8.))
                .pb(px(8.))
                .pr(px(12.))
                .pl(px(TEXT_INDENT))
                .font_family(theme::FONT_SANS)
                .text_size(px(12.))
                .line_height(relative(1.55))
                .text_color(theme::zinc_400())
                .bg(t.note_bg)
                .border_t_1()
                .border_b_1()
                .border_color(theme::border())
                .whitespace_normal()
                .child(div().flex_none().w(px(2.)).rounded(px(1.)).bg(t.hairline))
                .child(div().flex_1().min_w_0().child(RichText::new(ids.next(), note_runs(text)).order(ids.order())))
                .into_any_element(),
            Row::Gap(n) => div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(8.))
                .py(px(2.4))
                .pl(px(TEXT_INDENT))
                .font_family(theme::FONT_SANS)
                .text_size(px(10.5))
                .text_color(theme::zinc_600())
                .child(div().font_family(theme::FONT_MONO).child("⋯"))
                .child(if *n > 0 { format!("{n} unchanged lines") } else { "unchanged lines".into() })
                .into_any_element(),
        });
    }
    let body = div()
        .id(ids.next())
        .w_full()
        .overflow_x_scroll()
        .rounded(px(3.))
        .font_family(theme::FONT_MONO)
        .text_size(px(12.))
        .line_height(relative(1.6))
        .child(rows);

    figure(&t).group("md-dd").child(caption).child(body).into_any_element()
}

/// Three pulsing bars while the closing fence hasn't arrived.
pub fn pending_bars(id: &'static str, widths: [f32; 3]) -> AnyElement {
    let mut col = div().w_full().flex().flex_col().gap(px(5.6)).py(px(4.8));
    for (i, w) in widths.into_iter().enumerate() {
        col = col.child(
            div()
                .h(px(8.8))
                .w(relative(w))
                .rounded(px(2.))
                .bg(theme::surface_lighter())
                .with_animation(
                    ElementId::NamedInteger(id.into(), i as u64),
                    Animation::new(Duration::from_millis(1400)).repeat().with_easing(pulsating_between(0.35, 0.8)),
                    |d, delta| d.opacity(delta),
                ),
        );
    }
    col.into_any_element()
}

pub fn pending() -> AnyElement {
    figure(&tints()).child(pending_bars("dd-pending", [0.45, 0.72, 0.58])).into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    // gpui's own `test` attribute comes in with the glob; use the built-in one.
    use std::prelude::v1::test;

    #[test]
    fn overlay_splits_highlights_around_the_mark() {
        let bold = HighlightStyle { font_weight: Some(FontWeight::BOLD), ..Default::default() };
        let bg: Hsla = rgb(0xff0000).into();
        let out = overlay_bg(vec![(0..4, bold), (6..8, bold)], 2..7, bg);
        let ranges: Vec<_> = out.iter().map(|(r, s)| (r.clone(), s.background_color.is_some())).collect();
        assert_eq!(ranges, vec![(0..2, false), (2..4, true), (4..6, true), (6..7, true), (7..8, false)]);
    }

    #[test]
    fn char_ranges_become_byte_ranges() {
        assert_eq!(char_range("añb", (1, 2)), 1..3);
    }
}
