//! Quoting parts of the thread, after `lib/message-reply.ts`,
//! `lib/inline-quote.ts` and `lib/quote-locate.ts`: the reply envelopes a
//! user message carries (shared with Android and the bridge), the inline
//! `<codiby-quote>` tokens Comment puts in the composer, and finding a
//! quote again in a message's rendered text.
//!
//! Lengths count UTF-16 code units, as the web's `.length` and `.slice` do,
//! so both clients cut a quote at the same place.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

use crate::api::ChatMessage;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MessageReply {
    pub id: String,
    /// `user` or `assistant`.
    pub role: String,
    pub text: String,
    /// What the user says about this quote. Only in the multi-quote envelope.
    pub note: Option<String>,
}

impl MessageReply {
    #[cfg(test)]
    pub fn new(id: &str, role: &str, text: &str) -> Self {
        Self { id: id.into(), role: role.into(), text: text.into(), note: None }
    }

    fn json(&self) -> Value {
        let mut m = Map::new();
        m.insert("id".into(), self.id.clone().into());
        m.insert("role".into(), self.role.clone().into());
        m.insert("text".into(), self.text.clone().into());
        if let Some(n) = &self.note {
            m.insert("note".into(), n.clone().into());
        }
        Value::Object(m)
    }
}

/// One quote, no note: the original envelope, still readable by older clients.
const PREFIX: &str = "<codiby-reply>";
const SUFFIX: &str = "</codiby-reply>\n\n";
/// Several quotes, each with its own note, sent in one message.
const LIST_PREFIX: &str = "<codiby-replies>";
const LIST_SUFFIX: &str = "</codiby-replies>\n\n";

pub(crate) const MAX_REPLIES: usize = 10;
pub(crate) const MAX_QUOTE: usize = 600;
pub(crate) const MAX_NOTE: usize = 2000;
pub(crate) const MAX_INLINE_QUOTE: usize = 600;

fn len16(s: &str) -> usize {
    s.encode_utf16().count()
}

/// `s.slice(0, n)` in UTF-16 units, never splitting a character.
fn slice16(s: &str, n: usize) -> &str {
    let mut units = 0;
    for (i, c) in s.char_indices() {
        units += c.len_utf16();
        if units > n {
            return &s[..i];
        }
    }
    s
}

/// JavaScript's `String.prototype.trim` whitespace.
fn js_trim(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
}

fn parse_one(v: &Value, allow_note: bool) -> Option<MessageReply> {
    let r = v.as_object()?;
    let id = r.get("id")?.as_str().filter(|s| !s.is_empty() && len16(s) <= 200)?;
    let role = r.get("role")?.as_str().filter(|s| *s == "user" || *s == "assistant")?;
    let text = r.get("text")?.as_str().filter(|s| len16(s) <= MAX_QUOTE)?;
    let note = match r.get("note") {
        None => None,
        Some(n) => {
            let n = n.as_str().filter(|n| allow_note && len16(n) <= MAX_NOTE)?;
            (!js_trim(n).is_empty()).then(|| n.to_owned())
        }
    };
    Some(MessageReply { id: id.into(), role: role.into(), text: text.into(), note })
}

fn envelope<'a>(content: &'a str, prefix: &str, suffix: &str, max_len: usize) -> Option<(Value, &'a str)> {
    let body = content.strip_prefix(prefix)?;
    let end = body.find(suffix)? + prefix.len();
    if len16(&content[..end]) > max_len {
        return None;
    }
    let json = serde_json::from_str(&content[prefix.len()..end]).ok()?;
    Some((json, &content[end + suffix.len()..]))
}

/// Split a user message into its quotes and its own text. Malformed
/// envelopes stay visible as text.
pub(crate) fn read_replies(content: &str) -> (String, Vec<MessageReply>) {
    let plain = || (content.to_owned(), Vec::new());
    if let Some((json, rest)) = envelope(content, PREFIX, SUFFIX, 4000) {
        return match parse_one(&json, false) {
            Some(r) => (rest.to_owned(), vec![r]),
            None => plain(),
        };
    }
    let Some((Value::Array(list), rest)) = envelope(content, LIST_PREFIX, LIST_SUFFIX, 40_000) else { return plain() };
    if list.is_empty() || list.len() > MAX_REPLIES {
        return plain();
    }
    match list.iter().map(|v| parse_one(v, true)).collect::<Option<Vec<_>>>() {
        Some(replies) => (rest.to_owned(), replies),
        None => plain(),
    }
}

/// The text sent for `text` with `replies` attached.
pub(crate) fn with_replies(text: &str, replies: &[MessageReply]) -> String {
    let clean: Vec<MessageReply> = replies
        .iter()
        .take(MAX_REPLIES)
        .map(|r| {
            let note = r.note.as_deref().map(|n| slice16(js_trim(n), MAX_NOTE).to_owned()).filter(|n| !n.is_empty());
            MessageReply { note, ..r.clone() }
        })
        .collect();
    match clean.as_slice() {
        [] => text.to_owned(),
        [one] if one.note.is_none() => format!("{PREFIX}{}{SUFFIX}{text}", one.json()),
        many => format!("{LIST_PREFIX}{}{LIST_SUFFIX}{text}", Value::Array(many.iter().map(MessageReply::json).collect())),
    }
}

/// Append a quote to the pending list; the same quote twice is kept once.
pub(crate) fn add_reply(list: &[MessageReply], reply: MessageReply) -> Vec<MessageReply> {
    let mut out = list.to_vec();
    if list.iter().any(|r| r.id == reply.id && r.text == reply.text) {
        return out;
    }
    out.push(reply);
    let skip = out.len().saturating_sub(MAX_REPLIES);
    out.drain(..skip);
    out
}

/// Only delivered conversational messages can be quoted. The native thread
/// keeps the live reply and queued messages out of `messages`, so those
/// never reach here.
pub(crate) fn can_reply_to(m: &ChatMessage) -> bool {
    (m.role == "user" || m.role == "assistant")
        && m.tool_name.is_none()
        && !m.is_tool_result
        && !m.is_thinking
        && !m.is_terminal
        && (!js_trim(&m.text()).is_empty() || !m.images.is_empty())
}

pub(crate) fn reply_from_message(m: &ChatMessage) -> MessageReply {
    let content = m.text();
    let raw = if m.role == "user" { read_replies(&content).0 } else { content };
    let plain = inline_quotes_to_plain_text(&raw);
    let text = slice16(js_trim(&plain), MAX_QUOTE);
    let text = if !text.is_empty() {
        text.to_owned()
    } else if !m.images.is_empty() {
        "Image".into()
    } else {
        "Message".into()
    };
    MessageReply { id: m.id.clone(), role: if m.role == "user" { "user" } else { "assistant" }.into(), text, note: None }
}

/// A reply that quotes only the part of `m` the user selected.
pub(crate) fn reply_from_selection(m: &ChatMessage, selected: &str) -> MessageReply {
    let text = slice16(js_trim(selected), MAX_QUOTE);
    let base = reply_from_message(m);
    if text.is_empty() { base } else { MessageReply { text: text.to_owned(), ..base } }
}

// ---- Inline quotes (`lib/inline-quote.ts`) ---------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct InlineQuote {
    pub id: String,
    pub role: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ParsedInlineQuote {
    pub start: usize,
    pub end: usize,
    pub quote: InlineQuote,
}

static INLINE_QUOTE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"<codiby-quote id="([^"\n<>]{1,200})" role="(user|assistant)">([^<\n]*)</codiby-quote>"#).unwrap());

fn encode_attr(s: &str) -> String {
    let kept: String = s.chars().filter(|c| !matches!(c, '"' | '<' | '>' | '&' | '\r' | '\n')).collect();
    slice16(&kept, 200).to_owned()
}

fn encode_body(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('\r', "&#13;").replace('\n', "&#10;")
}

pub(crate) fn decode_quote_body(s: &str) -> String {
    s.replace("&#10;", "\n").replace("&#13;", "\r").replace("&gt;", ">").replace("&lt;", "<").replace("&amp;", "&")
}

/// The single-line wire form of an inline quote (newlines become `&#10;`),
/// or empty when it has no id or no text.
pub(crate) fn encode_inline_quote(q: &InlineQuote) -> String {
    let id = encode_attr(&q.id);
    let text = slice16(js_trim(&q.text), MAX_INLINE_QUOTE);
    if id.is_empty() || text.is_empty() {
        return String::new();
    }
    format!("<codiby-quote id=\"{id}\" role=\"{}\">{}</codiby-quote>", q.role, encode_body(text))
}

/// Every valid `<codiby-quote>` token in `text`, in source order (byte offsets).
pub(crate) fn parse_inline_quotes(text: &str) -> Vec<ParsedInlineQuote> {
    if !text.contains("<codiby-quote ") {
        return Vec::new();
    }
    INLINE_QUOTE_RE
        .captures_iter(text)
        .filter_map(|c| {
            let whole = c.get(0)?;
            let decoded = decode_quote_body(&c[3]);
            let decoded = js_trim(&decoded);
            if decoded.is_empty() || len16(decoded) > MAX_INLINE_QUOTE {
                return None;
            }
            Some(ParsedInlineQuote {
                start: whole.start(),
                end: whole.end(),
                quote: InlineQuote { id: c[1].to_owned(), role: c[2].to_owned(), text: decoded.to_owned() },
            })
        })
        .collect()
}

/// A quote collapsed to one line, for chips.
pub(crate) fn compact_quote_preview(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `<codiby-quote>` tokens as plain quoted text, e.g. inside a reply excerpt.
pub(crate) fn inline_quotes_to_plain_text(text: &str) -> String {
    if !text.contains("<codiby-quote ") {
        return text.to_owned();
    }
    INLINE_QUOTE_RE
        .replace_all(text, |c: &regex::Captures| {
            let clean = compact_quote_preview(&decode_quote_body(&c[3]));
            if clean.is_empty() { String::new() } else { format!("\u{201c}{clean}\u{201d}") }
        })
        .into_owned()
}

/// Whether a quote put over `start..end` (byte offsets, on character
/// boundaries) needs a space before it and after it.
pub(crate) fn quote_spacing(text: &str, start: usize, end: usize) -> (bool, bool) {
    let (before, after) = (&text[..start], &text[end..]);
    let before = before.chars().last().is_some_and(|c| !(c.is_whitespace() || "([{".contains(c)));
    let after = after.chars().next().is_none_or(|c| !(c.is_whitespace() || ".,;:!?)]}".contains(c)));
    (before, after)
}

/// Inserts an inline quote token over `start..end` (byte offsets), adding
/// spaces around it only where needed. Returns the new text and the caret.
#[cfg(test)]
pub(crate) fn insert_inline_quote(text: &str, start: usize, end: usize, q: &InlineQuote) -> (String, usize) {
    let token = encode_inline_quote(q);
    if token.is_empty() {
        return (text.to_owned(), end);
    }
    let s = start.min(text.len());
    let e = end.min(text.len()).max(s);
    let (sb, sa) = quote_spacing(text, s, e);
    let piece = format!("{}{token}{}", if sb { " " } else { "" }, if sa { " " } else { "" });
    (format!("{}{piece}{}", &text[..s], &text[e..]), s + piece.len())
}

// ---- Finding a quote in rendered text (`lib/quote-locate.ts`) --------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct QuoteSpan {
    pub start_chunk: usize,
    pub start_offset: usize,
    pub end_chunk: usize,
    /// Exclusive.
    pub end_offset: usize,
}

/// Finds `quote` across consecutive text runs, ignoring whitespace entirely:
/// a selection's text has line breaks between runs and paragraphs that the
/// runs themselves don't. Offsets are bytes into the chunks.
pub(crate) fn locate_quote<S: AsRef<str>>(chunks: &[S], quote: &str) -> Option<QuoteSpan> {
    let needle: String = quote.chars().filter(|c| !c.is_whitespace()).collect();
    if needle.is_empty() {
        return None;
    }
    let mut hay = String::new();
    let mut at: Vec<(usize, usize, usize)> = Vec::new();
    for (ci, chunk) in chunks.iter().enumerate() {
        for (i, c) in chunk.as_ref().char_indices() {
            if c.is_whitespace() {
                continue;
            }
            // One entry per byte of `hay`, so a byte index maps back directly.
            for _ in 0..c.len_utf8() {
                at.push((ci, i, c.len_utf8()));
            }
            hay.push(c);
        }
    }
    let idx = hay.find(&needle)?;
    let (start_chunk, start_offset, _) = at[idx];
    let (end_chunk, last, w) = at[idx + needle.len() - 1];
    Some(QuoteSpan { start_chunk, start_offset, end_chunk, end_offset: last + w })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::prelude::v1::test;

    fn message(extra: Value) -> ChatMessage {
        let mut base = json!({"id": "original", "role": "assistant", "content": "Primera línea\nSegunda línea", "timestamp": 1});
        for (k, v) in extra.as_object().unwrap() {
            base[k] = v.clone();
        }
        serde_json::from_value(base).unwrap()
    }

    fn r(id: &str, role: &str, text: &str, note: Option<&str>) -> MessageReply {
        MessageReply { note: note.map(str::to_owned), ..MessageReply::new(id, role, text) }
    }

    #[test]
    fn reads_the_android_envelope_with_multiline_text() {
        let content = "<codiby-reply>{\"id\":\"android-message\",\"role\":\"assistant\",\"text\":\"Primera línea\\nSegunda línea\"}</codiby-reply>\n\nTesteando";
        assert_eq!(read_replies(content), ("Testeando".into(), vec![r("android-message", "assistant", "Primera línea\nSegunda línea", None)]));
    }

    #[test]
    fn the_sent_text_keeps_its_citation_through_a_round_trip() {
        let reply = reply_from_message(&message(json!({})));
        let sent = with_replies("Mi respuesta", std::slice::from_ref(&reply));
        let reloaded: Value = serde_json::from_str(&serde_json::to_string(&json!({"content": sent})).unwrap()).unwrap();
        assert_eq!(read_replies(reloaded["content"].as_str().unwrap()), ("Mi respuesta".into(), vec![reply]));
        assert_eq!(with_replies("Sin cita", &[]), "Sin cita");
    }

    #[test]
    fn one_quote_without_a_note_keeps_the_single_envelope() {
        assert_eq!(
            with_replies("x", &[r("a", "assistant", "q", Some("  "))]),
            "<codiby-reply>{\"id\":\"a\",\"role\":\"assistant\",\"text\":\"q\"}</codiby-reply>\n\nx"
        );
    }

    #[test]
    fn several_quotes_with_notes_travel_in_order() {
        let replies = vec![
            r("a", "assistant", "Agrupar por repo", Some("Sí, pero por branch")),
            r("a", "assistant", "Cajón de archivadas", None),
            r("b", "user", "Mi pregunta", Some("Ignora esto")),
        ];
        let sent = with_replies("En general bien", &replies);
        assert!(sent.starts_with("<codiby-replies>"));
        assert_eq!(read_replies(&sent), ("En general bien".into(), replies.clone()));
        assert_eq!(read_replies(&with_replies("", &replies[..1])), (String::new(), vec![replies[0].clone()]));
    }

    #[test]
    fn pending_quotes_dedupe_and_cap() {
        let q = r("a", "assistant", "q", None);
        assert_eq!(add_reply(&add_reply(&[], q.clone()), q.clone()), vec![q.clone()]);
        let mut list = add_reply(&[], q.clone());
        for i in 0..20 {
            list = add_reply(&list, r("a", "assistant", &format!("q{i}"), None));
        }
        assert_eq!(list.len(), MAX_REPLIES);
        assert_eq!(list.last().unwrap().text, "q19");
    }

    #[test]
    fn a_reply_to_a_reply_cites_its_body() {
        let original = reply_from_message(&message(json!({})));
        let next = reply_from_message(&message(json!({"role": "user", "content": with_replies("Respuesta anterior", std::slice::from_ref(&original))})));
        assert_eq!((next.text.as_str(), next.role.as_str()), ("Respuesta anterior", "user"));
        let noted = MessageReply { note: Some("n".into()), ..original.clone() };
        let multi = reply_from_message(&message(json!({"role": "user", "content": with_replies("Cuerpo", &[noted, original])})));
        assert_eq!(multi.text, "Cuerpo");
        assert_eq!(reply_from_message(&message(json!({"content": "a ".repeat(600)}))).text.len(), 600);
        let img = message(json!({"content": "", "images": [{"media_type": "image/png", "data": "photo"}]}));
        assert_eq!(reply_from_message(&img).text, "Image");
    }

    #[test]
    fn a_selection_reply_quotes_only_the_selection() {
        let m = message(json!({"content": "First paragraph.\n\nSecond paragraph."}));
        assert_eq!(reply_from_selection(&m, "  Second paragraph. "), MessageReply { text: "Second paragraph.".into(), ..reply_from_message(&m) });
        assert_eq!(reply_from_selection(&m, &"x".repeat(700)).text.len(), 600);
        assert_eq!(reply_from_selection(&m, "   "), reply_from_message(&m));
        // UTF-16 units, as the web counts them.
        assert_eq!(len16(&reply_from_selection(&m, &"é".repeat(700)).text), 600);
    }

    #[test]
    fn malformed_citations_stay_visible() {
        let cases = vec![
            "Normal".to_owned(),
            "<codiby-reply>incompleto".into(),
            "<codiby-reply>null</codiby-reply>\n\ntexto".into(),
            "<codiby-reply>{\"id\":\"x\",\"role\":\"system\",\"text\":\"x\"}</codiby-reply>\n\ntexto".into(),
            format!("<codiby-reply>{}</codiby-reply>\n\ntexto", json!({"id": "x", "role": "user", "text": "x".repeat(601)})),
            "<codiby-replies>[]</codiby-replies>\n\ntexto".into(),
            "<codiby-replies>{\"id\":\"x\",\"role\":\"user\",\"text\":\"x\"}</codiby-replies>\n\ntexto".into(),
            format!("<codiby-replies>{}</codiby-replies>\n\ntexto", json!([{"id": "x", "role": "user", "text": "x"}, {"id": "y", "role": "system", "text": "y"}])),
            format!("<codiby-replies>{}</codiby-replies>\n\ntexto", json!([{"id": "x", "role": "user", "text": "x", "note": 5}])),
            format!(
                "<codiby-replies>{}</codiby-replies>\n\ntexto",
                Value::Array((0..11).map(|i| json!({"id": i.to_string(), "role": "user", "text": "x"})).collect())
            ),
        ];
        for text in cases {
            assert_eq!(read_replies(&text), (text.clone(), vec![]), "{text}");
        }
    }

    #[test]
    fn only_conversational_messages_are_reply_targets() {
        assert!(can_reply_to(&message(json!({}))));
        assert!(can_reply_to(&message(json!({"role": "user"}))));
        assert!(can_reply_to(&message(json!({"content": "", "images": [{"media_type": "image/png", "data": "photo"}]}))));
        for fields in [
            json!({"role": "system"}),
            json!({"toolName": "Bash"}),
            json!({"isToolResult": true}),
            json!({"isThinking": true}),
            json!({"isTerminal": true}),
            json!({"content": ""}),
        ] {
            assert!(!can_reply_to(&message(fields.clone())), "{fields}");
        }
    }

    fn iq(id: &str, role: &str, text: &str) -> InlineQuote {
        InlineQuote { id: id.into(), role: role.into(), text: text.into() }
    }

    #[test]
    fn inline_quotes_round_trip_on_one_line() {
        let q = iq("msg-42", "assistant", "Line 1 with `code` & <tag>\nLine 2 with </codiby-quote> and \"quotes\"");
        let token = encode_inline_quote(&q);
        assert!(!token.contains('\n'));
        assert!(token.starts_with("<codiby-quote id=\"msg-42\" role=\"assistant\">"));
        assert!(token.ends_with("</codiby-quote>"));
        let parsed = parse_inline_quotes(&format!("Check {token} please"));
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].quote, q);
        assert_eq!((parsed[0].start, parsed[0].end), (6, 6 + token.len()));
    }

    #[test]
    fn inline_quotes_cap_and_ignore_malformed_tags() {
        let token = encode_inline_quote(&iq("m1", "user", &"x".repeat(MAX_INLINE_QUOTE + 100)));
        assert_eq!(parse_inline_quotes(&token)[0].quote.text.len(), MAX_INLINE_QUOTE);
        for bad in [
            "<codiby-quote id=\"m1\" role=\"system\">nope</codiby-quote>",
            "<codiby-quote id=\"\" role=\"user\">nope</codiby-quote>",
            "<codiby-quote id=\"m1\" role=\"user\">   </codiby-quote>",
            "<codiby-quote id=\"m1\" role=\"user\">unclosed",
        ] {
            assert!(parse_inline_quotes(bad).is_empty(), "{bad}");
        }
    }

    #[test]
    fn inserts_at_the_caret_with_natural_spacing() {
        let q = iq("m1", "assistant", "debounce 120ms");
        let token = encode_inline_quote(&q);
        assert_eq!(insert_inline_quote("", 0, 0, &q), (format!("{token} "), token.len() + 1));
        let (t, caret) = insert_inline_quote("Check, thanks", 5, 5, &q);
        assert_eq!(t, format!("Check {token}, thanks"));
        assert_eq!(caret, format!("Check {token}").len());
        assert_eq!(insert_inline_quote("Check this", 6, 6, &q).0, format!("Check {token} this"));
    }

    #[test]
    fn plain_text_form_of_inline_quotes() {
        let token = encode_inline_quote(&iq("m1", "assistant", "mention @src/fake.ts\nline 2"));
        let text = format!("In @real.ts check {token}");
        assert_eq!(compact_quote_preview("a  \n  b"), "a b");
        assert_eq!(inline_quotes_to_plain_text(&text), "In @real.ts check \u{201c}mention @src/fake.ts line 2\u{201d}");
        let reply = reply_from_message(&message(json!({"id": "u1", "role": "user", "content": text})));
        assert_eq!(reply.text, "In @real.ts check \u{201c}mention @src/fake.ts line 2\u{201d}");
    }

    #[test]
    fn locates_a_quote_across_runs_ignoring_whitespace() {
        let chunks = ["First paragraph.", "Second ", "paragraph with ", "more words."];
        let span = locate_quote(&chunks, "Second paragraph\nwith more").unwrap();
        assert_eq!(span, QuoteSpan { start_chunk: 1, start_offset: 0, end_chunk: 3, end_offset: 4 });
        assert_eq!(&chunks[3][..span.end_offset], "more");
        assert_eq!(locate_quote(&chunks, "   "), None);
        assert_eq!(locate_quote(&chunks, "absent"), None);
        // Multi-byte characters keep byte offsets on character boundaries.
        let span = locate_quote(&["línea uno", "dos"], "a uno d").unwrap();
        assert_eq!(span, QuoteSpan { start_chunk: 0, start_offset: 5, end_chunk: 1, end_offset: 1 });
    }
}
