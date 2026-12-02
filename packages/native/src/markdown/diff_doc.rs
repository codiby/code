//! Grammar for the ```diffdoc fenced block (port of `lib/diff-doc.ts`).
//!
//! A diffdoc is a diff the agent types into its own answer, so the change
//! reads as part of the document: a typeset figure with prose notes anchored
//! between the hunks.
//!
//! ```text
//! file packages/core/session/watcher.ts
//! @@ 28
//! +const SKIP = new Set(['node_modules', '.git'])
//!
//! > A `Set` rather than a glob: micromatch ran once per entry of the tree.
//! ~ 12
//! @@ 44 46
//!  async function walk(dir: string) {
//! -  for (const e of await readdir(dir)) {
//! +  for (const e of await readdir(dir, { withFileTypes: true })) {
//! ```

use std::sync::LazyLock;

use regex::Regex;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodeKind {
    Ctx,
    Add,
    Del,
}

/// A code line. `mark` is the intra-line changed span, in chars.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeRow {
    pub kind: CodeKind,
    pub old_no: Option<u32>,
    pub new_no: Option<u32>,
    pub code: String,
    pub mark: Option<(usize, usize)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    Code(CodeRow),
    /// Prose typeset inside the diff, anchored to the lines just above it.
    Note(String),
    /// A run of unchanged lines the agent chose not to reproduce.
    Gap(u32),
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DiffDocBlock {
    pub path: String,
    /// Fence-language hint for the highlighter ('' when unknown).
    pub lang: String,
    pub rows: Vec<Row>,
    pub added: u32,
    pub removed: u32,
    /// Set when the source is malformed; callers fall back to a plain block.
    pub error: Option<String>,
}

static FILE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^file\s+(\S+)(?:\s+lang=([\w+#-]+))?\s*$").unwrap());
static HUNK_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^@@\s*(\d+)(?:\s*[,\s]\s*(\d+))?\s*$").unwrap());
static EXT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\.([A-Za-z0-9+#]+)$").unwrap());

/// Below this many shared characters, or above this share of the line
/// changed, a pair is a rewrite and tinting a span inside it is noise.
const MARK_MIN_COMMON: usize = 8;
const MARK_MAX_CHANGED_RATIO: f64 = 0.6;

fn lang_for(path: &str, lang: Option<&str>) -> String {
    if let Some(l) = lang {
        return l.to_lowercase();
    }
    EXT_RE.captures(path).map(|c| c[1].to_lowercase()).unwrap_or_default()
}

/// Tags the changed span inside a 1:1 replacement, so a one-token edit reads
/// at a glance.
fn mark_pair(del: &mut CodeRow, add: &mut CodeRow) {
    let a: Vec<char> = del.code.chars().collect();
    let b: Vec<char> = add.code.chars().collect();
    let max = a.len().min(b.len());
    let mut start = 0;
    while start < max && a[start] == b[start] {
        start += 1;
    }
    let mut tail = 0;
    while tail < max - start && a[a.len() - 1 - tail] == b[b.len() - 1 - tail] {
        tail += 1;
    }
    let a_end = a.len() - tail;
    let b_end = b.len() - tail;
    let changed = (a_end as isize - start as isize).max(b_end as isize - start as isize);
    if changed <= 0 {
        return;
    }
    let changed = changed as usize;
    let longest = a.len().max(b.len());
    if longest - changed < MARK_MIN_COMMON {
        return;
    }
    if changed as f64 > longest as f64 * MARK_MAX_CHANGED_RATIO {
        return;
    }
    del.mark = Some((start, a_end));
    add.mark = Some((start, b_end));
}

/// Pairs each removal with the addition at the same offset in the following
/// run, only when both runs are the same length.
fn mark_runs(rows: &mut [Row]) {
    let kind = |r: &Row| match r {
        Row::Code(c) => Some(c.kind),
        _ => None,
    };
    let mut i = 0;
    while i < rows.len() {
        if kind(&rows[i]) != Some(CodeKind::Del) {
            i += 1;
            continue;
        }
        let mut d = i;
        while d < rows.len() && kind(&rows[d]) == Some(CodeKind::Del) {
            d += 1;
        }
        let mut a = d;
        while a < rows.len() && kind(&rows[a]) == Some(CodeKind::Add) {
            a += 1;
        }
        let dels = d - i;
        if dels > 0 && dels == a - d {
            for k in 0..dels {
                let (left, right) = rows.split_at_mut(d + k);
                if let (Row::Code(del), Row::Code(add)) = (&mut left[i + k], &mut right[0]) {
                    mark_pair(del, add);
                }
            }
        }
        i = a.max(i + 1);
    }
}

/// Parses the body of a ```diffdoc fence. Never fails: anything it can't make
/// sense of comes back as `error`.
pub fn parse_diff_doc(source: &str) -> DiffDocBlock {
    let fail = |e: &str| DiffDocBlock { error: Some(e.into()), ..Default::default() };

    let lines: Vec<&str> = source.trim_end().split('\n').collect();
    let mut i = 0;
    while i < lines.len() && lines[i].trim().is_empty() {
        i += 1;
    }
    if i >= lines.len() {
        return fail("empty block");
    }
    let Some(head) = FILE_RE.captures(lines[i].trim()) else {
        return fail("first line must be `file <path>`");
    };
    let path = head[1].to_owned();
    let lang = lang_for(&path, head.get(2).map(|m| m.as_str()));
    i += 1;

    let mut rows = Vec::new();
    let (mut old_no, mut new_no, mut added, mut removed) = (1u32, 1u32, 0u32, 0u32);

    for raw in &lines[i..] {
        if let Some(h) = HUNK_RE.captures(raw.trim()) {
            old_no = h[1].parse().unwrap_or(1);
            new_no = h.get(2).and_then(|m| m.as_str().parse().ok()).unwrap_or(old_no);
            continue;
        }
        if let Some(rest) = raw.strip_prefix('>') {
            let text = rest.trim();
            if !text.is_empty() {
                rows.push(Row::Note(text.to_owned()));
            }
            continue;
        }
        if let Some(rest) = raw.strip_prefix('~') {
            let count = rest.trim().parse::<f64>().ok().filter(|n| n.is_finite()).map(|n| n.max(0.) as u32).unwrap_or(0);
            rows.push(Row::Gap(count));
            old_no += count;
            new_no += count;
            continue;
        }
        if let Some(rest) = raw.strip_prefix('+') {
            rows.push(Row::Code(CodeRow { kind: CodeKind::Add, old_no: None, new_no: Some(new_no), code: rest.into(), mark: None }));
            new_no += 1;
            added += 1;
            continue;
        }
        if let Some(rest) = raw.strip_prefix('-') {
            rows.push(Row::Code(CodeRow { kind: CodeKind::Del, old_no: Some(old_no), new_no: None, code: rest.into(), mark: None }));
            old_no += 1;
            removed += 1;
            continue;
        }
        // Context. A blank line counts as one: agents strip the trailing space.
        let code = raw.strip_prefix(' ').unwrap_or(raw);
        rows.push(Row::Code(CodeRow { kind: CodeKind::Ctx, old_no: Some(old_no), new_no: Some(new_no), code: code.into(), mark: None }));
        old_no += 1;
        new_no += 1;
    }

    if !rows.iter().any(|r| matches!(r, Row::Code(c) if c.kind != CodeKind::Ctx)) {
        return fail("no + or - lines");
    }
    mark_runs(&mut rows);
    DiffDocBlock { path, lang, rows, added, removed, error: None }
}

/// The post-change text of the lines the block shows: what Copy hands over.
pub fn diff_doc_to_code(block: &DiffDocBlock) -> String {
    block
        .rows
        .iter()
        .filter_map(|r| match r {
            Row::Code(c) if c.kind != CodeKind::Del => Some(c.code.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code(src: &str) -> Vec<CodeRow> {
        parse_diff_doc(src)
            .rows
            .into_iter()
            .filter_map(|r| match r {
                Row::Code(c) => Some(c),
                _ => None,
            })
            .collect()
    }
    fn marked(r: &CodeRow) -> String {
        let (s, e) = r.mark.unwrap();
        r.code.chars().skip(s).take(e - s).collect()
    }

    #[test]
    fn reads_the_file_header_and_infers_the_language() {
        let b = parse_diff_doc("file packages/core/session/watcher.ts\n@@ 1\n-a\n+b");
        assert_eq!(b.error, None);
        assert_eq!(b.path, "packages/core/session/watcher.ts");
        assert_eq!(b.lang, "ts");
    }

    #[test]
    fn honours_an_explicit_lang_override() {
        assert_eq!(parse_diff_doc("file Makefile lang=bash\n@@ 1\n-a\n+b").lang, "bash");
    }

    #[test]
    fn rejects_a_block_with_no_file_header() {
        assert!(parse_diff_doc("@@ 1\n-a\n+b").error.is_some());
    }

    #[test]
    fn rejects_a_block_with_no_changed_lines() {
        assert!(parse_diff_doc("file a.ts\n@@ 1\n const x = 1").error.is_some());
    }

    #[test]
    fn numbers_context_additions_and_removals_independently() {
        let rows = code("file a.ts\n@@ 10\n ctx\n-gone\n+new\n+extra\n more");
        let got: Vec<_> = rows.iter().map(|r| (r.kind, r.old_no, r.new_no)).collect();
        use CodeKind::*;
        assert_eq!(
            got,
            vec![(Ctx, Some(10), Some(10)), (Del, Some(11), None), (Add, None, Some(11)), (Add, None, Some(12)), (Ctx, Some(12), Some(13))]
        );
    }

    #[test]
    fn a_hunk_header_can_set_the_two_sides_independently() {
        let rows = code("file a.ts\n@@ 28 34\n ctx\n+added");
        assert_eq!((rows[0].old_no, rows[0].new_no), (Some(28), Some(34)));
    }

    #[test]
    fn a_gap_advances_both_counters() {
        let b = parse_diff_doc("file a.ts\n@@ 1\n ctx\n~ 12\n+added");
        assert_eq!(b.rows[1], Row::Gap(12));
        let Row::Code(r) = &b.rows[2] else { panic!() };
        assert_eq!(r.new_no, Some(14));
    }

    #[test]
    fn keeps_prose_notes_in_place() {
        let b = parse_diff_doc("file a.ts\n@@ 1\n+added\n> por que si\n ctx");
        assert_eq!(b.rows[1], Row::Note("por que si".into()));
    }

    #[test]
    fn counts_additions_and_removals() {
        let b = parse_diff_doc("file a.ts\n@@ 1\n-a\n-b\n+c");
        assert_eq!((b.added, b.removed), (1, 2));
    }

    #[test]
    fn an_empty_line_is_a_blank_context_line() {
        let rows = code("file a.ts\n@@ 1\n first\n\n+third");
        assert_eq!((rows[1].kind, rows[1].code.as_str(), rows[1].old_no), (CodeKind::Ctx, "", Some(2)));
    }

    #[test]
    fn marks_the_changed_span_of_a_one_token_edit() {
        let rows = code("file a.ts\n@@ 1\n-  watch(dir, { recursive: true })\n+  watch(dir, { recursive: false })");
        assert_eq!(marked(&rows[0]), "tru");
        assert_eq!(marked(&rows[1]), "fals");
    }

    #[test]
    fn does_not_mark_a_full_rewrite() {
        let rows = code("file a.ts\n@@ 1\n-const a = compute()\n+return null");
        assert_eq!(rows[0].mark, None);
    }

    #[test]
    fn does_not_mark_when_the_runs_are_not_one_to_one() {
        let rows = code("file a.ts\n@@ 1\n-const alpha = 1\n+const alpha = 2\n+const beta = 3");
        assert!(rows.iter().all(|r| r.mark.is_none()));
    }

    #[test]
    fn copies_back_only_the_post_change_lines() {
        let b = parse_diff_doc("file a.ts\n@@ 1\n ctx\n-gone\n+kept");
        assert_eq!(diff_doc_to_code(&b), "ctx\nkept");
    }
}
