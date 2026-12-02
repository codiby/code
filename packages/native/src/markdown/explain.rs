//! Grammar for the ```explain fenced block (port of `lib/explain.ts`).
//!
//! An explain block is a complex answer broken into beats shown one at a
//! time. A step with `= option` lines is a decision: answering it ends the
//! turn, and the continuation arrives later as another block carrying
//! `continues <id>`, folded into the same figure.
//!
//! ```text
//! goal Bajar los watches sin romper el auto-reload
//! # Un watch por carpeta
//! El watcher pide un aviso por cada carpeta del proyecto.
//! |+const SKIP = new Set(['node_modules', '.git'])
//! # ¿De dónde sale la lista a ignorar?
//! = Fija, en el código · Simple, se versiona con el repo
//! = Configurable por proyecto · Cada repo la ajusta
//! ```

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

use regex::Regex;

use super::fences::{Segment, split_block_segments};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExplainOption {
    pub label: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ExplainStep {
    pub title: String,
    /// Prose lines in order; `""` is a paragraph break.
    pub body: Vec<String>,
    /// Verbatim code lines (`|` sigil); a leading +/- tints them like a diff.
    pub code: Vec<String>,
    /// Non-empty: this step is a decision and blocks advancing.
    pub options: Vec<ExplainOption>,
    /// Agent-authored extras for the "I didn't get this" panel.
    pub asks: Vec<String>,
}

impl ExplainStep {
    pub fn is_decision(&self) -> bool {
        !self.options.is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ExplainBlock {
    pub goal: String,
    pub continues: Option<String>,
    pub steps: Vec<ExplainStep>,
    pub error: Option<String>,
}

static GOAL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^goal\s+(.+)$").unwrap());
static CONTINUES_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^continues\s+(\S+)$").unwrap());
static TITLE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^#\s+(.+)$").unwrap());
static OPTION_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^=\s+(.+)$").unwrap());
static ASK_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\?\s+(.+)$").unwrap());

/// `Label · description`: the middle dot is optional.
fn parse_option(raw: &str) -> ExplainOption {
    match raw.split_once('·') {
        None => ExplainOption { label: raw.trim().into(), description: None },
        Some((l, d)) => {
            let d = d.trim();
            ExplainOption { label: l.trim().into(), description: (!d.is_empty()).then(|| d.into()) }
        }
    }
}

pub fn parse_explain(source: &str) -> ExplainBlock {
    let fail = |e: &str| ExplainBlock { error: Some(e.into()), ..Default::default() };
    let mut goal = String::new();
    let mut continues = None;
    let mut steps: Vec<ExplainStep> = Vec::new();

    for raw in source.trim_end().split('\n') {
        let line = raw.trim_end();
        if let Some(t) = TITLE_RE.captures(line.trim_start()) {
            steps.push(ExplainStep { title: t[1].trim().into(), ..Default::default() });
            continue;
        }
        let Some(step) = steps.last_mut() else {
            // Directives only mean something before the first step.
            if let Some(g) = GOAL_RE.captures(line.trim()) {
                goal = g[1].trim().into();
                continue;
            }
            if let Some(c) = CONTINUES_RE.captures(line.trim()) {
                continues = Some(c[1].to_owned());
                continue;
            }
            if !line.trim().is_empty() {
                return fail("content before the first `# step`");
            }
            continue;
        };
        if let Some(code) = line.strip_prefix('|') {
            step.code.push(code.into());
            continue;
        }
        if let Some(o) = OPTION_RE.captures(line.trim_start()) {
            step.options.push(parse_option(&o[1]));
            continue;
        }
        if let Some(a) = ASK_RE.captures(line.trim_start()) {
            step.asks.push(a[1].trim().into());
            continue;
        }
        if line.trim().is_empty() {
            if step.body.last().is_some_and(|l| !l.is_empty()) {
                step.body.push(String::new());
            }
            continue;
        }
        step.body.push(line.trim().into());
    }

    if steps.is_empty() {
        return fail("no `# step` lines");
    }
    if goal.is_empty() && continues.is_none() {
        return fail("missing `goal <text>`");
    }
    for s in &mut steps {
        while s.body.last().is_some_and(String::is_empty) {
            s.body.pop();
        }
    }
    ExplainBlock { goal, continues, steps, error: None }
}

// ---------------------------------------------------------------------------
// Anchors. An answer or a rewrite request is a real turn to the model, but it
// must not draw bubbles: the outgoing message carries an HTML comment naming
// the block and step, and the thread routes it to the block instead.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnchorKind {
    Answer,
    Rewrite,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExplainAnchor {
    pub block_id: String,
    pub step: usize,
    pub kind: AnchorKind,
}

static ANCHOR_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<!--\s*explain\s+block=(\S+)\s+step=(\d+)\s+kind=(answer|rewrite)\s*-->").unwrap());

/// The message that authored a block plus its index in that message.
pub fn explain_block_id(message_id: &str, index: usize) -> String {
    format!("{message_id}:{index}")
}

pub fn format_anchor(a: &ExplainAnchor) -> String {
    let kind = match a.kind {
        AnchorKind::Answer => "answer",
        AnchorKind::Rewrite => "rewrite",
    };
    format!("<!-- explain block={} step={} kind={kind} -->", a.block_id, a.step)
}

pub fn parse_anchor(text: &str) -> Option<ExplainAnchor> {
    let m = ANCHOR_RE.captures(text)?;
    Some(ExplainAnchor {
        block_id: m[1].into(),
        step: m[2].parse().ok()?,
        kind: if &m[3] == "answer" { AnchorKind::Answer } else { AnchorKind::Rewrite },
    })
}

#[cfg(test)]
pub fn is_anchored_message(text: &str) -> bool {
    ANCHOR_RE.is_match(text)
}

/// The message sent when the reader picks `label` on decision `step`.
pub fn answer_message(block_id: &str, step: usize, label: &str) -> String {
    let anchor = format_anchor(&ExplainAnchor { block_id: block_id.into(), step, kind: AnchorKind::Answer });
    format!("{label}\n\n{anchor}")
}

/// The message sent when the reader asks for `step` to be explained again.
pub fn rewrite_message(block_id: &str, step: usize, ask: &str) -> String {
    let anchor = format_anchor(&ExplainAnchor { block_id: block_id.into(), step, kind: AnchorKind::Rewrite });
    format!("{ask}\n\n{anchor}")
}

// ---------------------------------------------------------------------------
// Live state, derived from the transcript: answers and continuations ARE the
// messages that carried them.

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ExplainParts {
    /// Block id → raw sources of the blocks continuing it, in arrival order.
    pub continuations: HashMap<String, Vec<String>>,
    /// Block id → step index → the option label the reader picked.
    pub answers: HashMap<String, HashMap<usize, String>>,
}

pub struct SourceMessage<'a> {
    pub id: &'a str,
    pub role: &'a str,
    pub content: &'a str,
    pub is_thinking: bool,
}

/// Everything the explain blocks in a thread need, plus the ids of messages
/// that must not be drawn: the reader's answers, the reasoning of the turn
/// they opened, and messages that were nothing but a continuation block.
pub fn collect_explain_parts<'a>(messages: impl IntoIterator<Item = SourceMessage<'a>>) -> (ExplainParts, HashSet<String>) {
    let mut parts = ExplainParts::default();
    let mut hidden = HashSet::new();
    let mut in_anchored_turn = false;

    for m in messages {
        if m.content.is_empty() {
            continue;
        }
        if m.is_thinking {
            if in_anchored_turn {
                hidden.insert(m.id.to_owned());
            }
            continue;
        }
        if let Some(anchor) = parse_anchor(m.content) {
            hidden.insert(m.id.to_owned());
            in_anchored_turn = true;
            if anchor.kind == AnchorKind::Answer {
                let stripped = ANCHOR_RE.replace(m.content, "");
                let label = stripped.trim().split('\n').next().unwrap_or("").trim().to_owned();
                parts.answers.entry(anchor.block_id).or_default().insert(anchor.step, label);
            }
            continue;
        }
        if m.role == "assistant" {
            in_anchored_turn = false;
        }
        if !m.content.contains("continues") {
            continue;
        }
        let mut found = false;
        let mut leftover = String::new();
        for seg in split_block_segments(m.content, &["explain"]) {
            if let Segment::Block { source, .. } = &seg {
                if let Some(c) = parse_explain(source).continues {
                    parts.continuations.entry(c).or_default().push(source.clone());
                    found = true;
                    continue;
                }
            }
            if let Segment::Md(t) = &seg {
                leftover.push_str(t);
            }
            leftover.push('\n');
        }
        if found && leftover.trim().is_empty() {
            hidden.insert(m.id.to_owned());
        }
    }
    (parts, hidden)
}

/// Folds continuation blocks into the block they continue. A continuation's
/// own goal is ignored: the objective belongs to the original block.
pub fn merge_explain(base: &ExplainBlock, parts: &[ExplainBlock]) -> ExplainBlock {
    let mut out = base.clone();
    for p in parts.iter().filter(|p| p.error.is_none()) {
        out.steps.extend(p.steps.iter().cloned());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn opt(label: &str, d: Option<&str>) -> ExplainOption {
        ExplainOption { label: label.into(), description: d.map(Into::into) }
    }

    #[test]
    fn reads_the_goal_and_the_steps() {
        let b = parse_explain("goal Bajar los watches\n# Un watch por carpeta\nPide un aviso por carpeta.");
        assert_eq!(b.error, None);
        assert_eq!(b.goal, "Bajar los watches");
        assert_eq!(b.steps.len(), 1);
        assert_eq!(b.steps[0].title, "Un watch por carpeta");
        assert_eq!(b.steps[0].body, ["Pide un aviso por carpeta."]);
    }

    #[test]
    fn rejects_a_block_with_no_steps() {
        assert!(parse_explain("goal solo el objetivo").error.is_some());
    }

    #[test]
    fn rejects_a_block_with_neither_goal_nor_continues() {
        assert!(parse_explain("# un paso\ncuerpo").error.is_some());
    }

    #[test]
    fn rejects_prose_before_the_first_step() {
        assert!(parse_explain("goal g\nsuelto\n# paso").error.is_some());
    }

    #[test]
    fn a_continuation_needs_no_goal() {
        let b = parse_explain("continues m1:0\n# sigue\ncuerpo");
        assert_eq!(b.error, None);
        assert_eq!(b.continues.as_deref(), Some("m1:0"));
    }

    #[test]
    fn collects_code_lines_separately_from_prose() {
        let b = parse_explain("goal g\n# paso\ntexto\n|+const SKIP = new Set(['a'])\n|-  old line");
        assert_eq!(b.steps[0].body, ["texto"]);
        assert_eq!(b.steps[0].code, ["+const SKIP = new Set(['a'])", "-  old line"]);
    }

    #[test]
    fn an_option_splits_label_from_description_on_the_middle_dot() {
        let b = parse_explain("goal g\n# ¿cuál?\n= Fija, en el código · Se versiona con el repo\n= Configurable");
        assert_eq!(b.steps[0].options, vec![opt("Fija, en el código", Some("Se versiona con el repo")), opt("Configurable", None)]);
    }

    #[test]
    fn a_step_with_options_is_a_decision() {
        let b = parse_explain("goal g\n# explica\ntexto\n# decide\n= A\n= B");
        assert!(!b.steps[0].is_decision());
        assert!(b.steps[1].is_decision());
    }

    #[test]
    fn collects_agent_authored_asks() {
        let b = parse_explain("goal g\n# paso\ntexto\n? Explícame qué es FSEvents");
        assert_eq!(b.steps[0].asks, ["Explícame qué es FSEvents"]);
    }

    #[test]
    fn a_blank_line_separates_paragraphs_and_never_trails() {
        let b = parse_explain("goal g\n# paso\nuno\n\n\ndos\n\n");
        assert_eq!(b.steps[0].body, ["uno", "", "dos"]);
    }

    #[test]
    fn a_title_line_inside_the_body_opens_a_new_step() {
        let b = parse_explain("goal g\n# a\ncuerpo\n# b\notro");
        assert_eq!(b.steps.iter().map(|s| s.title.as_str()).collect::<Vec<_>>(), ["a", "b"]);
    }

    fn base() -> ExplainBlock {
        parse_explain("goal g\n# uno\ncuerpo")
    }
    fn titles(b: &ExplainBlock) -> Vec<&str> {
        b.steps.iter().map(|s| s.title.as_str()).collect()
    }

    #[test]
    fn merge_appends_steps_and_keeps_the_goal() {
        let merged = merge_explain(&base(), &[parse_explain("continues m1:0\n# dos\ncuerpo")]);
        assert_eq!(merged.goal, "g");
        assert_eq!(titles(&merged), ["uno", "dos"]);
    }

    #[test]
    fn a_continuation_cannot_repin_the_objective() {
        let part = parse_explain("goal OTRO\ncontinues m1:0\n# dos\ncuerpo");
        assert_eq!(merge_explain(&base(), &[part]).goal, "g");
    }

    #[test]
    fn merge_drops_a_malformed_continuation() {
        assert_eq!(titles(&merge_explain(&base(), &[parse_explain("basura")])), ["uno"]);
    }

    #[test]
    fn merge_with_no_parts_is_unchanged() {
        assert_eq!(merge_explain(&base(), &[]), base());
    }

    struct M(&'static str, &'static str, String, bool);
    fn collect(ms: &[M]) -> (ExplainParts, HashSet<String>) {
        collect_explain_parts(ms.iter().map(|m| SourceMessage { id: m.0, role: m.1, content: &m.2, is_thinking: m.3 }))
    }
    fn owner() -> M {
        M("m1", "assistant", "```explain\ngoal g\n# decide\n= A\n= B\n```".into(), false)
    }
    fn answer() -> M {
        M("m2", "user", answer_message("m1:0", 0, "A"), false)
    }
    fn continuation() -> M {
        M("m3", "assistant", "```explain\ncontinues m1:0\n# sigue\ncuerpo\n```".into(), false)
    }

    #[test]
    fn the_answer_message_has_the_exact_web_format() {
        assert_eq!(answer_message("m1:0", 2, "Fija"), "Fija\n\n<!-- explain block=m1:0 step=2 kind=answer -->");
        assert_eq!(rewrite_message("m1:0", 0, "Show me the code."), "Show me the code.\n\n<!-- explain block=m1:0 step=0 kind=rewrite -->");
    }

    #[test]
    fn records_the_picked_label_against_its_block_and_step() {
        let (parts, _) = collect(&[owner(), answer()]);
        assert_eq!(parts.answers["m1:0"], HashMap::from([(0, "A".to_owned())]));
    }

    #[test]
    fn hides_the_answer_message() {
        assert_eq!(collect(&[owner(), answer()]).1, HashSet::from(["m2".to_owned()]));
    }

    #[test]
    fn hides_a_message_that_is_only_a_continuation_and_keeps_its_source() {
        let (parts, hidden) = collect(&[owner(), answer(), continuation()]);
        assert!(hidden.contains("m3"));
        assert_eq!(parts.continuations["m1:0"], ["continues m1:0\n# sigue\ncuerpo"]);
    }

    #[test]
    fn a_continuation_wrapped_in_prose_stays_visible() {
        let chatty = M("m3", "assistant", format!("Ojo con esto.\n{}", continuation().2), false);
        let (parts, hidden) = collect(&[owner(), chatty]);
        assert!(!hidden.contains("m3"));
        assert_eq!(parts.continuations["m1:0"].len(), 1);
    }

    #[test]
    fn a_rewrite_anchor_hides_without_recording_an_answer() {
        let ask = M("m4", "user", rewrite_message("m1:0", 0, "Con una analogía"), false);
        let (parts, hidden) = collect(&[owner(), ask]);
        assert!(hidden.contains("m4"));
        assert!(!parts.answers.contains_key("m1:0"));
    }

    #[test]
    fn hides_the_reasoning_of_an_anchored_turn() {
        let thought = M("th", "assistant", "mmm".into(), true);
        assert!(collect(&[owner(), answer(), thought, continuation()]).1.contains("th"));
    }

    #[test]
    fn keeps_reasoning_of_an_ordinary_turn() {
        let thought = M("th", "assistant", "mmm".into(), true);
        assert!(!collect(&[owner(), thought]).1.contains("th"));
    }

    #[test]
    fn a_visible_reply_closes_the_anchored_turn() {
        let (_, hidden) = collect(&[
            owner(),
            answer(),
            M("reply", "assistant", "listo".into(), false),
            M("th2", "assistant", "mmm".into(), true),
        ]);
        assert!(!hidden.contains("th2"));
    }

    #[test]
    fn leaves_an_ordinary_conversation_alone() {
        let (parts, hidden) = collect(&[M("a", "user", "hola".into(), false), M("b", "assistant", "que tal".into(), false)]);
        assert!(hidden.is_empty());
        assert_eq!(parts, ExplainParts::default());
    }

    #[test]
    fn an_id_is_the_message_plus_the_block_index() {
        assert_eq!(explain_block_id("msg_7", 2), "msg_7:2");
    }

    #[test]
    fn anchors_round_trip() {
        let a = ExplainAnchor { block_id: "msg_7:2".into(), step: 3, kind: AnchorKind::Answer };
        assert_eq!(parse_anchor(&format_anchor(&a)), Some(a));
    }

    #[test]
    fn finds_the_anchor_with_prose_around_it() {
        let text = format!("Elegí \"Fija, en el código\".\n\n{}", format_anchor(&ExplainAnchor { block_id: "m:0".into(), step: 1, kind: AnchorKind::Rewrite }));
        assert_eq!(parse_anchor(&text), Some(ExplainAnchor { block_id: "m:0".into(), step: 1, kind: AnchorKind::Rewrite }));
        assert!(is_anchored_message(&text));
    }

    #[test]
    fn an_ordinary_message_is_not_anchored() {
        assert_eq!(parse_anchor("explain block=nope"), None);
        assert!(!is_anchored_message("hola"));
    }
}
