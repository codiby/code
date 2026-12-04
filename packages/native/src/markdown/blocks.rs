//! Block-level markdown, typeset with the classes `renderMarkdown` in
//! Markdown.tsx emits. The web renderer is line-based, so a few of its quirks
//! are kept on purpose: every source line of a paragraph is its own `<p
//! class="my-0.5">`, and every blank line between blocks is an 8px spacer.

use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::LazyLock;

use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use markdown::mdast::{self, AlignKind, Node};
use markdown::{Constructs, ParseOptions};
use regex::Regex;

use super::inline::{InlineCx, plain_text, push_inline};
use super::text::{LinkHandler, RichText, RunBuilder, Runs, SegStyle};
use super::{Ids, MdCtx, colors, copy_with_flash, detect, flashed, highlight, state};
use crate::theme;
use crate::ui::icon;

/// Fenced blocks longer than this are clipped with a "show more" control.
const MAX_CODE_LINES: usize = 30;

pub fn parse_options() -> ParseOptions {
    // Bare URLs go through the web's own autolinker instead of GFM's.
    ParseOptions { constructs: Constructs { gfm_autolink_literal: false, ..Constructs::gfm() }, ..ParseOptions::gfm() }
}

thread_local! {
    static PARSED: RefCell<HashMap<u64, Rc<Node>>> = RefCell::new(HashMap::new());
}

/// Parses once per distinct text; the thread re-renders far more often than
/// a message changes.
fn parse(text: &str, cache: bool) -> Rc<Node> {
    if !cache {
        return Rc::new(parse_uncached(text));
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    let key = h.finish();
    if let Some(hit) = PARSED.with(|p| p.borrow().get(&key).cloned()) {
        return hit;
    }
    let node = Rc::new(parse_uncached(text));
    PARSED.with(|p| {
        let mut p = p.borrow_mut();
        if p.len() > 4000 {
            p.clear();
        }
        p.insert(key, node.clone());
    });
    node
}

fn parse_uncached(text: &str) -> Node {
    markdown::to_mdast(text, &parse_options())
        .unwrap_or_else(|_| Node::Root(mdast::Root { children: vec![Node::Text(mdast::Text { value: text.into(), position: None })], position: None }))
}

/// A rendered block with the vertical margins of its web class.
pub struct Blk {
    pub el: AnyElement,
    pub mt: f32,
    pub mb: f32,
    /// First and last source line (1-based), for counting blank lines.
    pub start: usize,
    pub end: usize,
}

pub struct Cx<'a> {
    pub ctx: &'a MdCtx,
    pub ids: &'a Ids,
    pub defs: HashMap<String, String>,
    pub on_link: Option<LinkHandler>,
}

impl Cx<'_> {
    fn inline(&self) -> InlineCx<'_> {
        InlineCx { ctx: self.ctx, defs: &self.defs }
    }
    pub fn rich(&self, runs: Runs) -> RichText {
        let id = self.ids.next();
        RichText::new(id, runs).order(self.ids.order()).on_link(self.on_link.clone())
    }
}

/// What a click on a link does: app links route to the app, the rest open
/// in the browser.
pub fn link_handler(ctx: &MdCtx) -> Option<LinkHandler> {
    let actions = ctx.actions.clone()?;
    Some(Rc::new(move |url: &str, window: &mut Window, cx: &mut App| {
        if let Some(id) = url.strip_prefix("codiby-session:") {
            (actions.open_session)(id.trim().to_owned(), window, cx);
        } else if let Some(path) = url.strip_prefix("codiby-file:") {
            (actions.open_file)(path.to_owned(), None, window, cx);
        } else {
            cx.open_url(url);
        }
    }))
}

fn collect_defs(node: &Node, out: &mut HashMap<String, String>) {
    if let Node::Definition(d) = node {
        out.insert(d.identifier.to_lowercase(), d.url.clone());
    }
    if let Some(ch) = node.children() {
        for c in ch {
            collect_defs(c, out);
        }
    }
}

pub fn render_doc(text: &str, ctx: &MdCtx, ids: &Ids, _window: &mut Window, _cx: &mut App) -> AnyElement {
    let root = parse(text, !ctx.transient);
    let mut defs = HashMap::new();
    collect_defs(&root, &mut defs);
    let cx = Cx { ctx, ids, defs, on_link: link_handler(ctx) };
    let blocks = render_blocks(root.children().map(Vec::as_slice).unwrap_or_default(), &cx, false);
    stack(blocks, false)
}

/// Lays blocks out with the spacing the web's flow layout gives them:
/// adjacent margins collapse, and each blank source line adds an 8px spacer
/// (which stops the collapse).
pub fn stack(blocks: Vec<Blk>, tight: bool) -> AnyElement {
    let mut col = div().w_full().min_w_0().flex().flex_col();
    let mut prev: Option<(f32, usize)> = None;
    let n = blocks.len();
    for (i, b) in blocks.into_iter().enumerate() {
        let gap = match prev {
            None => b.mt,
            Some((mb, end)) => {
                let blanks = b.start.saturating_sub(end + 1);
                if tight {
                    2.
                } else if blanks == 0 {
                    mb.max(b.mt)
                } else {
                    mb + 8. * blanks as f32 + b.mt
                }
            }
        };
        let last = i + 1 == n;
        col = col.child(div().w_full().min_w_0().pt(px(gap)).when(last, |d| d.pb(px(b.mb))).child(b.el));
        prev = Some((b.mb, b.end));
    }
    col.into_any_element()
}

fn lines_of(n: &Node) -> (usize, usize) {
    n.position().map(|p| (p.start.line, p.end.line)).unwrap_or((0, 0))
}

/// Splits runs at hard newlines, one run per visual paragraph line.
pub fn split_lines(runs: Runs) -> Vec<Runs> {
    if !runs.text.contains('\n') {
        return vec![runs];
    }
    let mut out = Vec::new();
    let mut start = 0;
    let text = runs.text.clone();
    for line in text.split('\n') {
        let end = start + line.len();
        let mut r = Runs { text: line.to_owned(), ..Default::default() };
        r.highlights = sub(&runs.highlights, start, end);
        r.fonts = sub(&runs.fonts, start, end);
        r.pills = sub(&runs.pills, start, end);
        r.links = sub(&runs.links, start, end);
        out.push(r);
        start = end + 1;
    }
    out
}

fn sub<T: Clone>(v: &[(std::ops::Range<usize>, T)], start: usize, end: usize) -> Vec<(std::ops::Range<usize>, T)> {
    v.iter()
        .filter_map(|(r, t)| {
            let s = r.start.max(start);
            let e = r.end.min(end);
            (s < e).then(|| (s - start..e - start, t.clone()))
        })
        .collect()
}

pub fn render_blocks(nodes: &[Node], cx: &Cx, tight: bool) -> Vec<Blk> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < nodes.len() {
        let n = &nodes[i];
        i += 1;
        let (start, end) = lines_of(n);
        match n {
            Node::Paragraph(p) => out.extend(paragraph(&p.children, start, cx, tight, &SegStyle::default())),
            Node::Heading(h) => out.push(heading(h, start, end, cx)),
            Node::ThematicBreak(_) => out.push(Blk {
                el: div().w_full().h(px(1.)).bg(theme::border()).into_any_element(),
                mt: 12.,
                mb: 12.,
                start,
                end,
            }),
            Node::Blockquote(q) => out.extend(blockquote(&q.children, cx)),
            Node::List(l) => out.push(list(l, start, end, cx, 0)),
            Node::Code(c) => out.push(Blk { el: code_block(&c.value, c.lang.as_deref().unwrap_or(""), cx), mt: 8., mb: 8., start, end }),
            Node::Table(t) => out.push(Blk { el: table(t, cx), mt: 8., mb: 8., start, end }),
            Node::Html(h) => {
                if let Some(summary) = details_open(&h.value) {
                    // Gather siblings up to the closing tag.
                    let mut inner = Vec::new();
                    let mut last = end;
                    while i < nodes.len() {
                        let m = &nodes[i];
                        i += 1;
                        last = lines_of(m).1;
                        if let Node::Html(c) = m {
                            if c.value.contains("</details>") {
                                break;
                            }
                        }
                        inner.push(m.clone());
                    }
                    out.push(Blk { el: details(&summary, &inner, cx), mt: 8., mb: 8., start, end: last });
                } else {
                    let text = COMMENT_RE.replace_all(&h.value, "");
                    let text = SAFE_BLOCK_TAG.replace_all(&text, "");
                    if !text.trim().is_empty() {
                        let mut b = RunBuilder::default();
                        b.push(text.trim(), &SegStyle::default());
                        out.extend(lines(b.finish(), start, cx, tight));
                    }
                }
            }
            Node::FootnoteDefinition(f) => {
                let mut b = RunBuilder::default();
                b.push(&format!("[{}] ", f.identifier), &SegStyle { color: Some(theme::zinc_500().into()), ..Default::default() });
                for c in &f.children {
                    if let Node::Paragraph(p) = c {
                        push_inline(&p.children, &SegStyle { color: Some(theme::zinc_500().into()), ..Default::default() }, &mut b, &cx.inline());
                    }
                }
                out.extend(lines(b.finish(), start, cx, tight));
            }
            Node::Definition(_) => {}
            other => {
                if let Some(ch) = other.children() {
                    out.extend(render_blocks(ch, cx, tight));
                }
            }
        }
    }
    out
}

static COMMENT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<!--.*?-->").unwrap());
static SAFE_BLOCK_TAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)</?(details|summary|br|hr|b|i|em|strong|del|sub|sup|kbd|mark|abbr)\b[^>]*>").unwrap());
static SUMMARY_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?is)<summary[^>]*>(.*?)</summary>").unwrap());

fn details_open(html: &str) -> Option<String> {
    let t = COMMENT_RE.replace_all(html, "");
    let t = t.trim();
    if !t.to_lowercase().starts_with("<details") || t.contains("</details>") {
        return None;
    }
    Some(SUMMARY_RE.captures(t).map(|c| c[1].trim().to_owned()).unwrap_or_else(|| "Details".into()))
}

/// Paragraph lines; a paragraph of nothing but images shows the images.
fn paragraph(children: &[Node], start: usize, cx: &Cx, tight: bool, base: &SegStyle) -> Vec<Blk> {
    let images: Vec<&mdast::Image> = children.iter().filter_map(|c| if let Node::Image(i) = c { Some(i) } else { None }).collect();
    let only_images = !images.is_empty()
        && children.iter().all(|c| matches!(c, Node::Image(_)) || matches!(c, Node::Text(t) if t.value.trim().is_empty()));
    if only_images {
        let mut row = div().flex().flex_wrap().gap(px(4.));
        for im in images {
            let url = im.url.clone();
            let alt = im.alt.clone();
            let fallback_url = url.clone();
            row = row.child(
                img(SharedUri::from(url))
                    .max_w_full()
                    .rounded(px(4.))
                    .with_fallback(move || {
                        div().text_color(colors::blue_link()).child(if alt.is_empty() { fallback_url.clone() } else { alt.clone() }).into_any_element()
                    }),
            );
        }
        return vec![Blk { el: row.into_any_element(), mt: 4., mb: 4., start, end: start }];
    }
    let mut b = RunBuilder::default();
    push_inline(children, base, &mut b, &cx.inline());
    lines(b.finish(), start, cx, tight)
}

/// One `<p class="my-0.5">` per source line.
fn lines(runs: Runs, start: usize, cx: &Cx, tight: bool) -> Vec<Blk> {
    let m = if tight { 0. } else { 2. };
    split_lines(runs)
        .into_iter()
        .enumerate()
        .map(|(k, r)| Blk {
            el: div().w_full().min_w_0().child(cx.rich(r)).into_any_element(),
            mt: m,
            mb: m,
            start: start + k,
            end: start + k,
        })
        .collect()
}

/// Uppercases without changing byte offsets (the runs' ranges stay valid).
fn upper_in_place(runs: &mut Runs) {
    runs.text = runs
        .text
        .chars()
        .map(|c| {
            let mut u = c.to_uppercase();
            match (u.next(), u.next()) {
                (Some(x), None) if x.len_utf8() == c.len_utf8() => x,
                _ => c,
            }
        })
        .collect();
}

fn heading(h: &mdast::Heading, start: usize, end: usize, cx: &Cx) -> Blk {
    let mut b = RunBuilder::default();
    push_inline(&h.children, &SegStyle::default(), &mut b, &cx.inline());
    let mut runs = b.finish();
    if h.depth >= 5 {
        upper_in_place(&mut runs);
    }
    // (size, weight, colour, line-height, mt, mb)
    let (size, weight, color, lh, mt, mb): (f32, FontWeight, Rgba, f32, f32, f32) = match h.depth {
        1 => (19., FontWeight::BOLD, colors::zinc_50(), 1.25, 20., 10.),
        2 => (16., FontWeight::SEMIBOLD, theme::zinc_100(), 1.25, 16., 8.),
        3 => (14., FontWeight::SEMIBOLD, theme::zinc_200(), 1.375, 12., 6.),
        4 => (13., FontWeight::SEMIBOLD, theme::zinc_300(), 1.375, 10., 4.),
        5 => (12., FontWeight::SEMIBOLD, theme::zinc_400(), 1.625, 8., 4.),
        _ => (11., FontWeight::MEDIUM, theme::zinc_500(), 1.625, 6., 2.),
    };
    let el = div()
        .w_full()
        .text_size(px(size))
        .font_weight(weight)
        .text_color(color)
        .line_height(relative(lh))
        .when(h.depth == 1, |d| d.pb(px(4.)).border_b_1().border_color(theme::border()))
        .child(cx.rich(runs));
    Blk { el: el.into_any_element(), mt, mb, start, end }
}

/// `border-l-2 border-zinc-600 pl-3 my-1 text-zinc-400 italic`, per line.
fn blockquote(children: &[Node], cx: &Cx) -> Vec<Blk> {
    let quote = |el: AnyElement| {
        div().w_full().border_l_2().border_color(theme::zinc_600()).pl(px(12.)).italic().text_color(theme::zinc_400()).child(el).into_any_element()
    };
    let mut out = Vec::new();
    for c in children {
        let (start, end) = lines_of(c);
        match c {
            Node::Paragraph(p) => {
                for b in paragraph(&p.children, start, cx, false, &SegStyle::default()) {
                    out.push(Blk { el: quote(b.el), mt: 4., mb: 4., ..b });
                }
            }
            other => {
                let inner = render_blocks(std::slice::from_ref(other), cx, false);
                out.push(Blk { el: quote(stack(inner, false)), mt: 4., mb: 4., start, end });
            }
        }
    }
    out
}

fn list(l: &mdast::List, start: usize, end: usize, cx: &Cx, depth: usize) -> Blk {
    let mut items = Vec::new();
    let first = l.start.unwrap_or(1);
    for (k, item) in l.children.iter().enumerate() {
        let Node::ListItem(li) = item else { continue };
        let (s, e) = lines_of(item);
        let task = li.checked;
        let base = match task {
            Some(true) => SegStyle { color: Some(theme::zinc_500().into()), strike: true, ..Default::default() },
            _ => SegStyle::default(),
        };
        let mut content = Vec::new();
        for (j, c) in li.children.iter().enumerate() {
            let (cs, ce) = lines_of(c);
            match c {
                Node::Paragraph(p) => {
                    let mut b = RunBuilder::default();
                    if j == 0 {
                        if let Some(done) = task {
                            b.push(if done { "☑ " } else { "☐ " }, &base);
                        }
                    }
                    push_inline(&p.children, &base, &mut b, &cx.inline());
                    content.extend(lines(b.finish(), cs, cx, true));
                }
                Node::List(sub) => content.push(list(sub, cs, ce, cx, depth + 1)),
                other => content.extend(render_blocks(std::slice::from_ref(other), cx, true)),
            }
        }
        let marker = if task.is_some() {
            String::new()
        } else if l.ordered {
            format!("{}.", first as usize + k)
        } else {
            ["•", "◦", "▪"][depth.min(2)].to_owned()
        };
        let marker_color = if l.ordered { theme::zinc_500() } else { theme::zinc_600() };
        let row = div()
            .w_full()
            .flex()
            .child(
                div()
                    .flex_none()
                    .w(px(20.))
                    .pr(px(if l.ordered { 4. } else { 6. }))
                    .flex()
                    .justify_end()
                    .text_color(marker_color)
                    .when(task.is_some(), |d| d.w(px(20.)))
                    .child(marker),
            )
            .child(div().flex_1().min_w_0().child(stack(content, true)));
        items.push(Blk { el: row.into_any_element(), mt: 0., mb: 0., start: s, end: e });
    }
    // `space-y-0.5` between items; a blank line between them is a spacer.
    let mut col = div().w_full().flex().flex_col();
    let mut prev_end: Option<usize> = None;
    for it in items {
        let gap = match prev_end {
            None => 0.,
            Some(pe) => 2. + 8. * it.start.saturating_sub(pe + 1) as f32,
        };
        prev_end = Some(it.end);
        col = col.child(div().pt(px(gap)).child(it.el));
    }
    let (mt, mb) = if depth == 0 { (4., 4.) } else { (2., 0.) };
    Blk { el: col.into_any_element(), mt, mb, start, end }
}

/// A fenced code block: dark canvas, language label, hover Copy, and a
/// "show more" clip past 30 lines.
pub fn code_block(code: &str, fence_lang: &str, cx: &Cx) -> AnyElement {
    let code = code.strip_suffix('\n').unwrap_or(code);
    let lang = fence_lang.split_whitespace().next().unwrap_or("").to_lowercase();
    let grammar = {
        let g = detect::normalize_lang(&lang);
        if g.is_empty() { detect::normalize_lang(detect::detect_language(code)) } else { g }
    };
    let line_count = code.split('\n').count();
    let key = cx.ids.key(&format!("code-{}", cx.ids.order()));
    let expanded: bool = state::get(&format!("{key}:open"));
    let clipped = line_count > MAX_CODE_LINES && !expanded;
    let copied = flashed(&format!("{key}:copied"));

    let mut b = RunBuilder::default();
    b.push(code, &SegStyle::default());
    let mut runs = b.finish();
    runs.highlights = highlight::highlights(&grammar, code, highlight::Palette::Dark);

    let pre = div()
        .id(cx.ids.next())
        .w_full()
        .bg(colors::code_canvas())
        .border_1()
        .border_color(theme::border())
        .rounded(px(4.))
        .px(px(12.))
        .pb(px(8.))
        .pt(px(if grammar.is_empty() { 8. } else { 24. }))
        .font_family(theme::FONT_MONO)
        .text_size(px(11.))
        .line_height(relative(1.375))
        .text_color(theme::zinc_300())
        .overflow_x_scroll()
        .when(clipped, |d| d.max_h(px(460.)).overflow_hidden())
        .child(div().whitespace_nowrap().child(cx.rich(runs)));

    let copy_text = code.to_owned();
    let copy_key = format!("{key}:copied");
    let copy = div()
        .id(cx.ids.next())
        .absolute()
        .top(px(6.))
        .right(px(6.))
        .flex()
        .items_center()
        .gap(px(4.))
        .px(px(6.))
        .py(px(2.))
        .rounded(px(4.))
        .bg(theme::surface_light())
        .border_1()
        .border_color(theme::border())
        .text_size(px(10.))
        .text_color(theme::zinc_400())
        .opacity(if copied { 1. } else { 0. })
        .group_hover("md-code", |s| s.opacity(1.))
        .hover(|s| s.text_color(theme::zinc_200()).border_color(theme::border_light()))
        .cursor_pointer()
        .on_click(move |_, _, cx| copy_with_flash(copy_text.clone(), copy_key.clone(), cx))
        .child(icon(if copied { IconName::Check } else { IconName::Copy }, 11., theme::zinc_400()))
        .child(if copied { "Copied" } else { "Copy" });

    let mut wrap = div().relative().w_full().group("md-code").child(pre);
    if !grammar.is_empty() {
        wrap = wrap.child(
            div()
                .absolute()
                .top(px(6.))
                .left(px(12.))
                .text_size(px(9.))
                .text_color(theme::zinc_600())
                .child(grammar.to_uppercase()),
        );
    }
    if clipped {
        wrap = wrap.child(
            div()
                .absolute()
                .left(px(1.))
                .right(px(1.))
                .bottom(px(0.))
                .h(px(56.))
                .rounded_b(px(4.))
                .bg(linear_gradient(180., linear_color_stop(theme::alpha(colors::code_canvas(), 0.), 0.), linear_color_stop(colors::code_canvas(), 1.))),
        );
    }
    wrap = wrap.child(copy);
    let mut col = div().w_full().flex().flex_col().child(wrap);
    if clipped {
        let open_key = format!("{key}:open");
        col = col.child(
            div()
                .id(cx.ids.next())
                .w_full()
                .mt(px(-7.))
                .p(px(6.))
                .flex()
                .justify_center()
                .text_size(px(11.))
                .text_color(theme::zinc_400())
                .bg(theme::rgba(0xffffff05))
                .border_1()
                .border_t_0()
                .border_color(theme::border())
                .rounded_b(px(6.))
                .cursor_pointer()
                .hover(|s| s.bg(theme::rgba(0xffffff0d)).text_color(theme::zinc_200()))
                .on_click(move |_, window, _| {
                    state::set(&open_key, true);
                    window.refresh();
                })
                .child(format!("▾ Show {} more lines", line_count - MAX_CODE_LINES)),
        );
    }
    col.into_any_element()
}

/// GFM table, `text-[11px]`, header `text-zinc-400 font-semibold`, rows
/// `text-zinc-300` over `border-border/30` rules. Columns share the width in
/// proportion to their longest cell, as an auto table layout would.
fn table(t: &mdast::Table, cx: &Cx) -> AnyElement {
    let rows: Vec<&mdast::TableRow> = t.children.iter().filter_map(|r| if let Node::TableRow(r) = r { Some(r) } else { None }).collect();
    let ncols = rows.iter().map(|r| r.children.len()).max().unwrap_or(0);
    let mut weight = vec![3f32; ncols];
    for r in &rows {
        for (i, c) in r.children.iter().enumerate() {
            let len = plain_text(c.children().map(Vec::as_slice).unwrap_or_default()).chars().count() as f32;
            weight[i] = weight[i].max(len.min(48.));
        }
    }
    let mut col = div().w_full().flex().flex_col().text_size(px(11.));
    for (ri, r) in rows.iter().enumerate() {
        let head = ri == 0;
        let mut row = div()
            .w_full()
            .flex()
            .border_b_1()
            .border_color(if head { theme::border() } else { theme::alpha(theme::border(), 0.3) });
        for ci in 0..ncols {
            let cell = r.children.get(ci);
            let mut b = RunBuilder::default();
            let base = if head {
                SegStyle { weight: Some(FontWeight::SEMIBOLD), ..Default::default() }
            } else {
                SegStyle::default()
            };
            if let Some(c) = cell {
                push_inline(c.children().map(Vec::as_slice).unwrap_or_default(), &base, &mut b, &cx.inline());
            }
            let align = t.align.get(ci).copied().unwrap_or(AlignKind::None);
            let mut cell_div = div()
                .min_w_0()
                .overflow_hidden()
                .px(px(8.))
                .py(px(5.))
                .flex()
                .flex_col()
                .text_color(if head { theme::zinc_400() } else { theme::zinc_300() })
                .when(head, |d| d.font_weight(FontWeight::SEMIBOLD))
                .map(|d| match align {
                    AlignKind::Center => d.text_center(),
                    AlignKind::Right => d.text_right(),
                    _ => d,
                })
                .child(div().w_full().min_w_0().child(cx.rich(b.finish())));
            cell_div.style().flex_grow = Some(weight[ci]);
            cell_div.style().flex_shrink = Some(1.);
            cell_div.style().flex_basis = Some(relative(0.).into());
            row = row.child(cell_div);
        }
        col = col.child(row);
    }
    div().w_full().child(col).into_any_element()
}

/// `<details>`: a bordered box whose summary bar toggles the body.
fn details(summary: &str, inner: &[Node], cx: &Cx) -> AnyElement {
    let key = cx.ids.key(&format!("details-{}", cx.ids.order()));
    let open: bool = state::get(&key);
    let toggle_key = key.clone();
    let mut b = div()
        .w_full()
        .border_1()
        .border_color(theme::border())
        .rounded(px(8.))
        .overflow_hidden()
        .child(
            div()
                .id(cx.ids.next())
                .w_full()
                .px(px(12.))
                .py(px(6.))
                .bg(theme::surface_light())
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::zinc_300())
                .cursor_pointer()
                .on_click(move |_, window, _| {
                    let open: bool = state::get(&toggle_key);
                    state::set(&toggle_key, !open);
                    window.refresh();
                })
                .child(div().text_size(px(9.)).child(if open { "▼" } else { "▶" }))
                .child(summary.to_owned()),
        );
    if open {
        let blocks = render_blocks(inner, cx, false);
        b = b.child(div().px(px(12.)).py(px(8.)).child(stack(blocks, false)));
    }
    b.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    // gpui's own `test` attribute comes in with the glob; use the built-in one.
    use std::prelude::v1::test;

    #[test]
    fn parses_gfm_tables_tasks_and_strikethrough() {
        let root = markdown::to_mdast("| a | b |\n|:-|-:|\n| 1 | 2 |\n\n- [x] done\n- [ ] todo\n\n~~gone~~", &parse_options()).unwrap();
        let ch = root.children().unwrap();
        let Node::Table(t) = &ch[0] else { panic!("table") };
        assert_eq!(t.align, vec![AlignKind::Left, AlignKind::Right]);
        let Node::List(l) = &ch[1] else { panic!("list") };
        let Node::ListItem(li) = &l.children[0] else { panic!() };
        assert_eq!(li.checked, Some(true));
        assert!(matches!(&ch[2], Node::Paragraph(p) if matches!(p.children[0], Node::Delete(_))));
    }

    #[test]
    fn splits_runs_into_lines_keeping_ranges() {
        let mut b = RunBuilder::default();
        b.push("ab", &SegStyle::default());
        b.push("c\nde", &SegStyle { weight: Some(FontWeight::BOLD), ..Default::default() });
        let lines = split_lines(b.finish());
        assert_eq!(lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(), ["abc", "de"]);
        assert_eq!(lines[0].highlights[0].0, 2..3);
        assert_eq!(lines[1].highlights[0].0, 0..2);
    }

    #[test]
    fn details_needs_an_open_tag_without_its_close() {
        assert_eq!(details_open("<details>\n<summary>More</summary>").as_deref(), Some("More"));
        assert_eq!(details_open("<details><summary>x</summary>y</details>"), None);
        assert_eq!(details_open("<div>"), None);
    }
}
