//! The session notebook's document: the app's yrs copy of the Y.Doc the bridge
//! keeps with yjs (packages/core/notebook/doc.ts, whose header documents the
//! layout). Updates flow both ways as Yjs v1 updates: the bridge's arrive in
//! `notebook_update` frames and go through [`NotebookDoc::apply_update`]; the
//! user's edits are made here and the returned update is POSTed back.
//!
//! Offsets are UTF-8 bytes, the unit gpui-kit's inputs use.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use yrs::types::text::{Diff, YChange};
use yrs::types::Attrs;
use yrs::undo::UndoManager;
use yrs::updates::decoder::Decode;
use yrs::{
    Any, Array, ArrayPrelim, ArrayRef, Doc, GetString, Map, MapPrelim, MapRef, OffsetKind, Options, Out, ReadTxn,
    StateVector, Text, TextPrelim, TextRef, Transact, TransactionMut, Update, WriteTxn,
};

pub const USER_ORIGIN: &str = "user";

// ── View model ──────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Marks {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub link: Option<String>,
}

impl Marks {
    fn from_attrs(attrs: Option<&Attrs>) -> Self {
        let Some(a) = attrs else { return Self::default() };
        let on = |k: &str| matches!(a.get(k), Some(Any::Bool(true)));
        Marks {
            bold: on("bold"),
            italic: on("italic"),
            strike: on("strike"),
            code: on("code"),
            link: match a.get("link") {
                Some(Any::String(s)) => Some(s.to_string()),
                _ => None,
            },
        }
    }

    pub fn is_plain(&self) -> bool {
        *self == Marks::default()
    }
}

/// A rich text field: the plain text and the byte ranges that carry marks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RichText {
    pub text: String,
    pub spans: Vec<(Range<usize>, Marks)>,
}

impl RichText {
    pub fn plain(text: &str) -> Self {
        RichText { text: text.to_string(), spans: vec![] }
    }

    /// The marks at byte `at` (what a character typed there would inherit).
    pub fn marks_at(&self, at: usize) -> Marks {
        self.spans
            .iter()
            .find(|(r, _)| r.start < at && at <= r.end)
            .map(|(_, m)| m.clone())
            .unwrap_or_default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub id: String,
    pub ticket: String,
    pub title: RichText,
    pub next: RichText,
    pub who: String,
    pub pr: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub id: String,
    pub text: RichText,
    pub checked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BlockKind {
    Title(RichText),
    Heading { level: u8, text: RichText },
    Paragraph(RichText),
    Callout { tone: String, icon: String, text: RichText },
    Divider,
    Checklist(Vec<Item>),
    Tickets { label: String, tone: String, rows: Vec<Row> },
    /// A type this build does not know (a newer bridge); shown as a placeholder.
    Unknown(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub id: String,
    pub kind: BlockKind,
}

/// Which rich text field an edit targets.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Field {
    /// The `text` of a title, heading, paragraph or callout.
    Block(String),
    RowTitle { block: String, row: String },
    RowNext { block: String, row: String },
    Item { block: String, item: String },
}

impl Field {
    pub fn block_id(&self) -> &str {
        match self {
            Field::Block(b) => b,
            Field::RowTitle { block, .. } | Field::RowNext { block, .. } | Field::Item { block, .. } => block,
        }
    }
}

/// One local edit, as gpui-kit's `InputEdit` reports it (bytes of the old text).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextEdit {
    pub range: Range<usize>,
    pub insert: String,
    /// Marks for the inserted text (the run it was typed into).
    pub marks: Marks,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    Bold,
    Italic,
    Strike,
    Code,
}

impl Mark {
    fn key(self) -> &'static str {
        match self {
            Mark::Bold => "bold",
            Mark::Italic => "italic",
            Mark::Strike => "strike",
            Mark::Code => "code",
        }
    }
}

#[derive(Debug)]
pub struct EditError(pub String);

impl std::fmt::Display for EditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

type Res<T> = Result<T, EditError>;
fn err<T>(msg: impl Into<String>) -> Res<T> {
    Err(EditError(msg.into()))
}

// ── Document ────────────────────────────────────────────────────────────────

pub struct NotebookDoc {
    doc: Doc,
    blocks: ArrayRef,
    /// The user's own edits, so Cmd-Z never reverts what the agent or another app wrote.
    undo: UndoManager<()>,
}

impl Default for NotebookDoc {
    fn default() -> Self {
        Self::new()
    }
}

impl NotebookDoc {
    pub fn new() -> Self {
        let doc = Doc::with_options(Options { offset_kind: OffsetKind::Bytes, ..Options::default() });
        let blocks = doc.get_or_insert_array("blocks");
        let mut options = yrs::undo::Options::default();
        options.tracked_origins.insert(yrs::Origin::from(USER_ORIGIN));
        let mut undo = UndoManager::with_options(options);
        undo.expand_scope(&doc, &blocks);
        NotebookDoc { doc, blocks, undo }
    }

    /// Merge a Yjs v1 update (the bridge's full state or a live change).
    pub fn apply_update(&self, update: &[u8]) -> Res<()> {
        let update = Update::decode_v1(update).map_err(|e| EditError(format!("bad update: {e}")))?;
        let mut txn = self.doc.transact_mut();
        txn.apply_update(update).map_err(|e| EditError(format!("could not apply update: {e}")))
    }

    /// The whole document as one update (tests and debugging).
    pub fn encode_state(&self) -> Vec<u8> {
        self.doc.transact().encode_state_as_update_v1(&StateVector::default())
    }

    pub fn blocks(&self) -> Vec<Block> {
        let txn = self.doc.transact();
        self.blocks
            .iter(&txn)
            .filter_map(|v| match v {
                Out::YMap(m) => Some(read_block(&txn, &m)),
                _ => None,
            })
            .collect()
    }

    /// Undo the user's last edit; the update to send, or None when there was nothing to undo.
    pub fn undo(&mut self) -> Option<Vec<u8>> {
        let before = self.doc.transact().state_vector();
        self.undo.undo_blocking().then(|| self.doc.transact().encode_diff_v1(&before))
    }

    pub fn redo(&mut self) -> Option<Vec<u8>> {
        let before = self.doc.transact().state_vector();
        self.undo.redo_blocking().then(|| self.doc.transact().encode_diff_v1(&before))
    }

    /// Run `f` in one user transaction and return the update it produced, ready to POST.
    fn edit(&self, f: impl FnOnce(&mut TransactionMut, &ArrayRef) -> Res<()>) -> Res<Vec<u8>> {
        let mut txn = self.doc.transact_mut_with(USER_ORIGIN);
        let before = txn.state_vector();
        f(&mut txn, &self.blocks)?;
        Ok(txn.encode_diff_v1(&before))
    }

    /// Apply the edits gpui-kit reported for one field, in order.
    pub fn edit_text(&self, field: &Field, edits: &[TextEdit]) -> Res<Vec<u8>> {
        self.edit(|txn, blocks| {
            let text = find_text(txn, blocks, field)?;
            for e in edits {
                let len = (e.range.end - e.range.start) as u32;
                if len > 0 {
                    text.remove_range(txn, e.range.start as u32, len);
                }
                if !e.insert.is_empty() {
                    text.insert_with_attributes(txn, e.range.start as u32, &e.insert, marks_to_attrs(&e.marks));
                }
            }
            Ok(())
        })
    }

    /// Turn `mark` on or off over `range` of a field.
    pub fn set_mark(&self, field: &Field, range: Range<usize>, mark: Mark, on: bool) -> Res<Vec<u8>> {
        self.edit(|txn, blocks| {
            let text = find_text(txn, blocks, field)?;
            let value = if on { Any::Bool(true) } else { Any::Null };
            let attrs: Attrs = HashMap::from([(Arc::from(mark.key()), value)]);
            text.format(txn, range.start as u32, (range.end - range.start) as u32, attrs);
            Ok(())
        })
    }

    /// Set or clear (`None`) a link over `range` of a field.
    pub fn set_link(&self, field: &Field, range: Range<usize>, href: Option<&str>) -> Res<Vec<u8>> {
        self.edit(|txn, blocks| {
            let text = find_text(txn, blocks, field)?;
            let value = href.map(|h| Any::String(Arc::from(h))).unwrap_or(Any::Null);
            let attrs: Attrs = HashMap::from([(Arc::from("link"), value)]);
            text.format(txn, range.start as u32, (range.end - range.start) as u32, attrs);
            Ok(())
        })
    }

    pub fn set_checked(&self, block: &str, item: &str, checked: bool) -> Res<Vec<u8>> {
        self.edit(|txn, blocks| {
            let items = child_array(txn, &find_block(txn, blocks, block)?.1, "items")?;
            let (_, m) = find_child(txn, &items, item)?;
            m.insert(txn, "checked", checked);
            Ok(())
        })
    }

    /// Insert a new paragraph (or other text block) after `after` (`None`: at the end). Returns (id, update).
    pub fn insert_text_block(&self, after: Option<&str>, kind: &str, id: &str) -> Res<Vec<u8>> {
        if !matches!(kind, "paragraph" | "heading" | "callout") {
            return err(format!("not a text block type: {kind}"));
        }
        self.edit(|txn, blocks| {
            let at = match after {
                Some(a) => find_block(txn, blocks, a)?.0 + 1,
                None => blocks.len(txn),
            };
            let m = blocks.insert(txn, at, MapPrelim::default());
            m.insert(txn, "id", id);
            m.insert(txn, "type", kind);
            m.insert(txn, "text", TextPrelim::new(""));
            match kind {
                "heading" => {
                    m.insert(txn, "level", 2.0);
                }
                "callout" => {
                    m.insert(txn, "tone", "gray");
                    m.insert(txn, "icon", "💡");
                }
                _ => {}
            }
            Ok(())
        })
    }

    pub fn insert_checklist_item(&self, block: &str, after: Option<&str>, id: &str) -> Res<Vec<u8>> {
        self.edit(|txn, blocks| {
            let items = child_array(txn, &find_block(txn, blocks, block)?.1, "items")?;
            let at = match after {
                Some(a) => find_child(txn, &items, a)?.0 + 1,
                None => items.len(txn),
            };
            let m = items.insert(txn, at, MapPrelim::default());
            m.insert(txn, "id", id);
            m.insert(txn, "checked", false);
            m.insert(txn, "text", TextPrelim::new(""));
            Ok(())
        })
    }

    /// A new, empty ticket row at the end of a tickets block.
    pub fn insert_row(&self, block: &str, id: &str) -> Res<Vec<u8>> {
        self.edit(|txn, blocks| {
            let rows = child_array(txn, &find_block(txn, blocks, block)?.1, "rows")?;
            let at = rows.len(txn);
            let m = rows.insert(txn, at, MapPrelim::default());
            m.insert(txn, "id", id);
            for k in ["ticket", "who", "pr"] {
                m.insert(txn, k, "");
            }
            m.insert(txn, "title", TextPrelim::new(""));
            m.insert(txn, "next", TextPrelim::new(""));
            Ok(())
        })
    }

    /// Set a row's plain field (`ticket`, `who` or `pr`).
    pub fn set_row_field(&self, block: &str, row: &str, key: &str, value: &str) -> Res<Vec<u8>> {
        if !matches!(key, "ticket" | "who" | "pr") {
            return err(format!("{key} is not a plain row field"));
        }
        self.edit(|txn, blocks| {
            let rows = child_array(txn, &find_block(txn, blocks, block)?.1, "rows")?;
            let (_, m) = find_child(txn, &rows, row)?;
            m.insert(txn, key, value);
            Ok(())
        })
    }

    pub fn delete_row(&self, block: &str, row: &str) -> Res<Vec<u8>> {
        self.edit(|txn, blocks| {
            let rows = child_array(txn, &find_block(txn, blocks, block)?.1, "rows")?;
            let (at, _) = find_child(txn, &rows, row)?;
            rows.remove(txn, at);
            Ok(())
        })
    }

    pub fn delete_block(&self, id: &str) -> Res<Vec<u8>> {
        self.edit(|txn, blocks| {
            let (at, _) = find_block(txn, blocks, id)?;
            blocks.remove(txn, at);
            Ok(())
        })
    }

    pub fn delete_checklist_item(&self, block: &str, item: &str) -> Res<Vec<u8>> {
        self.edit(|txn, blocks| {
            let items = child_array(txn, &find_block(txn, blocks, block)?.1, "items")?;
            let (at, _) = find_child(txn, &items, item)?;
            items.remove(txn, at);
            Ok(())
        })
    }

    /// Move a block to sit before `before` (`None`: at the end). Yjs cannot move
    /// a shared type, so the block is copied and the original removed.
    pub fn move_block(&self, id: &str, before: Option<&str>) -> Res<Vec<u8>> {
        if before == Some(id) {
            return err("a block cannot move before itself");
        }
        self.edit(|txn, blocks| {
            let (from, m) = find_block(txn, blocks, id)?;
            let snap = snapshot_map(txn, &m);
            blocks.remove(txn, from);
            let to = match before {
                Some(b) => find_block(txn, blocks, b)?.0,
                None => blocks.len(txn),
            };
            let copy = blocks.insert(txn, to, MapPrelim::default());
            restore_map(txn, &copy, snap);
            Ok(())
        })
    }

    /// Move a ticket row into `to_block` before row `before` (`None`: at the end).
    pub fn move_row(&self, block: &str, row: &str, to_block: &str, before: Option<&str>) -> Res<Vec<u8>> {
        self.edit(|txn, blocks| {
            let rows = child_array(txn, &find_block(txn, blocks, block)?.1, "rows")?;
            let (from, m) = find_child(txn, &rows, row)?;
            let snap = snapshot_map(txn, &m);
            rows.remove(txn, from);
            let dest = child_array(txn, &find_block(txn, blocks, to_block)?.1, "rows")?;
            let to = match before {
                Some(b) => find_child(txn, &dest, b)?.0,
                None => dest.len(txn),
            };
            let copy = dest.insert(txn, to, MapPrelim::default());
            restore_map(txn, &copy, snap);
            Ok(())
        })
    }
}

// ── Reading ─────────────────────────────────────────────────────────────────

fn num(n: yrs::any::Number) -> f64 {
    match n {
        yrs::any::Number::Int(i) => i as f64,
        yrs::any::Number::Float(f) => f,
    }
}

fn get_string<T: ReadTxn>(txn: &T, m: &MapRef, key: &str) -> String {
    match m.get(txn, key) {
        Some(Out::Any(Any::String(s))) => s.to_string(),
        Some(Out::Any(Any::Number(n))) => num(n).to_string(),
        Some(Out::YText(t)) => t.get_string(txn),
        _ => String::new(),
    }
}

fn get_number<T: ReadTxn>(txn: &T, m: &MapRef, key: &str) -> Option<f64> {
    match m.get(txn, key) {
        Some(Out::Any(Any::Number(n))) => Some(num(n)),
        _ => None,
    }
}

pub fn read_rich<T: ReadTxn>(txn: &T, text: &TextRef) -> RichText {
    let mut out = RichText::default();
    for d in text.diff(txn, YChange::identity) {
        if let Out::Any(Any::String(s)) = &d.insert {
            let start = out.text.len();
            out.text.push_str(s);
            let marks = Marks::from_attrs(d.attributes.as_deref());
            if !marks.is_plain() {
                out.spans.push((start..out.text.len(), marks));
            }
        }
    }
    out
}

fn rich_field<T: ReadTxn>(txn: &T, m: &MapRef, key: &str) -> RichText {
    match m.get(txn, key) {
        Some(Out::YText(t)) => read_rich(txn, &t),
        Some(Out::Any(Any::String(s))) => RichText::plain(&s),
        _ => RichText::default(),
    }
}

fn children<T: ReadTxn>(txn: &T, m: &MapRef, key: &str) -> Vec<MapRef> {
    match m.get(txn, key) {
        Some(Out::YArray(a)) => a
            .iter(txn)
            .filter_map(|v| match v {
                Out::YMap(m) => Some(m),
                _ => None,
            })
            .collect(),
        _ => vec![],
    }
}

fn read_block<T: ReadTxn>(txn: &T, m: &MapRef) -> Block {
    let id = get_string(txn, m, "id");
    let ty = get_string(txn, m, "type");
    let kind = match ty.as_str() {
        "title" => BlockKind::Title(rich_field(txn, m, "text")),
        "heading" => BlockKind::Heading {
            level: get_number(txn, m, "level").unwrap_or(2.0).clamp(1.0, 3.0) as u8,
            text: rich_field(txn, m, "text"),
        },
        "paragraph" => BlockKind::Paragraph(rich_field(txn, m, "text")),
        "callout" => BlockKind::Callout {
            tone: get_string(txn, m, "tone"),
            icon: get_string(txn, m, "icon"),
            text: rich_field(txn, m, "text"),
        },
        "divider" => BlockKind::Divider,
        "checklist" => BlockKind::Checklist(
            children(txn, m, "items")
                .iter()
                .map(|it| Item {
                    id: get_string(txn, it, "id"),
                    text: rich_field(txn, it, "text"),
                    checked: matches!(it.get(txn, "checked"), Some(Out::Any(Any::Bool(true)))),
                })
                .collect(),
        ),
        "tickets" => BlockKind::Tickets {
            label: get_string(txn, m, "label"),
            tone: get_string(txn, m, "tone"),
            rows: children(txn, m, "rows")
                .iter()
                .map(|r| Row {
                    id: get_string(txn, r, "id"),
                    ticket: get_string(txn, r, "ticket"),
                    title: rich_field(txn, r, "title"),
                    next: rich_field(txn, r, "next"),
                    who: get_string(txn, r, "who"),
                    pr: get_string(txn, r, "pr"),
                })
                .collect(),
        },
        other => BlockKind::Unknown(other.to_string()),
    };
    Block { id, kind }
}

// ── Writing ─────────────────────────────────────────────────────────────────

fn marks_to_attrs(m: &Marks) -> Attrs {
    // Every key is set, so text typed next to a mark does not inherit it unless asked to.
    let flag = |b: bool| if b { Any::Bool(true) } else { Any::Null };
    HashMap::from([
        (Arc::from("bold"), flag(m.bold)),
        (Arc::from("italic"), flag(m.italic)),
        (Arc::from("strike"), flag(m.strike)),
        (Arc::from("code"), flag(m.code)),
        (Arc::from("link"), m.link.as_deref().map(|l| Any::String(Arc::from(l))).unwrap_or(Any::Null)),
    ])
}

fn id_of<T: ReadTxn>(txn: &T, m: &MapRef) -> String {
    get_string(txn, m, "id")
}

fn find_child<T: ReadTxn>(txn: &T, arr: &ArrayRef, id: &str) -> Res<(u32, MapRef)> {
    for (i, v) in arr.iter(txn).enumerate() {
        if let Out::YMap(m) = v {
            if id_of(txn, &m) == id {
                return Ok((i as u32, m));
            }
        }
    }
    err(format!("no element with id {id}"))
}

fn find_block<T: ReadTxn>(txn: &T, blocks: &ArrayRef, id: &str) -> Res<(u32, MapRef)> {
    find_child(txn, blocks, id).map_err(|_| EditError(format!("no block with id {id}")))
}

fn child_array<T: ReadTxn>(txn: &T, m: &MapRef, key: &str) -> Res<ArrayRef> {
    match m.get(txn, key) {
        Some(Out::YArray(a)) => Ok(a),
        _ => err(format!("block {} has no {key}", id_of(txn, m))),
    }
}

fn find_text<T: ReadTxn>(txn: &T, blocks: &ArrayRef, field: &Field) -> Res<TextRef> {
    let (_, block) = find_block(txn, blocks, field.block_id())?;
    let (map, key) = match field {
        Field::Block(_) => (block, "text"),
        Field::RowTitle { row, .. } => (find_child(txn, &child_array(txn, &block, "rows")?, row)?.1, "title"),
        Field::RowNext { row, .. } => (find_child(txn, &child_array(txn, &block, "rows")?, row)?.1, "next"),
        Field::Item { item, .. } => (find_child(txn, &child_array(txn, &block, "items")?, item)?.1, "text"),
    };
    match map.get(txn, key) {
        Some(Out::YText(t)) => Ok(t),
        _ => err(format!("{field:?} is not a rich text field")),
    }
}

/// A deep copy of a map, rich text kept as diffs, for re-creating it elsewhere.
enum Snap {
    Any(Any),
    Text(Vec<(String, Attrs)>),
    Maps(Vec<Vec<(String, Snap)>>),
}

fn snapshot_map<T: ReadTxn>(txn: &T, m: &MapRef) -> Vec<(String, Snap)> {
    m.iter(txn)
        .filter_map(|(k, v)| {
            let snap = match v {
                Out::Any(a) => Snap::Any(a),
                Out::YText(t) => Snap::Text(
                    t.diff(txn, YChange::identity)
                        .into_iter()
                        .filter_map(|d: Diff<YChange>| match d.insert {
                            Out::Any(Any::String(s)) => Some((s.to_string(), d.attributes.map(|a| *a).unwrap_or_default())),
                            _ => None,
                        })
                        .collect(),
                ),
                Out::YArray(a) => Snap::Maps(
                    a.iter(txn)
                        .filter_map(|v| match v {
                            Out::YMap(m) => Some(snapshot_map(txn, &m)),
                            _ => None,
                        })
                        .collect(),
                ),
                _ => return None,
            };
            Some((k.to_string(), snap))
        })
        .collect()
}

fn restore_map(txn: &mut TransactionMut, m: &MapRef, snap: Vec<(String, Snap)>) {
    for (k, v) in snap {
        match v {
            Snap::Any(a) => {
                m.insert(txn, k, a);
            }
            Snap::Text(runs) => {
                let t = m.insert(txn, k, TextPrelim::new(""));
                let mut at = 0u32;
                for (s, attrs) in runs {
                    t.insert_with_attributes(txn, at, &s, attrs);
                    at += s.len() as u32;
                }
            }
            Snap::Maps(children) => {
                let arr = m.insert(txn, k, ArrayPrelim::default());
                for (i, child) in children.into_iter().enumerate() {
                    let cm = arr.insert(txn, i as u32, MapPrelim::default());
                    restore_map(txn, &cm, child);
                }
            }
        }
    }
}

/// Keep the WriteTxn import used (encode_diff_v1 comes from ReadTxn on TransactionMut).
#[allow(dead_code)]
fn _assert_write<T: WriteTxn>(_: &T) {}

#[cfg(test)]
mod tests;
