//! Bare URLs, `www.` hosts, plain domains and email addresses in prose become
//! links (port of `lib/autolink.ts`). The renderer only runs this over text
//! nodes, so existing links and code are never touched.

use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;

/// Schemeless domains only link with one of these endings. None doubles as a
/// file extension: chat is full of `bridge.ts`, `main.rs` and `README.md`.
const BARE_TLDS: &[&str] = &[
    "com", "org", "net", "edu", "gov", "int", "mil", "io", "dev", "app", "ai", "co", "me", "tv", "info", "biz", "xyz", "cloud", "tech",
    "blog", "site", "online", "store",
];

static CANDIDATE: LazyLock<Regex> = LazyLock::new(|| {
    let host = r"[A-Za-z0-9](?:[A-Za-z0-9-]*[A-Za-z0-9])?(?:\.[A-Za-z0-9-]+)*";
    let path = r#"(?:/[^\s<>"'`]*)?"#;
    // The label before a schemeless TLD must contain a letter, so `1.2.co`
    // stays plain text.
    let bare_host = r"(?:[A-Za-z0-9](?:[A-Za-z0-9-]*[A-Za-z0-9])?\.)*[A-Za-z0-9-]*[A-Za-z][A-Za-z0-9-]*";
    Regex::new(&format!(
        r#"https?://[^\s<>"'`]+|www\.[^\s<>"'`]+|[A-Za-z0-9._%+-]+@{host}\.[A-Za-z]{{2,}}|{bare_host}\.(?:{})(?-u:\b){path}"#,
        BARE_TLDS.join("|")
    ))
    .unwrap()
});
static EMAIL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9._%+-]+@").unwrap());
static SCHEME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^https?://").unwrap());
static ENTITY_TAIL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)&[a-z]+;$").unwrap());

/// Never start mid-word, mid-path or mid-address (`(?<![\w@./-])`).
fn starts_clean(text: &str, at: usize) -> bool {
    text[..at].chars().next_back().is_none_or(|c| !(c.is_ascii_alphanumeric() || "_@./-".contains(c)))
}

/// Drops punctuation that belongs to the sentence rather than the URL. A
/// closing paren stays when the URL opened one itself (`…/Foo_(bar)`).
fn trim_trailing(url: &str) -> usize {
    let mut end = url.len();
    while let Some(c) = url[..end].chars().next_back() {
        if c == ';' && ENTITY_TAIL.is_match(&url[..end]) {
            break;
        }
        if ".,!?:;'\"".contains(c) {
            end -= 1;
            continue;
        }
        if c == ')' {
            let before = &url[..end - 1];
            if before.matches('(').count() <= before.matches(')').count() {
                end -= 1;
                continue;
            }
        }
        break;
    }
    end
}

/// Links in `text`: the byte range of the visible link and its target.
pub fn find_links(text: &str) -> Vec<(Range<usize>, String)> {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos <= text.len() {
        let Some(m) = CANDIDATE.find_at(text, pos) else { break };
        if !starts_clean(text, m.start()) {
            // A lookbehind failure only rules out this start position.
            pos = m.start() + text[m.start()..].chars().next().map_or(1, char::len_utf8);
            continue;
        }
        let end = m.start() + trim_trailing(m.as_str());
        if end > m.start() {
            let href = &text[m.start()..end];
            let target = if EMAIL.is_match(href) {
                format!("mailto:{href}")
            } else if SCHEME.is_match(href) {
                href.to_owned()
            } else {
                format!("https://{href}")
            };
            out.push((m.start()..end, target));
        }
        pos = m.end().max(m.start() + 1);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hrefs(t: &str) -> Vec<String> {
        find_links(t).into_iter().map(|(_, h)| h).collect()
    }

    #[test]
    fn links_a_bare_url() {
        assert_eq!(hrefs("mira https://claude.ai/code aqui"), ["https://claude.ai/code"]);
    }

    #[test]
    fn links_a_www_host_without_a_scheme() {
        assert_eq!(hrefs("vete a www.github.com/anthropics"), ["https://www.github.com/anthropics"]);
    }

    #[test]
    fn links_a_plain_domain_and_keeps_the_visible_text() {
        let t = "el repo esta en github.com/anthropics/claude-code";
        let links = find_links(t);
        assert_eq!(links[0].1, "https://github.com/anthropics/claude-code");
        assert_eq!(&t[links[0].0.clone()], "github.com/anthropics/claude-code");
    }

    #[test]
    fn links_an_email_through_mailto() {
        assert_eq!(hrefs("escribe a jovazxc@gmail.com hoy"), ["mailto:jovazxc@gmail.com"]);
    }

    #[test]
    fn leaves_sentence_punctuation_out() {
        let t = "ve https://x.com/a.";
        let links = find_links(t);
        assert_eq!(links[0].1, "https://x.com/a");
        assert_eq!(links[0].0.end, t.len() - 1);
    }

    #[test]
    fn does_not_swallow_a_wrapping_paren_but_keeps_its_own() {
        assert_eq!(hrefs("(github.com/a)"), ["https://github.com/a"]);
        assert_eq!(hrefs("https://es.wikipedia.org/wiki/Foo_(bar)"), ["https://es.wikipedia.org/wiki/Foo_(bar)"]);
    }

    #[test]
    fn keeps_query_strings() {
        assert_eq!(hrefs("https://x.com/s?a=1&b=2"), ["https://x.com/s?a=1&b=2"]);
        assert_eq!(hrefs("https://x.com/s?a=1&amp;b=2"), ["https://x.com/s?a=1&amp;b=2"]);
    }

    #[test]
    fn ignores_filenames_paths_and_versions() {
        for t in [
            "revisa packages/core/mcp/mcp.ts hoy",
            "el bug esta en bridge.ts:251",
            "corre build.sh y main.rs",
            "lee README.md primero",
            "app.py, index.js, mod.rs",
            "la version 1.2.co no existe",
            "packages/ui/src/lib/store.io",
        ] {
            assert!(find_links(t).is_empty(), "{t}");
        }
    }

    #[test]
    fn does_not_link_a_domain_inside_an_email() {
        assert_eq!(hrefs("jova@codiby.com"), ["mailto:jova@codiby.com"]);
    }
}
