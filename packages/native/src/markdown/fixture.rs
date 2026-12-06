//! A thread that exercises every markdown element and fenced figure, for
//! `CODIBY_SNAPSHOT_MD` shots.

use serde_json::json;

use crate::api::ChatMessage;

pub const SESSION: &str = "md-fixture";

pub const REGULAR: &str = r#"# Heading one
## Heading two
### Heading three
#### Heading four
##### Heading five
###### Heading six

A paragraph with **bold**, *italic*, ***both***, ~~struck~~, `inline code` and a [link](https://example.com).
A second line of the same paragraph, with a bare URL https://github.com/anthropics and www.claude.ai, a domain like docs.rs/regex, an address jova@codiby.com, but not main.rs or README.md.

> A blockquote line with `code` inside.
> And a second quoted line.

- Unordered item
- Another item with **bold**
  - Nested item
    - Deeper item
- Last item

1. First ordered
2. Second ordered
3. Third ordered

- [x] Done task
- [ ] Open task

| Left | Center | Right |
|:-----|:------:|------:|
| `a`  | middle | 1.0   |
| longer cell text | b | 22.50 |
| **Long wrapping column** | A much longer explanation with `inline.code[]` and multiple sentences that must wrap cleanly inside this column without bleeding into the next one. | Another detailed proposal referencing `quote.version` and `quote.replaces` across several wrapped lines. |

---

```rust
fn main() {
    // a comment
    let greeting = "hello";
    println!("{greeting}, {}", 42);
}
```

```
const value = await fetch(url).then(r => r.json());
export default value;
```

```diff
@@ -1,3 +1,3 @@
 unchanged
-removed line
+added line
```

<details>
<summary>More details</summary>

Hidden body.

</details>

Session chip: [Fixture session](codiby-session:md-fixture) and a file [notes.md · saved snippet](codiby-file:/tmp/notes.md).<br>After a break."#;

pub const FIGURES: &str = r#"Here is the change, as a figure:

```diffdoc
file packages/core/session/watcher.ts
@@ 28
 import { watch } from 'node:fs'
+const SKIP = new Set(['node_modules', '.git'])

> A `Set` rather than a glob: **micromatch** ran once per entry of the tree.
~ 12
@@ 44 46
 async function walk(dir: string) {
-  watch(dir, { recursive: true })
+  watch(dir, { recursive: false })
```

```explain
goal Cut the watch count without breaking **auto-reload**
# One watch per folder
The watcher asks for a notification for every folder of the project.

That is `2,400` handles on this repo.
|+const SKIP = new Set(['node_modules', '.git'])
|-  for (const e of await readdir(dir)) {
# Where does the ignore list live?
Where it lives changes the rest of the fix.
= Hard-coded · Simple, versioned with the repo
= Configurable per project · Each repo tunes it
# Third step
After the decision.
```

```ui
Before the components, some **markdown**.
<cx-callout tone="warn">The glob filter owns <b>63%</b> of CPU.</cx-callout>
<cx-callout tone="info">Information callout with `code`.</cx-callout>
<cx-callout tone="ok">It works now.</cx-callout>
<cx-flow label="Event path">
  <step title="FSEvents" sub="kernel">Cheap: the kernel coalesces events.</step>
  <step title="Glob filter" sub="micromatch" hot>Owns most of the CPU.</step>
  <step title="Reload" sub="bridge">Sends the change to the UI.</step>
</cx-flow>
<cx-bars label="CPU by stage" views="Before,After" unit="%">
  <bar label="Glob" tone="red" values="63,2"/>
  <bar label="Walk" tone="amber" values="21,9"/>
  <bar label="Other" tone="muted" values="4,4"/>
</cx-bars>
<cx-stats label="Result">
  <stat label="CPU" value="1.1%" delta="−36.9" good/>
  <stat label="Watches" value="12" delta="−2,388" good/>
  <stat label="Latency" value="40ms" delta="+5ms" bad/>
</cx-stats>
<cx-files label="Touched">
  <file path="packages/core/session/watcher.ts" status="M">skip set</file>
  <file path="packages/core/session/skip.ts" status="A">new list</file>
  <file path="packages/core/session/glob.ts" status="D">gone</file>
</cx-files>
<cx-choice label="Ignore list">
  <choice title="Hard-coded" recommended>Five lines, no config.</choice>
  <choice title="Configurable">A setting per project.</choice>
</cx-choice>
<cx-html><div style="padding:10px;border:1px solid var(--border);border-radius:8px;background:var(--surface)"><b style="color:var(--accent)">Free HTML</b> in a web view, using <code>--accent</code>.</div></cx-html>
```"#;

pub const ANSWERED: &str = r#"```explain
goal Pick a storage
# Which store?
= SQLite · Embedded
= Postgres · A server
```"#;

fn msg(id: &str, role: &str, content: &str) -> ChatMessage {
    serde_json::from_value(json!({"id": id, "role": role, "content": content, "timestamp": 0})).unwrap()
}

pub fn messages() -> Vec<ChatMessage> {
    vec![
        msg("u1", "user", "Show me every markdown element."),
        msg("m1", "assistant", REGULAR),
        msg("m2", "assistant", FIGURES),
        msg("m3", "assistant", ANSWERED),
        msg("u2", "user", &super::explain::answer_message("m3:0", 0, "SQLite")),
        msg("m4", "assistant", "Streaming a diff:\n```diffdoc\nfile a.ts\n+x"),
        msg("m5", "assistant", "Streaming an explanation:\n```explain\ngoal g"),
        msg("m6", "assistant", "Streaming a visual:\n```ui\n<cx-callout>"),
    ]
}

/// Puts the figures in the states the shot should show: the first explain
/// block on its decision step, a choice picked but not sent.
pub fn prime() {
    super::state::set("explain:m2:0:cur", 1usize);
    super::state::set("codiby-ui-choice:m2:0:8:picked", Some("Hard-coded".to_owned()));
}
