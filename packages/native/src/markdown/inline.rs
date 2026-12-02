//! Inline markdown into styled runs (`renderInline` in Markdown.tsx), and the
//! small subset figures use for their own prose (`lib/inline-md.ts`).

use std::collections::HashMap;
use std::sync::LazyLock;

use gpui_kit::*;
use markdown::mdast::Node;
use regex::Regex;

use super::text::{Pill, RunBuilder, SegStyle};
use super::{MdCtx, autolink, colors};
use crate::theme;

pub struct InlineCx<'a> {
    pub ctx: &'a MdCtx,
    /// Link reference definitions: label → url.
    pub defs: &'a HashMap<String, String>,
}

pub fn mono() -> SharedString {
    theme::FONT_MONO.into()
}

/// `code`: `text-[11px] bg-zinc-800 px-1 py-0.5 rounded font-mono text-indigo-300`.
pub fn code_style(base: &SegStyle) -> SegStyle {
    SegStyle {
        color: Some(theme::indigo_300().into()),
        font: Some(mono()),
        pill: Some(colors::zinc_800().into()),
        italic: base.italic,
        link: base.link.clone(),
        ..Default::default()
    }
}

/// `strong`: `text-zinc-200 font-semibold`.
pub fn strong_style(base: &SegStyle) -> SegStyle {
    SegStyle { color: base.color.or(Some(theme::zinc_200().into())), weight: Some(FontWeight::SEMIBOLD), ..base.clone() }
}

fn link_style(base: &SegStyle, url: &str) -> SegStyle {
    SegStyle { color: Some(colors::blue_link().into()), link: Some(url.to_owned()), ..base.clone() }
}

/// All the text under `nodes`, for alt text and plain labels.
pub fn plain_text(nodes: &[Node]) -> String {
    let mut s = String::new();
    for n in nodes {
        match n {
            Node::Text(t) => s.push_str(&t.value),
            Node::InlineCode(c) => s.push_str(&c.value),
            Node::Break(_) => s.push('\n'),
            Node::Image(i) => s.push_str(&i.alt),
            other => {
                if let Some(ch) = other.children() {
                    s.push_str(&plain_text(ch));
                }
            }
        }
    }
    s
}

/// Text with bare URLs linked, unless it already sits inside a link.
fn push_text(value: &str, st: &SegStyle, b: &mut RunBuilder) {
    if st.link.is_some() || st.font.is_some() {
        b.push(value, st);
        return;
    }
    let mut at = 0;
    for (r, href) in autolink::find_links(value) {
        b.push(&value[at..r.start], st);
        b.push(&value[r.clone()], &link_style(st, &href));
        at = r.end;
    }
    b.push(&value[at..], st);
}

static TAG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^<(/?)([A-Za-z][\w-]*)[^>]*?(/?)>$").unwrap());
static COMMENT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<!--.*?-->").unwrap());

/// Tags the web lets through (`SAFE_TAGS`); anything else shows as text.
const SAFE_TAGS: &[&str] = &["details", "summary", "br", "hr", "b", "i", "em", "strong", "del", "sub", "sup", "kbd", "mark", "abbr"];

#[derive(Default, Clone, Copy)]
struct HtmlMarks {
    bold: i32,
    italic: i32,
    strike: i32,
    mark: i32,
}

static QUOTE_OPEN_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"^<codiby-quote id="[^"\n<>]{1,200}" role="(user|assistant)">$"#).unwrap());

/// An inline quote (`.md-quote-chip`): a violet chip with the quote on one
/// line, cut to the chip's 128px.
fn push_quote_chip(text: &str, b: &mut RunBuilder) {
    let preview = crate::reply::compact_quote_preview(text);
    if preview.is_empty() {
        return;
    }
    let cut: String = preview.chars().take(18).collect();
    let label = if cut.len() < preview.len() { format!("{}\u{2026}", cut.trim_end()) } else { cut };
    let (bd, bg, fg) = if theme::is_light() {
        (gpui_kit::rgba(0x7c3aed47), gpui_kit::rgba(0x7c3aed17), gpui_kit::rgb(0x5b21b6))
    } else {
        (gpui_kit::rgba(0xa78bfa5c), gpui_kit::rgba(0x8b5cf624), gpui_kit::rgb(0xddd6fe))
    };
    let chip = SegStyle {
        color: Some(fg.into()),
        pill: Some(Pill { fill: bg.into(), border: Some((bd.into(), BorderStyle::Solid)) }),
        ..Default::default()
    };
    b.push(&format!("\u{2009}\u{201c} {label}\u{2009}"), &chip);
}

pub fn push_inline(nodes: &[Node], st: &SegStyle, b: &mut RunBuilder, ic: &InlineCx) {
    let mut marks = HtmlMarks::default();
    // The text of a `<codiby-quote>` being read, and its raw form in case
    // it never closes.
    let mut quote: Option<(String, String)> = None;
    for n in nodes {
        if let Some((text, raw)) = &mut quote {
            match n {
                Node::Text(t) => {
                    text.push_str(&t.value);
                    raw.push_str(&t.value);
                    continue;
                }
                Node::Html(h) if h.value == "</codiby-quote>" => {
                    push_quote_chip(text, b);
                    quote = None;
                    continue;
                }
                _ => {
                    let raw = std::mem::take(raw);
                    quote = None;
                    b.push(&raw, st);
                }
            }
        }
        if let Node::Html(h) = n {
            if QUOTE_OPEN_RE.is_match(&h.value) {
                quote = Some((String::new(), h.value.clone()));
                continue;
            }
        }
        let mut cur = st.clone();
        if marks.bold > 0 {
            cur = strong_style(&cur);
        }
        if marks.italic > 0 {
            cur.italic = true;
        }
        if marks.strike > 0 {
            cur.strike = true;
            cur.color = Some(theme::zinc_600().into());
        }
        if marks.mark > 0 {
            cur.background = Some(theme::amber_300_10().into());
        }
        match n {
            Node::Text(t) => push_text(&t.value, &cur, b),
            Node::Break(_) => b.push("\n", &cur),
            Node::Emphasis(e) => push_inline(&e.children, &SegStyle { italic: true, ..cur }, b, ic),
            Node::Strong(s) => push_inline(&s.children, &strong_style(&cur), b, ic),
            Node::Delete(d) => {
                push_inline(&d.children, &SegStyle { strike: true, color: Some(theme::zinc_600().into()), ..cur }, b, ic)
            }
            Node::InlineCode(c) => b.push(&c.value, &code_style(&cur)),
            Node::Link(l) => push_link(&l.url, &l.children, &cur, b, ic),
            Node::LinkReference(l) => match ic.defs.get(&l.identifier.to_lowercase()) {
                Some(url) => push_link(url, &l.children, &cur, b, ic),
                None => push_inline(&l.children, &cur, b, ic),
            },
            Node::Image(i) => {
                let alt = if i.alt.is_empty() { i.url.clone() } else { i.alt.clone() };
                b.push(&alt, &link_style(&cur, &i.url));
            }
            Node::ImageReference(i) => b.push(&i.alt, &cur),
            Node::FootnoteReference(f) => b.push(&format!("[{}]", f.identifier), &SegStyle { color: Some(theme::zinc_500().into()), ..cur }),
            Node::Html(h) => {
                let raw = COMMENT_RE.replace_all(&h.value, "");
                if raw.trim().is_empty() {
                    continue;
                }
                match TAG_RE.captures(raw.trim()) {
                    Some(c) if SAFE_TAGS.contains(&c[2].to_lowercase().as_str()) => {
                        let d = if &c[1] == "/" { -1 } else if &c[3] == "/" { 0 } else { 1 };
                        match c[2].to_lowercase().as_str() {
                            "br" => b.push("\n", &cur),
                            "b" | "strong" => marks.bold = (marks.bold + d).max(0),
                            "i" | "em" => marks.italic = (marks.italic + d).max(0),
                            "del" => marks.strike = (marks.strike + d).max(0),
                            "mark" => marks.mark = (marks.mark + d).max(0),
                            _ => {}
                        }
                    }
                    _ => b.push(&raw, &cur),
                }
            }
            other => {
                if let Some(ch) = other.children() {
                    push_inline(ch, &cur, b, ic);
                }
            }
        }
    }
    if let Some((_, raw)) = quote {
        b.push(&raw, st);
    }
}

fn push_link(url: &str, children: &[Node], st: &SegStyle, b: &mut RunBuilder, ic: &InlineCx) {
    let label = plain_text(children);
    // Session deep link: a chip with the session's current name.
    if let Some(id) = url.strip_prefix("codiby-session:") {
        let id = id.trim();
        let name = ic.ctx.actions.as_ref().and_then(|a| (a.session_name)(id));
        let known = name.is_some();
        let text = name.unwrap_or_else(|| if label.is_empty() { id.to_owned() } else { label.clone() });
        let chip = SegStyle {
            color: Some(if known { theme::indigo_300() } else { theme::zinc_500() }.into()),
            weight: Some(FontWeight::MEDIUM),
            pill: Some(if known {
                Pill { fill: theme::alpha(theme::indigo_500(), 0.15).into(), border: Some((theme::alpha(theme::indigo_500(), 0.35).into(), BorderStyle::Solid)) }
            } else {
                Pill { fill: transparent_black(), border: Some((theme::border_light().into(), BorderStyle::Dashed)) }
            }),
            italic: !known,
            link: known.then(|| url.to_owned()),
            ..Default::default()
        };
        b.push(&format!("\u{2009}{text}\u{2009}"), &chip);
        return;
    }
    // Saved snippet / attached file: the file name, then its subtitle.
    if let Some(path) = url.strip_prefix("codiby-snippet:").or_else(|| url.strip_prefix("codiby-file:")) {
        let path = path.trim_start_matches('<').trim_end_matches('>');
        let (name, sub) = label.split_once(" · ").unwrap_or((&label, ""));
        let link = format!("codiby-file:{path}");
        // One bordered chip: the name in mono, its subtitle dimmed.
        let pill = Some(Pill { fill: theme::surface_light().into(), border: Some((theme::border().into(), BorderStyle::Solid)) });
        let tail = if sub.is_empty() { "\u{2009}" } else { "" };
        b.push(
            &format!("\u{2009}{name}{tail}"),
            &SegStyle { color: Some(theme::zinc_200().into()), font: Some(mono()), pill, link: Some(link.clone()), ..Default::default() },
        );
        if !sub.is_empty() {
            b.push(&format!("  {sub}\u{2009}"), &SegStyle { color: Some(theme::zinc_500().into()), pill, link: Some(link), ..Default::default() });
        }
        return;
    }
    if url.starts_with("slack-user:") {
        b.push(&format!("@{}", label.trim_start_matches('@')), &SegStyle { color: Some(theme::sky_300().into()), weight: Some(FontWeight::MEDIUM), ..st.clone() });
        return;
    }
    push_inline(children, &link_style(st, url), b, ic);
}

static SUBSET_CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"`([^`]+)`").unwrap());
static SUBSET_STRONG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\*\*(.+?)\*\*").unwrap());
static SUBSET_EM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\*(.+?)\*").unwrap());

/// `renderInlineSubset`: code, bold and italic only.
pub fn push_subset(text: &str, base: &SegStyle, code: &SegStyle, strong: &SegStyle, b: &mut RunBuilder) {
    let mut at = 0;
    for m in SUBSET_CODE.captures_iter(text) {
        let whole = m.get(0).unwrap();
        push_emphasis(&text[at..whole.start()], base, strong, b);
        b.push(&m[1], code);
        at = whole.end();
    }
    push_emphasis(&text[at..], base, strong, b);
}

fn push_emphasis(text: &str, base: &SegStyle, strong: &SegStyle, b: &mut RunBuilder) {
    let mut at = 0;
    for m in SUBSET_STRONG.captures_iter(text) {
        let whole = m.get(0).unwrap();
        push_italic(&text[at..whole.start()], base, b);
        push_italic(&m[1], strong, b);
        at = whole.end();
    }
    push_italic(&text[at..], base, b);
}

/// `(?<!\w)\*(.+?)\*(?!\w)`, with the lookarounds checked by hand.
fn push_italic(text: &str, base: &SegStyle, b: &mut RunBuilder) {
    let word = |c: Option<char>| c.is_some_and(|c| c.is_ascii_alphanumeric() || c == '_');
    let mut at = 0;
    let mut from = 0;
    while let Some(m) = SUBSET_EM.captures_at(text, from) {
        let whole = m.get(0).unwrap();
        let before = text[..whole.start()].chars().next_back();
        let after = text[whole.end()..].chars().next();
        if word(before) || word(after) {
            from = whole.start() + 1;
            continue;
        }
        b.push(&text[at..whole.start()], base);
        b.push(&m[1], &SegStyle { italic: true, ..base.clone() });
        at = whole.end();
        from = at;
    }
    b.push(&text[at..], base);
}

#[cfg(test)]
mod tests {
    use super::*;
    // gpui's own `test` attribute comes in with the glob; use the built-in one.
    use std::prelude::v1::test;

    fn build(src: &str) -> super::super::text::Runs {
        let ctx = MdCtx::new("t");
        let defs = HashMap::new();
        let ic = InlineCx { ctx: &ctx, defs: &defs };
        let root = markdown::to_mdast(src, &super::super::blocks::parse_options()).unwrap();
        let para = root.children().unwrap()[0].children().unwrap().to_vec();
        let mut b = RunBuilder::default();
        push_inline(&para, &SegStyle::default(), &mut b, &ic);
        b.finish()
    }

    #[test]
    fn autolinks_prose_but_not_code_or_links() {
        let r = build("see www.x.com and `https://y.com` and [z](https://z.dev)");
        let urls: Vec<_> = r.links.iter().map(|(_, u)| u.as_str()).collect();
        assert_eq!(urls, ["https://www.x.com", "https://z.dev"]);
    }

    #[test]
    fn strips_comments_and_keeps_safe_tags() {
        let r = build("a <!-- hidden --> <b>bold</b> <span>x</span>");
        assert!(!r.text.contains("hidden"));
        assert!(r.text.contains("bold"));
        assert!(r.text.contains("<span>"));
    }

    #[test]
    fn inline_quotes_render_as_chips() {
        let token = crate::reply::encode_inline_quote(&crate::reply::InlineQuote { id: "m1".into(), role: "assistant".into(), text: "a & <b>\nwith a long tail here".into() });
        let r = build(&format!("See {token} now"));
        assert!(r.text.starts_with("See \u{2009}\u{201c} a & <b> with a lon\u{2026}"), "{}", r.text);
        assert!(r.text.ends_with(" now"));
        assert_eq!(r.pills.len(), 1);
    }

    #[test]
    fn soft_breaks_are_kept_as_lines() {
        assert_eq!(build("one\ntwo").text, "one\ntwo");
    }

    #[test]
    fn subset_marks_code_bold_and_italic() {
        let mut b = RunBuilder::default();
        let base = SegStyle::default();
        let code = SegStyle { font: Some("m".into()), ..Default::default() };
        let strong = SegStyle { weight: Some(FontWeight::BOLD), ..Default::default() };
        push_subset("a `c` **s** *i* x*y*z", &base, &code, &strong, &mut b);
        let r = b.finish();
        assert_eq!(r.text, "a c s i x*y*z");
        assert_eq!(r.fonts.len(), 1);
        assert_eq!(r.highlights.iter().filter(|(_, h)| h.font_style == Some(FontStyle::Italic)).count(), 1);
    }
}
