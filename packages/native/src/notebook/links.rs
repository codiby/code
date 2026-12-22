//! What a click in the notebook opens: marked links, bare URLs, "#612" when
//! the session's folder is a GitHub repo, and the chat's own links to other
//! sessions (`codiby-session:`) and files (`codiby-file:`).

use std::ops::Range;
use std::sync::LazyLock;

use regex::Regex;

use super::doc::RichText;

static URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"https?://[^\s<>"]+"#).unwrap());
static ISSUE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"#\d{1,7}\b").unwrap());

/// Another session or a file: opens in the app, like the same link in a chat.
pub fn is_app_link(url: &str) -> bool {
    url.starts_with("codiby-session:") || url.starts_with("codiby-file:")
}

/// `href` as something safe to hand to the browser: the text comes from an
/// agent, so only web and mail addresses and the app's own links open. `github.com/x` gets its scheme.
fn openable(href: &str) -> Option<String> {
    let h = href.trim();
    if let Some(id) = h.strip_prefix("codiby-session:") {
        let id = id.trim();
        return (!id.is_empty()).then(|| format!("codiby-session:{id}"));
    }
    if let Some(path) = h.strip_prefix("codiby-file:").or_else(|| h.strip_prefix("codiby-snippet:")) {
        let path = path.trim().trim_start_matches('<').trim_end_matches('>');
        return (!path.is_empty()).then(|| format!("codiby-file:{path}"));
    }
    let lower = h.to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") || lower.starts_with("mailto:") {
        return Some(h.to_owned());
    }
    let host = h.split(['/', '?', '#']).next().unwrap_or("");
    let bare_domain = !h.contains(char::is_whitespace) && !host.contains([':', '@']) && host.contains('.') && !host.starts_with('.') && !host.ends_with('.');
    bare_domain.then(|| format!("https://{h}"))
}

/// Every link in a field, as (bytes, address). `repo` is the session's GitHub
/// page; `link_cell` marks a table cell whose column is of links, where a bare
/// "example.com/x" counts too.
pub fn links_in(rich: &RichText, repo: Option<&str>, link_cell: bool) -> Vec<(Range<usize>, String)> {
    let mut out: Vec<(Range<usize>, String)> =
        rich.spans.iter().filter_map(|(r, m)| Some((r.clone(), openable(m.link.as_deref()?)?))).collect();
    let free = |out: &[(Range<usize>, String)], r: &Range<usize>| !out.iter().any(|(o, _)| o.start < r.end && r.start < o.end);
    for m in URL.find_iter(&rich.text) {
        // The sentence's own punctuation is not part of the address.
        let url = m.as_str().trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '\'']);
        let range = m.start()..m.start() + url.len();
        if free(&out, &range) {
            out.push((range, url.to_owned()));
        }
    }
    if let Some(repo) = repo {
        for m in ISSUE.find_iter(&rich.text) {
            let glued = rich.text[..m.start()].chars().last().is_some_and(|c| c.is_alphanumeric() || matches!(c, '#' | '&' | '/'));
            if !glued && free(&out, &m.range()) {
                // GitHub sends /issues/N on to the pull request when it is one.
                out.push((m.range(), format!("{repo}/issues/{}", &m.as_str()[1..])));
            }
        }
    }
    if link_cell && out.is_empty() {
        if let Some(url) = openable(&rich.text) {
            out.push((0..rich.text.len(), url));
        }
    }
    out.sort_by_key(|(r, _)| r.start);
    out
}

#[cfg(test)]
mod tests {
    use super::super::doc::Marks;
    use super::*;

    fn urls(text: &str, repo: Option<&str>, cell: bool) -> Vec<(String, String)> {
        links_in(&RichText::plain(text), repo, cell).into_iter().map(|(r, u)| (text[r].to_owned(), u)).collect()
    }
    fn pair(a: &str, b: &str) -> (String, String) {
        (a.to_owned(), b.to_owned())
    }

    #[test]
    fn marked_links_only_open_the_web() {
        let mark = |href: &str| RichText { text: "ver aquí".into(), spans: vec![(4..9, Marks { link: Some(href.into()), ..Marks::default() })] };
        assert_eq!(links_in(&mark("https://x.y/z"), None, false), vec![(4..9, "https://x.y/z".to_owned())]);
        assert_eq!(links_in(&mark("github.com/o/r"), None, false)[0].1, "https://github.com/o/r");
        assert_eq!(links_in(&mark("codiby-session: ab-1 "), None, false)[0].1, "codiby-session:ab-1");
        assert_eq!(links_in(&mark("codiby-snippet:</tmp/a b.md>"), None, false)[0].1, "codiby-file:/tmp/a b.md");
        for bad in ["codiby-session:", "file:///etc/passwd", "javascript:alert(1)", "codiby://x", ""] {
            assert!(links_in(&mark(bad), None, false).is_empty(), "{bad}");
        }
    }

    #[test]
    fn bare_urls_leave_the_punctuation_out() {
        assert_eq!(urls("mira https://a.b/c?d=1, y (http://e.f).", None, false), [pair("https://a.b/c?d=1", "https://a.b/c?d=1"), pair("http://e.f", "http://e.f")]);
    }

    #[test]
    fn issue_numbers_need_a_repo() {
        let repo = Some("https://github.com/o/r");
        assert_eq!(urls("#368 y sobre #356", repo, false), [pair("#368", "https://github.com/o/r/issues/368"), pair("#356", "https://github.com/o/r/issues/356")]);
        assert!(urls("#368", None, false).is_empty());
        assert!(urls("color#123 y #12ab", repo, false).is_empty());
        assert_eq!(urls("https://a.b/#12", repo, false).len(), 1);
    }

    #[test]
    fn a_link_column_accepts_a_bare_domain() {
        assert_eq!(urls("example.com/x", None, true), [pair("example.com/x", "https://example.com/x")]);
        assert!(urls("example.com/x", None, false).is_empty());
        assert!(urls("sin link", None, true).is_empty());
    }
}
