//! Grammar of the ```ui fenced block (port of `lib/ui-block.ts`): a visual
//! explanation built from a fixed component set; text between components is
//! markdown.
//!
//! ```text
//! <cx-callout tone="warn|info|ok">text</cx-callout>
//! <cx-flow label="…"><step title="…" sub="…" hot>detail</step>…</cx-flow>
//! <cx-bars label="…" views="Before,After" unit="%"><bar label="…" tone="red" values="63,2"/>…</cx-bars>
//! <cx-stats label="…"><stat label="…" value="…" delta="…" good|bad/>…</cx-stats>
//! <cx-files label="…"><file path="…" status="M|A|D">why</file>…</cx-files>
//! <cx-choice label="…"><choice title="…" recommended>detail</choice>…</cx-choice>
//! <cx-html>…anything…</cx-html>
//! ```

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Accent,
    Red,
    Amber,
    Green,
    Blue,
    Muted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalloutTone {
    Warn,
    Info,
    Ok,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trend {
    Good,
    Bad,
    None,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FlowStep {
    pub title: String,
    pub sub: String,
    pub hot: bool,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Bar {
    pub label: String,
    pub tone: Tone,
    pub values: Vec<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Stat {
    pub label: String,
    pub value: String,
    pub delta: String,
    pub trend: Trend,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FileItem {
    pub path: String,
    pub status: String,
    pub note: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub title: String,
    pub recommended: bool,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum UiNode {
    Md(String),
    Callout { tone: CalloutTone, text: String },
    Flow { label: String, steps: Vec<FlowStep> },
    Bars { label: String, views: Vec<String>, unit: String, bars: Vec<Bar> },
    Stats { label: String, stats: Vec<Stat> },
    Files { label: String, files: Vec<FileItem> },
    Choice { label: String, choices: Vec<Choice> },
    Html(String),
}

type Attrs = HashMap<String, String>;

static ENTITY_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)&(#x[0-9a-f]+|#\d+|[a-z]+);").unwrap());
static ATTR_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"([a-zA-Z][\w-]*)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s"'>/]+)))?"#).unwrap());
static TAG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]*>").unwrap());
static WS_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());
static OPEN_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)<cx-([a-z]+)\b((?:[^>"']|"[^"]*"|'[^']*')*)>"#).unwrap());

pub fn decode_entities(text: &str) -> String {
    ENTITY_RE
        .replace_all(text, |c: &regex::Captures| {
            let name = &c[1];
            if let Some(num) = name.strip_prefix('#') {
                let code = match num.strip_prefix(['x', 'X']) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok(),
                    None => num.parse::<u32>().ok(),
                };
                return code.and_then(char::from_u32).map(String::from).unwrap_or_else(|| c[0].to_owned());
            }
            match name.to_lowercase().as_str() {
                "amp" => "&",
                "lt" => "<",
                "gt" => ">",
                "quot" => "\"",
                "apos" => "'",
                "nbsp" => "\u{a0}",
                _ => return c[0].to_owned(),
            }
            .to_owned()
        })
        .into_owned()
}

pub fn parse_attrs(raw: &str) -> Attrs {
    ATTR_RE
        .captures_iter(raw)
        .map(|m| {
            let v = m.get(2).or(m.get(3)).or(m.get(4)).map(|v| v.as_str()).unwrap_or("");
            (m[1].to_lowercase(), decode_entities(v))
        })
        .collect()
}

/// Inner text of an item: tags dropped, entities decoded, whitespace collapsed.
fn plain(inner: &str) -> String {
    let no_tags = TAG_RE.replace_all(inner, "");
    WS_RE.replace_all(&decode_entities(&no_tags), " ").trim().to_owned()
}

struct Item {
    attrs: Attrs,
    text: String,
}

thread_local! {
    static TAG_RES: std::cell::RefCell<std::collections::HashMap<String, Regex>> = Default::default();
}

/// Compiles the regex `make` builds for `key` once per thread.
fn cached_re(key: String, make: impl FnOnce() -> String) -> Regex {
    TAG_RES.with(|m| m.borrow_mut().entry(key).or_insert_with(|| Regex::new(&make()).unwrap()).clone())
}

fn items(inner: &str, tag: &str) -> Vec<Item> {
    let re = cached_re(format!("item:{tag}"), || format!(r#"(?i)<{tag}\b((?:[^>"']|"[^"]*"|'[^']*')*?)(/>|>([\s\S]*?)</{tag}\s*>)"#));
    re.captures_iter(inner)
        .map(|m| Item { attrs: parse_attrs(&m[1]), text: plain(m.get(3).map(|x| x.as_str()).unwrap_or("")) })
        .collect()
}

fn has(a: &Attrs, name: &str) -> bool {
    a.get(name).is_some_and(|v| v != "false")
}

fn get(a: &Attrs, name: &str) -> String {
    a.get(name).cloned().unwrap_or_default()
}

fn tone(raw: Option<&String>) -> Tone {
    match raw.map(String::as_str) {
        Some("red") => Tone::Red,
        Some("amber") => Tone::Amber,
        Some("green") => Tone::Green,
        Some("blue") => Tone::Blue,
        Some("muted") => Tone::Muted,
        _ => Tone::Accent,
    }
}

/// `Number(v.trim())` with non-finite values as 0.
fn number(v: &str) -> f64 {
    let t = v.trim();
    if t.is_empty() {
        return 0.;
    }
    t.parse::<f64>().ok().filter(|n| n.is_finite()).unwrap_or(0.)
}

fn build(name: &str, attrs: &Attrs, inner: &str) -> Option<UiNode> {
    let label = get(attrs, "label");
    match name {
        "callout" => {
            let tone = match attrs.get("tone").map(String::as_str) {
                Some("warn") => CalloutTone::Warn,
                Some("ok") => CalloutTone::Ok,
                _ => CalloutTone::Info,
            };
            Some(UiNode::Callout { tone, text: plain(inner) })
        }
        "flow" => {
            let steps: Vec<_> = items(inner, "step")
                .into_iter()
                .map(|i| FlowStep { title: get(&i.attrs, "title"), sub: get(&i.attrs, "sub"), hot: has(&i.attrs, "hot"), text: i.text })
                .collect();
            (!steps.is_empty()).then_some(UiNode::Flow { label, steps })
        }
        "bars" => {
            let views: Vec<String> = get(attrs, "views").split(',').map(|v| v.trim().to_owned()).filter(|v| !v.is_empty()).collect();
            let bars: Vec<Bar> = items(inner, "bar")
                .into_iter()
                .map(|i| {
                    let raw = i.attrs.get("values").or(i.attrs.get("value")).cloned().unwrap_or_default();
                    Bar { label: get(&i.attrs, "label"), tone: tone(i.attrs.get("tone")), values: raw.split(',').map(number).collect() }
                })
                .collect();
            if bars.is_empty() {
                return None;
            }
            let width = bars.iter().map(|b| b.values.len()).chain([1, views.len()]).max().unwrap_or(1);
            let bars = bars
                .into_iter()
                .map(|mut b| {
                    b.values.resize(width, 0.);
                    b
                })
                .collect();
            Some(UiNode::Bars { label, views: if views.len() > 1 { views } else { vec![] }, unit: get(attrs, "unit"), bars })
        }
        "stats" => {
            let stats: Vec<_> = items(inner, "stat")
                .into_iter()
                .map(|i| Stat {
                    label: get(&i.attrs, "label"),
                    value: get(&i.attrs, "value"),
                    delta: get(&i.attrs, "delta"),
                    trend: if has(&i.attrs, "good") {
                        Trend::Good
                    } else if has(&i.attrs, "bad") {
                        Trend::Bad
                    } else {
                        Trend::None
                    },
                })
                .collect();
            (!stats.is_empty()).then_some(UiNode::Stats { label, stats })
        }
        "files" => {
            let files: Vec<_> = items(inner, "file")
                .into_iter()
                .map(|i| FileItem {
                    path: get(&i.attrs, "path"),
                    status: get(&i.attrs, "status").to_uppercase().chars().take(1).collect(),
                    note: i.text,
                })
                .filter(|f| !f.path.is_empty())
                .collect();
            (!files.is_empty()).then_some(UiNode::Files { label, files })
        }
        "choice" => {
            let choices: Vec<_> = items(inner, "choice")
                .into_iter()
                .map(|i| {
                    let title = get(&i.attrs, "title");
                    if title.is_empty() {
                        Choice { title: i.text, recommended: has(&i.attrs, "recommended"), text: String::new() }
                    } else {
                        Choice { title, recommended: has(&i.attrs, "recommended"), text: i.text }
                    }
                })
                .filter(|c| !c.title.is_empty())
                .collect();
            (!choices.is_empty()).then_some(UiNode::Choice { label, choices })
        }
        "html" => (!inner.trim().is_empty()).then(|| UiNode::Html(inner.to_owned())),
        _ => None,
    }
}

pub fn parse_ui_block(source: &str) -> Vec<UiNode> {
    let mut nodes = Vec::new();
    let push_md = |nodes: &mut Vec<UiNode>, t: &str| {
        if !t.trim().is_empty() {
            nodes.push(UiNode::Md(t.trim().to_owned()));
        }
    };
    let mut pos = 0;
    let mut search = 0;
    while let Some(m) = OPEN_RE.captures_at(source, search) {
        let whole = m.get(0).unwrap();
        let name = m[1].to_lowercase();
        let close = cached_re(format!("close:{name}"), || format!(r"(?i)</cx-{name}\s*>"));
        let body_start = whole.end();
        let rest = &source[body_start..];
        // An unclosed component swallows the rest of the block, the way an
        // unclosed fence does, rather than leaking its markup as text.
        let (inner, after) = match close.find(rest) {
            Some(c) => (&rest[..c.start()], body_start + c.end()),
            None => (rest, source.len()),
        };
        push_md(&mut nodes, &source[pos..whole.start()]);
        if let Some(node) = build(&name, &parse_attrs(&m[2]), inner) {
            nodes.push(node);
        }
        pos = after;
        search = after;
    }
    push_md(&mut nodes, &source[pos..]);
    nodes
}

/// The message a cx-choice sends: `<label>: <title>`, or the bare title.
pub fn choice_message(label: &str, title: &str) -> String {
    if label.is_empty() { title.to_owned() } else { format!("{label}: {title}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kind(n: &UiNode) -> &'static str {
        match n {
            UiNode::Md(_) => "md",
            UiNode::Callout { .. } => "callout",
            UiNode::Flow { .. } => "flow",
            UiNode::Bars { .. } => "bars",
            UiNode::Stats { .. } => "stats",
            UiNode::Files { .. } => "files",
            UiNode::Choice { .. } => "choice",
            UiNode::Html(_) => "html",
        }
    }

    #[test]
    fn markdown_between_components_is_kept() {
        let nodes = parse_ui_block("Intro **text**\n<cx-callout tone=\"warn\">Heads up</cx-callout>\nOutro");
        assert_eq!(nodes.iter().map(kind).collect::<Vec<_>>(), ["md", "callout", "md"]);
        assert_eq!(nodes[1], UiNode::Callout { tone: CalloutTone::Warn, text: "Heads up".into() });
    }

    #[test]
    fn flow_steps_carry_title_sub_hot_and_text() {
        let nodes = parse_ui_block(
            r#"<cx-flow label="Path">
      <step title="FSEvents" sub="kernel">Cheap.</step>
      <step title="Glob filter" sub="micromatch" hot>Owns <b>63%</b> of CPU.</step>
    </cx-flow>"#,
        );
        assert_eq!(
            nodes,
            vec![UiNode::Flow {
                label: "Path".into(),
                steps: vec![
                    FlowStep { title: "FSEvents".into(), sub: "kernel".into(), hot: false, text: "Cheap.".into() },
                    FlowStep { title: "Glob filter".into(), sub: "micromatch".into(), hot: true, text: "Owns 63% of CPU.".into() },
                ],
            }]
        );
    }

    #[test]
    fn bars_accept_self_closing_items_and_pad_values() {
        let nodes = parse_ui_block(
            r#"<cx-bars views="Before, After" unit="%">
      <bar label="Glob" tone="red" values="63,2"/>
      <bar label="Other" tone="neon" values="4"></bar>
    </cx-bars>"#,
        );
        assert_eq!(
            nodes,
            vec![UiNode::Bars {
                label: "".into(),
                views: vec!["Before".into(), "After".into()],
                unit: "%".into(),
                bars: vec![
                    Bar { label: "Glob".into(), tone: Tone::Red, values: vec![63., 2.] },
                    Bar { label: "Other".into(), tone: Tone::Accent, values: vec![4., 0.] },
                ],
            }]
        );
    }

    #[test]
    fn stats_files_and_choices() {
        let nodes = parse_ui_block(
            r#"
<cx-stats><stat label="CPU" value="38%" delta="→ 1.1%" good></stat></cx-stats>
<cx-files><file path="a/b.ts" status="m">skip set</file><file status="A">no path</file></cx-files>
<cx-choice label="Ignore list"><choice title="Hard-coded" recommended>Five lines.</choice><choice>Bare</choice></cx-choice>"#,
        );
        assert_eq!(
            nodes,
            vec![
                UiNode::Stats { label: "".into(), stats: vec![Stat { label: "CPU".into(), value: "38%".into(), delta: "→ 1.1%".into(), trend: Trend::Good }] },
                UiNode::Files { label: "".into(), files: vec![FileItem { path: "a/b.ts".into(), status: "M".into(), note: "skip set".into() }] },
                UiNode::Choice {
                    label: "Ignore list".into(),
                    choices: vec![
                        Choice { title: "Hard-coded".into(), recommended: true, text: "Five lines.".into() },
                        Choice { title: "Bare".into(), recommended: false, text: "".into() },
                    ],
                },
            ]
        );
    }

    #[test]
    fn cx_html_keeps_its_body_verbatim() {
        let body = r#"<style>.a>.b{color:var(--red)}</style><div data-x="1>0">hi</div><script>if (1 < 2) go()</script>"#;
        assert_eq!(parse_ui_block(&format!("<cx-html>{body}</cx-html>")), vec![UiNode::Html(body.into())]);
    }

    #[test]
    fn unknown_and_empty_components_are_dropped_and_entities_decode() {
        let nodes = parse_ui_block("<cx-marquee>x</cx-marquee><cx-flow></cx-flow><cx-callout>a &amp; b &lt;c&gt;</cx-callout>");
        assert_eq!(nodes, vec![UiNode::Callout { tone: CalloutTone::Info, text: "a & b <c>".into() }]);
    }

    #[test]
    fn an_unclosed_component_swallows_the_rest() {
        let nodes = parse_ui_block("Before\n<cx-callout tone=\"ok\">Done");
        assert_eq!(nodes, vec![UiNode::Md("Before".into()), UiNode::Callout { tone: CalloutTone::Ok, text: "Done".into() }]);
    }

    #[test]
    fn a_choice_sends_label_and_title() {
        assert_eq!(choice_message("Ignore list", "Hard-coded"), "Ignore list: Hard-coded");
        assert_eq!(choice_message("", "Hard-coded"), "Hard-coded");
    }
}
