//! Splits a markdown document into plain-markdown runs and the fenced blocks
//! that render as their own figures (```diffdoc, ```explain, ```ui).
//! Port of `lib/block-fences.ts`.
//!
//! Fence lengths are tracked properly: an opening ``` only closes on a fence
//! at least as long, so a block quoted inside a four-backtick block (which is
//! how these formats get documented) stays ordinary markdown.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Segment {
    Md(String),
    Block { lang: String, source: String },
    /// An opening fence with no closing one yet: the block is still streaming.
    Pending { lang: String },
}

/// `^(`{3,})(.*)$` on the line with its leading whitespace dropped.
fn fence(line: &str) -> Option<(usize, &str)> {
    let t = line.trim_start();
    let ticks = t.bytes().take_while(|b| *b == b'`').count();
    (ticks >= 3).then(|| (ticks, &t[ticks..]))
}

pub fn split_block_segments(source: &str, langs: &[&str]) -> Vec<Segment> {
    if !langs.iter().any(|l| source.contains(l)) {
        return vec![Segment::Md(source.to_owned())];
    }

    let mut segments = Vec::new();
    let mut md: Vec<&str> = Vec::new();
    let mut body: Option<Vec<&str>> = None;
    let mut body_lang = String::new();
    let mut open = 0usize;

    let flush = |md: &mut Vec<&str>, segments: &mut Vec<Segment>| {
        if !md.is_empty() {
            segments.push(Segment::Md(md.join("\n")));
            md.clear();
        }
    };

    for line in source.split('\n') {
        let m = fence(line);

        if let Some(b) = body.as_mut() {
            match m {
                Some((n, rest)) if n >= open && rest.trim().is_empty() => {
                    let src = b.join("\n");
                    segments.push(Segment::Block { lang: std::mem::take(&mut body_lang), source: src });
                    body = None;
                    open = 0;
                }
                _ => b.push(line),
            }
            continue;
        }

        if let Some((n, rest)) = m {
            let info = rest.trim().split_whitespace().next().unwrap_or("").to_lowercase();
            if open > 0 {
                // Inside an ordinary code block: only its own closing fence matters.
                if n >= open && rest.trim().is_empty() {
                    open = 0;
                }
                md.push(line);
                continue;
            }
            if langs.contains(&info.as_str()) {
                flush(&mut md, &mut segments);
                body = Some(Vec::new());
                body_lang = info;
                open = n;
                continue;
            }
            open = n;
            md.push(line);
            continue;
        }

        md.push(line);
    }

    flush(&mut md, &mut segments);
    if body.is_some() {
        segments.push(Segment::Pending { lang: body_lang });
    }
    segments
}

#[cfg(test)]
mod tests {
    use super::*;

    const LANGS: &[&str] = &["diffdoc", "explain"];
    fn split(src: &str) -> Vec<Segment> {
        split_block_segments(src, LANGS)
    }
    fn md(t: &str) -> Segment {
        Segment::Md(t.into())
    }
    fn block(l: &str, s: &str) -> Segment {
        Segment::Block { lang: l.into(), source: s.into() }
    }
    fn kinds(s: &[Segment]) -> Vec<String> {
        s.iter()
            .map(|s| match s {
                Segment::Block { lang, .. } => lang.clone(),
                Segment::Md(_) => "md".into(),
                Segment::Pending { .. } => "pending".into(),
            })
            .collect()
    }

    #[test]
    fn leaves_a_document_with_no_routed_block_untouched() {
        let src = "hola\n\n```ts\nconst x = 1\n```";
        assert_eq!(split(src), vec![md(src)]);
    }

    #[test]
    fn splits_prose_around_a_block() {
        assert_eq!(
            split("antes\n```diffdoc\nfile a.ts\n+x\n```\ndespues"),
            vec![md("antes"), block("diffdoc", "file a.ts\n+x"), md("despues")]
        );
    }

    #[test]
    fn keeps_each_block_tagged_with_its_own_language() {
        let s = split("```explain\ngoal x\n# a\n```\ny\n```diffdoc\nfile b.ts\n+z\n```");
        assert_eq!(kinds(&s), ["explain", "md", "diffdoc"]);
    }

    #[test]
    fn a_block_quoted_inside_a_longer_fence_stays_markdown() {
        let src = "````md\n```diffdoc\nfile a.ts\n+x\n```\n````";
        assert_eq!(split(src), vec![md(src)]);
    }

    #[test]
    fn an_unterminated_block_reports_as_still_streaming() {
        assert_eq!(split("texto\n```explain\ngoal x"), vec![md("texto"), Segment::Pending { lang: "explain".into() }]);
    }

    #[test]
    fn an_ordinary_fence_between_two_blocks_does_not_swallow_them() {
        let s = split("```diffdoc\nfile a.ts\n+x\n```\n```js\nlet a\n```\n```explain\ngoal g\n# s\n```");
        assert_eq!(kinds(&s), ["diffdoc", "md", "explain"]);
    }
}
