//! Syntax colours for fenced code and diffdoc rows. Tokenised by syntect (the
//! grammar set gpui-component already ships) and coloured with the web's
//! Prism token theme from global.css (One Dark on the `#0d0d0d` canvas, and
//! the GitHub-light restatement a diffdoc uses on the light theme).

use std::collections::HashMap;
use std::ops::Range;
use std::sync::{LazyLock, Mutex};

use gpui_kit::{FontStyle, FontWeight, HighlightStyle, Hsla, rgb, rgba};
use syntect::parsing::{ParseState, ScopeStack, SyntaxReference, SyntaxSet};
use syntect::util::LinesWithEndings;

use super::detect::syntect_token;

static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(two_face::syntax::extra_newlines);

/// Prism token classes the theme colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Token {
    Comment,
    Punctuation,
    Property,
    Number,
    String,
    Operator,
    Keyword,
    Function,
    Regex,
    Title,
    Inserted,
    Deleted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Palette {
    /// `pre code` in either theme: the block keeps its dark canvas.
    Dark,
    /// `.dd-code` on the light theme.
    Light,
}

pub fn style(token: Token, palette: Palette) -> HighlightStyle {
    let c = |hex: u32| Some(Hsla::from(rgb(hex)));
    let mut s = HighlightStyle::default();
    match palette {
        Palette::Dark => {
            s.color = match token {
                Token::Comment => c(0x6a737d),
                Token::Punctuation => c(0x8b949e),
                Token::Property | Token::Deleted => c(0xe06c75),
                Token::Number => c(0xd19a66),
                Token::String | Token::Inserted => c(0x98c379),
                Token::Operator => c(0x56b6c2),
                Token::Keyword => c(0xc678dd),
                Token::Function => c(0x61afef),
                Token::Regex | Token::Title => c(0xe5c07b),
            };
        }
        Palette::Light => {
            s.color = match token {
                Token::Comment => c(0x6e7781),
                Token::Punctuation => c(0x24292f),
                Token::Property | Token::Deleted | Token::Keyword => c(0xcf222e),
                Token::Number | Token::Operator => c(0x0550ae),
                Token::String | Token::Inserted | Token::Regex | Token::Title => c(0x0a3069),
                Token::Function => c(0x8250df),
            };
        }
    }
    match token {
        Token::Comment => s.font_style = Some(FontStyle::Italic),
        Token::Title => s.font_weight = Some(FontWeight::SEMIBOLD),
        _ => {}
    }
    s
}

/// Whole-line tint for `+`/`-` lines of a ```diff block.
pub fn diff_line_bg(token: Token) -> Option<Hsla> {
    match token {
        Token::Inserted => Some(rgba(0x2ea0431f).into()),
        Token::Deleted => Some(rgba(0xf851491f).into()),
        _ => None,
    }
}

/// The class for a TextMate scope, or `None` to let an outer scope decide.
fn classify(scope: &str) -> Option<Token> {
    let is = |p: &str| scope == p || scope.strip_prefix(p).is_some_and(|r| r.starts_with('.'));
    Some(if is("punctuation.definition.string") || is("punctuation.definition.comment")
        // A diff line's `+`/`-` takes the line's colour and tint.
        || is("punctuation.definition.inserted")
        || is("punctuation.definition.deleted")
        || is("meta") || is("source") || is("text") {
        return None;
    } else if is("comment") {
        Token::Comment
    } else if is("markup.inserted") {
        Token::Inserted
    } else if is("markup.deleted") {
        Token::Deleted
    } else if is("markup.heading") || is("entity.name.section") {
        Token::Title
    } else if is("string.regexp") || is("constant.character.escape") {
        Token::Regex
    } else if is("string") || is("support.type.primitive") || is("support.type.builtin") || is("entity.other.attribute-name") {
        Token::String
    } else if is("constant.numeric") || is("constant.language") || is("constant.other.color") || is("keyword.other.unit") {
        Token::Number
    } else if is("constant") || is("support.constant") || is("entity.name.tag") || is("support.type.property-name") || is("entity.name.constant") {
        Token::Property
    } else if is("keyword.operator") {
        Token::Operator
    } else if is("keyword") || is("storage") || is("variable.language") {
        Token::Keyword
    } else if is("entity.name.function") || is("support.function") || is("variable.function") {
        Token::Function
    } else if is("entity.name") || is("support.class") || is("support.type") || is("entity.other.inherited-class") {
        Token::Function
    } else if is("punctuation") {
        Token::Punctuation
    } else {
        return None;
    })
}

fn find_syntax(key: &str) -> Option<&'static SyntaxReference> {
    let set = &*SYNTAXES;
    let token = syntect_token(key);
    [token, key].into_iter().find_map(|t| set.find_syntax_by_token(t)).filter(|s| s.name != "Plain Text")
}

type Spans = Vec<(Range<usize>, Token)>;

static CACHE: LazyLock<Mutex<HashMap<(String, String), Spans>>> = LazyLock::new(Default::default);

/// Token spans for `code` in grammar `key` (byte ranges, ordered).
pub fn tokens(key: &str, code: &str) -> Spans {
    if key.is_empty() {
        return Vec::new();
    }
    let cache_key = (key.to_owned(), code.to_owned());
    if let Some(hit) = CACHE.lock().unwrap().get(&cache_key) {
        return hit.clone();
    }
    let spans = find_syntax(key).map(|s| parse(s, code)).unwrap_or_default();
    let mut cache = CACHE.lock().unwrap();
    if cache.len() > 512 {
        cache.clear();
    }
    cache.insert(cache_key, spans.clone());
    spans
}

fn parse(syntax: &SyntaxReference, text: &str) -> Spans {
    let mut parser = ParseState::new(syntax);
    let mut scopes = ScopeStack::new();
    let mut names: HashMap<syntect::parsing::Scope, Option<Token>> = HashMap::new();
    let mut out: Spans = Vec::new();
    let mut offset = 0;
    let mut push = |range: Range<usize>, scopes: &ScopeStack, out: &mut Spans| {
        if range.is_empty() {
            return;
        }
        // JSON keys are properties in Prism even though they are strings.
        let key = scopes.scopes.iter().any(|s| s.build_string().starts_with("meta.mapping.key"))
            && scopes.scopes.iter().any(|s| s.build_string().ends_with(".json"));
        let tok = if key {
            Some(Token::Property)
        } else {
            scopes.scopes.iter().rev().find_map(|s| *names.entry(*s).or_insert_with(|| classify(&s.build_string())))
        };
        if let Some(tok) = tok {
            match out.last_mut() {
                Some((last, t)) if last.end == range.start && *t == tok => last.end = range.end,
                _ => out.push((range, tok)),
            }
        }
    };
    for line in LinesWithEndings::from(text) {
        if let Ok(ops) = parser.parse_line(line, &SYNTAXES) {
            let mut cursor = 0;
            for (i, op) in ops {
                push(offset + cursor..offset + i, &scopes, &mut out);
                let _ = scopes.apply(&op);
                cursor = i;
            }
            // The newline itself is never painted.
            let end = line.trim_end_matches(['\n', '\r']).len();
            push(offset + cursor..offset + end.max(cursor), &scopes, &mut out);
        }
        offset += line.len();
    }
    out
}

/// Highlights for `code` with `palette`, plus the diff line tints.
pub fn highlights(key: &str, code: &str, palette: Palette) -> Vec<(Range<usize>, HighlightStyle)> {
    tokens(key, code)
        .into_iter()
        .map(|(r, t)| {
            let mut s = style(t, palette);
            if palette == Palette::Dark {
                s.background_color = diff_line_bg(t);
            }
            (r, s)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenises_rust() {
        let code = "fn main() { let x = \"hi\"; // note\n}";
        let toks = tokens("rust", code);
        let find = |s: &str| toks.iter().find(|(r, _)| &code[r.clone()] == s).map(|(_, t)| *t);
        assert_eq!(find("fn"), Some(Token::Keyword));
        assert_eq!(find("main"), Some(Token::Function));
        assert!(toks.iter().any(|(r, t)| *t == Token::String && code[r.clone()].contains("hi")));
        assert!(toks.iter().any(|(r, t)| *t == Token::Comment && code[r.clone()].contains("note")));
    }

    #[test]
    fn unknown_language_has_no_tokens() {
        assert!(tokens("", "x").is_empty());
        assert!(tokens("nope-lang", "x").is_empty());
    }
}
