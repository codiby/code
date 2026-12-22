//! The notebook tab: the session's block document beside the chat, drawn the
//! way the approved mockup looks (tickets grouped in cards by status, callouts,
//! checklists) and edited in place.
//!
//! Every rich text field is a gpui-kit `TextareaState` whose runs come from the
//! Y.Text marks as decorations. The doc ([`NotebookDoc`]) is the source of
//! truth: a local edit is diffed against it and written there (the resulting
//! Yjs update is POSTed to the bridge); a remote change rewrites only the part
//! of the input that changed, so the caret stays where the user left it.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::ops::Range;
use std::time::{Duration, Instant};

use base64::Engine;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState, TextDecoration};
use gpui_kit::component::{Sizable as _, Size};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};

use super::doc::{Block, BlockKind, Field, Item, Mark, Marks, NotebookDoc, RichText, Row, TextEdit};
use crate::{api, theme, ui};

const GLOW: Duration = Duration::from_millis(1800);

/// What the notebook asks of the app around it.
pub enum NotebookEvent {
    /// ✦ on a block: quote it in the chat composer so the user can ask about it.
    AskAbout { block: String, label: String },
}

impl EventEmitter<NotebookEvent> for NotebookView {}

#[derive(Clone)]
struct BlockDrag {
    id: String,
    label: String,
}

#[derive(Clone)]
struct RowDrag {
    block: String,
    row: String,
    label: String,
}

struct DragGhost(String);

impl Render for DragGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(10.))
            .py(px(5.))
            .rounded(px(8.))
            .bg(theme::card_surface_2())
            .border_1()
            .border_color(theme::card_violet())
            .text_size(px(12.))
            .text_color(theme::ink())
            .child(self.0.clone())
    }
}

fn new_id(prefix: &str) -> String {
    let n = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
    format!("{prefix}-{:x}", (n ^ (std::process::id() as u128) << 20) & 0xff_ffff_ffff)
}

/// A short name for a block (drag ghost, ✦ quote).
fn block_label(b: &Block) -> String {
    let cut = |t: &str| {
        let t = t.trim();
        if t.chars().count() > 40 { format!("{}…", t.chars().take(40).collect::<String>()) } else { t.to_owned() }
    };
    match &b.kind {
        BlockKind::Title(t) | BlockKind::Paragraph(t) => cut(&t.text),
        BlockKind::Heading { text, .. } | BlockKind::Callout { text, .. } => cut(&text.text),
        BlockKind::Tickets { label, .. } => label.clone(),
        BlockKind::Checklist(_) => "Checklist".to_owned(),
        BlockKind::Divider => "Separador".to_owned(),
        BlockKind::Unknown(t) => t.clone(),
    }
}
const MAX_W: f32 = 720.;
/// How long the agent's cursor takes to travel to a block, and how long it lingers after the last change.
const TRAVEL: Duration = Duration::from_millis(500);
const LINGER: Duration = Duration::from_millis(1600);
const FADE: Duration = Duration::from_millis(400);

/// The agent's cursor: where it starts, the block it is heading to, and when.
struct AgentCursor {
    from: Option<Point<Pixels>>,
    to: String,
    /// The exact field the agent is about to write, when the bridge said which.
    field: Option<Field>,
    started: Instant,
    last_activity: Instant,
    /// The trip's length, fixed on the first frame from the distance to cover.
    travel: Option<Duration>,
    /// Which side the arc bows to (alternates trip to trip, like a hand would).
    bow: f32,
}

/// The agent's text being "typed" into a field, a character at a time.
struct Typing {
    field: Field,
    /// The field's text before the change, and the byte span the change replaced.
    old: String,
    span: Range<usize>,
    insert: String,
    began: Instant,
}

/// Time to type the first `n` characters: about 30 ms each, with a little
/// uneven rhythm (longer after spaces and punctuation) so it reads as a person.
fn typing_time(text: &str, n: usize) -> Duration {
    let ms: u64 = text
        .chars()
        .take(n)
        .enumerate()
        .map(|(i, ch)| {
            let base = 22 + ((i as u64 * 37 + 11) % 17);
            if ch == ' ' { base + 30 } else if ",.;:".contains(ch) { base + 60 } else { base }
        })
        .sum();
    Duration::from_millis(ms)
}

/// How many characters of `text` are typed after `elapsed`.
fn typed_chars(text: &str, elapsed: Duration) -> usize {
    let total = text.chars().count();
    (0..=total).take_while(|&n| typing_time(text, n) <= elapsed).last().unwrap_or(0)
}

fn ease_in_out(t: f32) -> f32 {
    if t < 0.5 { 4. * t * t * t } else { 1. - (-2. * t + 2.).powi(3) / 2. }
}

struct FieldEditor {
    state: Entity<TextareaState>,
    /// What the input shows, as last synced with the doc.
    shown: String,
    _sub: Subscription,
}

pub struct NotebookView {
    sid: String,
    port: u16,
    client: String,
    doc: NotebookDoc,
    blocks: Vec<Block>,
    loaded: bool,
    error: Option<String>,
    editors: HashMap<Field, FieldEditor>,
    /// Fields whose doc text changed remotely; their inputs catch up on the next render.
    stale: HashSet<Field>,
    glow: HashMap<String, Instant>,
    agent_at: Option<Instant>,
    can_undo_agent: bool,
    outbox: Vec<Vec<u8>>,
    sending: bool,
    focus: FocusHandle,
    /// A field just created by the user (new block, row, item) that should take the caret.
    focus_next: Option<Field>,
    /// Single-line inputs for a row's plain fields, keyed by (block, row, key).
    plain: HashMap<(String, String, &'static str), (Entity<InputState>, Subscription)>,
    /// The row whose "who" avatar is being edited.
    editing_who: Option<(String, String)>,
    /// Laid-out bounds of every block (window coordinates), filled while painting.
    block_bounds: Rc<RefCell<HashMap<String, Bounds<Pixels>>>>,
    /// The notebook view's own origin, to place the cursor inside it.
    origin: Rc<Cell<Point<Pixels>>>,
    cursor: Option<AgentCursor>,
    /// Where the cursor was last drawn (view coordinates), so the next trip starts there.
    cursor_at: Option<Point<Pixels>>,
    scroll: ScrollHandle,
    /// A repaint is already scheduled for when "the agent is editing" expires.
    busy_timer: bool,
    /// Laid-out bounds and font size of every rich text field, for placing the cursor at the caret.
    field_bounds: Rc<RefCell<HashMap<Field, Bounds<Pixels>>>>,
    field_size: HashMap<Field, f32>,
    typing: Option<Typing>,
    trips: u32,
}

fn b64() -> base64::engine::GeneralPurpose {
    base64::engine::general_purpose::STANDARD
}

/// The one changed span between two strings: (byte range in `old`, replacement).
fn diff_span(old: &str, new: &str) -> Option<(Range<usize>, String)> {
    if old == new {
        return None;
    }
    let mut start = 0;
    for (a, b) in old.char_indices().zip(new.char_indices()) {
        if a.1 != b.1 {
            break;
        }
        start = a.0 + a.1.len_utf8();
    }
    let (mut eo, mut en) = (old.len(), new.len());
    let (ob, nb) = (old.as_bytes(), new.as_bytes());
    while eo > start && en > start && ob[eo - 1] == nb[en - 1] {
        eo -= 1;
        en -= 1;
    }
    // Stay on char boundaries.
    while !old.is_char_boundary(eo) {
        eo += 1;
        en += 1;
    }
    Some((start..eo, new[start..en].to_string()))
}

fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

fn tone_color(tone: &str) -> Rgba {
    match tone {
        "violet" => theme::card_violet(),
        "blue" => theme::card_blue(),
        "amber" => theme::amber(),
        "green" => theme::card_green(),
        "red" => theme::card_red(),
        _ => theme::ink_muted(),
    }
}

fn person_color(who: &str) -> Rgba {
    const PALETTE: [u32; 6] = [0xf472b6, 0x60a5fa, 0x34d399, 0xfbbf24, 0xa78bfa, 0xf97316];
    let h = who.bytes().fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(b as u32));
    theme::rgb(PALETTE[(h as usize) % PALETTE.len()])
}

fn decorations(rich: &RichText, base: Option<HighlightStyle>) -> Vec<TextDecoration> {
    let mut out = Vec::new();
    if let Some(b) = base {
        if !rich.text.is_empty() {
            out.push(TextDecoration::new(0..rich.text.len(), b));
        }
    }
    for (range, m) in &rich.spans {
        let mut s = HighlightStyle::default();
        if m.bold {
            s.font_weight = Some(FontWeight::BOLD);
        }
        if m.italic {
            s.font_style = Some(FontStyle::Italic);
        }
        if m.strike {
            s.strikethrough = Some(StrikethroughStyle { thickness: px(1.), color: None });
        }
        if m.code {
            s.background_color = Some(theme::card_surface_2().into());
            s.color = Some(theme::amber_hi().into());
        }
        if m.link.is_some() {
            s.color = Some(theme::card_blue().into());
            s.underline = Some(UnderlineStyle { thickness: px(1.), color: None, wavy: false });
        }
        out.push(TextDecoration::new(range.clone(), s));
    }
    out
}

impl NotebookView {
    pub fn new(sid: String, port: u16, cx: &mut Context<Self>) -> Self {
        let mut this = NotebookView {
            client: format!("mac-{:x}", Instant::now().elapsed().as_nanos() ^ (std::process::id() as u128)),
            sid,
            port,
            doc: NotebookDoc::new(),
            blocks: vec![],
            loaded: false,
            error: None,
            editors: HashMap::new(),
            stale: HashSet::new(),
            glow: HashMap::new(),
            agent_at: None,
            can_undo_agent: false,
            outbox: vec![],
            sending: false,
            focus: cx.focus_handle(),
            focus_next: None,
            plain: HashMap::new(),
            editing_who: None,
            block_bounds: Rc::new(RefCell::new(HashMap::new())),
            origin: Rc::new(Cell::new(Point::default())),
            cursor: None,
            cursor_at: None,
            scroll: ScrollHandle::new(),
            busy_timer: false,
            field_bounds: Rc::new(RefCell::new(HashMap::new())),
            field_size: HashMap::new(),
            typing: None,
            trips: 0,
        };
        this.reload(cx);
        this
    }

    /// `GET /sessions/:id/notebook`: the whole document, merged into ours.
    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let (port, path) = (self.port, format!("/sessions/{}/notebook", crate::app::urlencode(&self.sid)));
        cx.spawn(async move |this, cx| {
            let res = cx.background_executor().spawn(async move { api::get_json(port, &path) }).await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(v) => {
                        if let Some(bytes) = v.get("update").and_then(Value::as_str).and_then(|s| b64().decode(s).ok()) {
                            if let Err(e) = this.doc.apply_update(&bytes) {
                                this.error = Some(e.0);
                            }
                        }
                        this.can_undo_agent = v.get("canUndoAgent").and_then(Value::as_bool).unwrap_or(false);
                        this.loaded = true;
                        this.refresh_blocks();
                    }
                    Err(e) => this.error = Some(e.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// A `notebook_update` frame from the bridge.
    pub fn on_update_frame(&mut self, frame: &Value, cx: &mut Context<Self>) {
        let origin = frame.get("origin").and_then(Value::as_str).unwrap_or("");
        if origin == format!("client:{}", self.client) {
            return; // our own edit, already applied
        }
        let Some(bytes) = frame.get("update").and_then(Value::as_str).and_then(|s| b64().decode(s).ok()) else { return };
        if self.doc.apply_update(&bytes).is_err() {
            // A gap (missed frame): take the whole state again.
            self.reload(cx);
            return;
        }
        if origin.starts_with("agent") {
            self.agent_at = Some(Instant::now());
            self.can_undo_agent = origin == "agent" || self.can_undo_agent;
        }
        let before: HashMap<Field, String> = self.blocks.iter().flat_map(fields_of).map(|(f, r)| (f, r.text)).collect();
        self.refresh_blocks();
        if origin == "agent" {
            self.start_typing(&before);
        }
        cx.notify();
    }

    /// The agent wrote text into a field the user can see: play it as typing.
    fn start_typing(&mut self, before: &HashMap<Field, String>) {
        // A new change finishes the previous animation at once.
        self.typing = None;
        let after: Vec<(Field, String)> = self.blocks.iter().flat_map(fields_of).map(|(f, r)| (f, r.text)).collect();
        for (field, text) in after {
            if !self.editors.contains_key(&field) {
                continue;
            }
            let old = before.get(&field).cloned().unwrap_or_default();
            let Some((span, insert)) = diff_span(&old, &text) else { continue };
            if insert.chars().count() < 2 {
                continue;
            }
            if let Some(c) = &mut self.cursor {
                c.field.get_or_insert(field.clone());
            }
            self.typing = Some(Typing { field, old, span, insert, began: Instant::now() });
            break;
        }
    }

    /// The text a field shows right now: the agent's typing in progress, or the doc's.
    fn shown_text(&self, field: &Field, rich: &RichText) -> (String, bool) {
        match &self.typing {
            Some(t) if &t.field == field => {
                let n = typed_chars(&t.insert, t.began.elapsed());
                let typed: String = t.insert.chars().take(n).collect();
                let done = n >= t.insert.chars().count();
                if done {
                    (rich.text.clone(), true)
                } else {
                    (format!("{}{}{}", &t.old[..t.span.start], typed, &t.old[t.span.end..]), false)
                }
            }
            _ => (rich.text.clone(), true),
        }
    }

    /// A `notebook_presence` frame: light up the blocks the agent just touched.
    pub fn on_presence_frame(&mut self, frame: &Value, cx: &mut Context<Self>) {
        let now = Instant::now();
        let blocks: Vec<String> = frame.get("blocks").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
        match frame.get("phase").and_then(Value::as_str) {
            // The agent is about to change this block: the cursor travels there first.
            Some("point") => {
                if let Some(target) = blocks.first() {
                    let key = |k: &str| frame.get(k).and_then(Value::as_str).map(str::to_owned);
                    let field = match (key("row"), key("item"), key("field").as_deref()) {
                        (Some(row), _, Some("title")) => Some(Field::RowTitle { block: target.clone(), row }),
                        (Some(row), _, _) => Some(Field::RowNext { block: target.clone(), row }),
                        (_, Some(item), _) => Some(Field::Item { block: target.clone(), item }),
                        (_, _, Some("text")) => Some(Field::Block(target.clone())),
                        _ => None,
                    };
                    self.trips += 1;
                    let bow = if self.trips % 2 == 0 { 1. } else { -1. };
                    self.cursor = Some(AgentCursor { from: self.cursor_at, to: target.clone(), field, started: now, last_activity: now, travel: None, bow });
                    // Children of the scroll area: a top spacer, then one per block.
                    if let Some(ix) = self.blocks.iter().position(|b| &b.id == target) {
                        self.scroll.scroll_to_item(ix + 1);
                    }
                }
            }
            Some("done") => {
                if let Some(c) = &mut self.cursor {
                    c.last_activity = now;
                }
            }
            _ => {
                for id in &blocks {
                    self.glow.insert(id.clone(), now);
                }
                if let Some(c) = &mut self.cursor {
                    c.last_activity = now;
                }
            }
        }
        self.agent_at = Some(now);
        self.can_undo_agent = true;
        cx.notify();
    }

    fn refresh_blocks(&mut self) {
        self.blocks = self.doc.blocks();
        let mut live = HashSet::new();
        for b in &self.blocks {
            for (field, rich) in fields_of(b) {
                if self.editors.get(&field).is_some_and(|e| e.shown != rich.text) {
                    self.stale.insert(field.clone());
                }
                live.insert(field);
            }
        }
        self.editors.retain(|f, _| live.contains(f));
        let rows: HashSet<(String, String)> = self
            .blocks
            .iter()
            .flat_map(|b| match &b.kind {
                BlockKind::Tickets { rows, .. } => rows.iter().map(|r| (b.id.clone(), r.id.clone())).collect(),
                _ => vec![],
            })
            .collect();
        self.plain.retain(|(b, r, _), _| rows.contains(&(b.clone(), r.clone())));
        self.stale.retain(|f| live.contains(f));
    }

    fn rich_of(&self, field: &Field) -> Option<RichText> {
        self.blocks.iter().filter(|b| b.id == field.block_id()).flat_map(fields_of).find(|(f, _)| f == field).map(|(_, r)| r)
    }

    // ── Writing ─────────────────────────────────────────────────────────────

    fn push_update(&mut self, update: Vec<u8>, cx: &mut Context<Self>) {
        self.outbox.push(update);
        self.flush(cx);
    }

    /// Send queued updates one by one, in order.
    fn flush(&mut self, cx: &mut Context<Self>) {
        if self.sending || self.outbox.is_empty() {
            return;
        }
        self.sending = true;
        let update = self.outbox.remove(0);
        let body = json!({ "update": b64().encode(update), "client": self.client });
        let (port, path) = (self.port, format!("/sessions/{}/notebook/update", crate::app::urlencode(&self.sid)));
        cx.spawn(async move |this, cx| {
            let res = cx.background_executor().spawn(async move { api::send_json(port, "POST", &path, &body) }).await;
            let _ = this.update(cx, |this, cx| {
                this.sending = false;
                if let Err(e) = res {
                    this.error = Some(format!("No se pudo guardar: {e}"));
                    cx.notify();
                }
                this.flush(cx);
            });
        })
        .detach();
    }

    fn apply_local(&mut self, res: Result<Vec<u8>, super::doc::EditError>, cx: &mut Context<Self>) {
        match res {
            Ok(update) => {
                self.refresh_blocks();
                self.push_update(update, cx);
            }
            Err(e) => self.error = Some(e.0),
        }
        cx.notify();
    }

    /// The user typed in a field: write the difference into the doc.
    fn on_field_changed(&mut self, field: &Field, cx: &mut Context<Self>) {
        if self.typing.as_ref().is_some_and(|t| &t.field == field) {
            return; // the agent's text being played back, already in the doc
        }
        let Some(editor) = self.editors.get(field) else { return };
        let now = editor.state.read(cx).value().to_string();
        let Some(rich) = self.rich_of(field) else { return };
        let Some((range, insert)) = diff_span(&rich.text, &now) else { return };
        // Typed text takes the marks of the character before it.
        let marks = if range.start == 0 { Marks::default() } else { rich.marks_at(range.start) };
        if let Some(e) = self.editors.get_mut(field) {
            e.shown = now;
        }
        let res = self.doc.edit_text(field, &[TextEdit { range, insert, marks }]);
        self.apply_local(res, cx);
        self.redecorate(field, cx);
    }

    /// Toggle a mark over the field's selection (Cmd-B / Cmd-I / …).
    pub fn toggle_mark(&mut self, field: &Field, mark: Mark, cx: &mut Context<Self>) {
        let Some(editor) = self.editors.get(field) else { return };
        let sel = editor.state.read(cx).selected_range();
        if sel.is_empty() {
            return;
        }
        let Some(rich) = self.rich_of(field) else { return };
        let has = |m: &Marks| match mark {
            Mark::Bold => m.bold,
            Mark::Italic => m.italic,
            Mark::Strike => m.strike,
            Mark::Code => m.code,
        };
        let all_on = rich.spans.iter().filter(|(r, _)| r.start < sel.end && sel.start < r.end).map(|(r, m)| (r.end.min(sel.end) - r.start.max(sel.start), has(m))).fold(
            (0, true),
            |(len, all), (l, on)| (len + l, all && on),
        );
        let on = !(all_on.0 == sel.len() && all_on.1);
        let res = self.doc.set_mark(field, sel, mark, on);
        self.apply_local(res, cx);
        self.redecorate(field, cx);
    }

    fn undo_local(&mut self, cx: &mut Context<Self>) {
        if let Some(update) = self.doc.undo() {
            self.refresh_blocks();
            self.push_update(update, cx);
            cx.notify();
        }
    }

    fn redo_local(&mut self, cx: &mut Context<Self>) {
        if let Some(update) = self.doc.redo() {
            self.refresh_blocks();
            self.push_update(update, cx);
            cx.notify();
        }
    }

    fn add_paragraph_after(&mut self, after: &str, cx: &mut Context<Self>) {
        let id = new_id("par");
        let res = self.doc.insert_text_block(Some(after), "paragraph", &id);
        self.focus_next = Some(Field::Block(id));
        self.apply_local(res, cx);
    }

    fn delete_block(&mut self, id: &str, cx: &mut Context<Self>) {
        let res = self.doc.delete_block(id);
        self.apply_local(res, cx);
    }

    fn add_row(&mut self, block: &str, cx: &mut Context<Self>) {
        let id = new_id("r");
        let res = self.doc.insert_row(block, &id);
        self.focus_next = Some(Field::RowTitle { block: block.to_owned(), row: id });
        self.apply_local(res, cx);
    }

    fn add_item(&mut self, block: &str, cx: &mut Context<Self>) {
        let id = new_id("i");
        let res = self.doc.insert_checklist_item(block, None, &id);
        self.focus_next = Some(Field::Item { block: block.to_owned(), item: id });
        self.apply_local(res, cx);
    }

    fn drop_block(&mut self, moving: &str, before: &str, cx: &mut Context<Self>) {
        if moving != before {
            let res = self.doc.move_block(moving, Some(before));
            self.apply_local(res, cx);
        }
    }

    fn drop_row(&mut self, d: &RowDrag, to_block: &str, before: Option<&str>, cx: &mut Context<Self>) {
        if before == Some(d.row.as_str()) {
            return;
        }
        let res = self.doc.move_row(&d.block, &d.row, to_block, before);
        self.apply_local(res, cx);
    }

    fn toggle_item(&mut self, block: &str, item: &Item, cx: &mut Context<Self>) {
        let res = self.doc.set_checked(block, &item.id, !item.checked);
        self.apply_local(res, cx);
        self.redecorate(&Field::Item { block: block.to_owned(), item: item.id.clone() }, cx);
    }

    fn undo_agent(&mut self, cx: &mut Context<Self>) {
        let (port, path) = (self.port, format!("/sessions/{}/notebook/undo-agent", crate::app::urlencode(&self.sid)));
        cx.spawn(async move |this, cx| {
            let res = cx.background_executor().spawn(async move { api::send_json(port, "POST", &path, &json!({})) }).await;
            let _ = this.update(cx, |this, cx| {
                if let Ok(v) = res {
                    this.can_undo_agent = v.get("canUndoAgent").and_then(Value::as_bool).unwrap_or(false);
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ── Inputs ──────────────────────────────────────────────────────────────

    fn base_style(&self, field: &Field) -> Option<HighlightStyle> {
        if let Field::Item { block, item } = field {
            let checked = self.blocks.iter().find(|b| &b.id == block).is_some_and(|b| match &b.kind {
                BlockKind::Checklist(items) => items.iter().any(|i| &i.id == item && i.checked),
                _ => false,
            });
            if checked {
                return Some(HighlightStyle {
                    color: Some(theme::ink_muted().into()),
                    strikethrough: Some(StrikethroughStyle { thickness: px(1.), color: None }),
                    ..Default::default()
                });
            }
        }
        None
    }

    fn redecorate(&self, field: &Field, cx: &mut Context<Self>) {
        let (Some(editor), Some(rich)) = (self.editors.get(field), self.rich_of(field)) else { return };
        let decos = decorations(&rich, self.base_style(field));
        editor.state.update(cx, |s, cx| s.set_decorations(decos, cx));
    }

    /// The input for `field`, created on first use and caught up with remote changes.
    fn editor(&mut self, field: &Field, placeholder: &'static str, window: &mut Window, cx: &mut Context<Self>) -> Entity<TextareaState> {
        let rich = self.rich_of(field).unwrap_or_default();
        if !self.editors.contains_key(field) {
            let text = rich.text.clone();
            let state = cx.new(|cx| {
                let mut s = TextareaState::new(window, cx).placeholder(placeholder).auto_grow(1, 60);
                s.set_value(text, window, cx);
                s
            });
            let f = field.clone();
            let sub = cx.subscribe_in(&state, window, move |this, _, ev: &InputEvent, _w, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.on_field_changed(&f, cx);
                }
            });
            self.editors.insert(field.clone(), FieldEditor { state, shown: rich.text.clone(), _sub: sub });
            self.redecorate(field, cx);
        } else if self.stale.contains(field) || self.typing.as_ref().is_some_and(|t| &t.field == field) {
            let (want, finished) = self.shown_text(field, &rich);
            if finished && self.typing.as_ref().is_some_and(|t| &t.field == field) {
                self.typing = None;
            }
            let editor = self.editors.get_mut(field).unwrap();
            if !editor.state.read(cx).is_composing() {
                if finished {
                    self.stale.remove(field);
                }
                let current = editor.state.read(cx).value().to_string();
                if let Some((range, insert)) = diff_span(&current, &want) {
                    let u16_start = utf16_len(&current[..range.start]);
                    let u16_end = u16_start + utf16_len(&current[range.clone()]);
                    let shift = insert.len() as isize - range.len() as isize;
                    let moved = |o: usize| if o >= range.end { (o as isize + shift) as usize } else if o > range.start { range.start + insert.len() } else { o };
                    editor.state.update(cx, |s, cx| {
                        let sel = s.selected_range();
                        let rev = s.is_selection_reversed();
                        s.replace_text_in_range(Some(u16_start..u16_end), &insert, window, cx);
                        s.set_selected_range_with_direction(moved(sel.start)..moved(sel.end), rev, cx);
                    });
                }
                if finished {
                    editor.shown = rich.text.clone();
                    self.redecorate(field, cx);
                } else {
                    // Mid-typing the runs would not line up yet: plain until done.
                    editor.state.update(cx, |s, cx| s.set_decorations(vec![], cx));
                }
            }
        }
        let state = self.editors[field].state.clone();
        if self.focus_next.as_ref() == Some(field) {
            self.focus_next = None;
            state.update(cx, |s, cx| s.focus(window, cx));
        }
        state
    }

    /// A single-line input over a row's plain field, kept in step with the doc while it is not focused.
    fn plain_input(&mut self, block: &str, row: &Row, key: &'static str, placeholder: &'static str, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        let value = match key {
            "ticket" => row.ticket.clone(),
            "who" => row.who.clone(),
            _ => row.pr.clone(),
        };
        let k = (block.to_owned(), row.id.clone(), key);
        if let Some((state, _)) = self.plain.get(&k) {
            let state = state.clone();
            if state.read(cx).value() != value.as_str() && !state.read(cx).focus_handle(cx).is_focused(window) {
                state.update(cx, |s, cx| s.set_value(value, window, cx));
            }
            return state;
        }
        let state = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder(placeholder);
            s.set_value(value, window, cx);
            s
        });
        let (b, r) = (block.to_owned(), row.id.clone());
        let sub = cx.subscribe_in(&state, window, move |this, st, ev: &InputEvent, _w, cx| {
            if matches!(ev, InputEvent::Blur | InputEvent::PressEnter { .. }) && key == "who" {
                this.editing_who = None;
                cx.notify();
            }
            if matches!(ev, InputEvent::Change) {
                let v = st.read(cx).value().to_string();
                let res = this.doc.set_row_field(&b, &r, key, v.trim());
                this.apply_local(res, cx);
            }
        });
        self.plain.insert(k, (state.clone(), sub));
        state
    }

    fn text_input(&mut self, field: Field, placeholder: &'static str, size: f32, weight: FontWeight, color: Rgba, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let state = self.editor(&field, placeholder, window, cx);
        self.field_size.insert(field.clone(), size);
        let (map, key) = (self.field_bounds.clone(), field.clone());
        let f_bold = field.clone();
        let f_italic = field.clone();
        let f_strike = field.clone();
        let f_code = field;
        // XSmall is the input size with no vertical padding; the margin cancels
        // its 4px side padding so the text lines up with the column captions.
        div()
            .w_full()
            .min_w_0()
            .mx(px(-4.))
            .on_action(cx.listener(move |this, _: &ToggleBold, _, cx| this.toggle_mark(&f_bold, Mark::Bold, cx)))
            .on_action(cx.listener(move |this, _: &ToggleItalic, _, cx| this.toggle_mark(&f_italic, Mark::Italic, cx)))
            .on_action(cx.listener(move |this, _: &ToggleStrike, _, cx| this.toggle_mark(&f_strike, Mark::Strike, cx)))
            .on_action(cx.listener(move |this, _: &ToggleCode, _, cx| this.toggle_mark(&f_code, Mark::Code, cx)))
            .relative()
            .child(canvas(move |bounds, _, _| { map.borrow_mut().insert(key, bounds); }, |_, _, _, _| {}).absolute().size_full())
            .child(Textarea::new(&state).appearance(false).with_size(Size::XSmall).text_size(px(size)).font_weight(weight).text_color(color))
            .into_any_element()
    }

    // ── Blocks ──────────────────────────────────────────────────────────────

    fn glow_amount(&self, id: &str) -> f32 {
        self.glow.get(id).map(|t| 1. - (t.elapsed().as_secs_f32() / GLOW.as_secs_f32()).clamp(0., 1.)).unwrap_or(0.)
    }

    fn render_block(&mut self, b: &Block, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let glow = self.glow_amount(&b.id);
        let id = b.id.clone();
        let body: AnyElement = match &b.kind {
            BlockKind::Title(_) => {
                let input = self.text_input(Field::Block(id.clone()), "Sin título", 28., FontWeight::BOLD, theme::ink(), window, cx);
                div().pb(px(14.)).child(input).child(self.render_meta()).into_any_element()
            }
            BlockKind::Heading { level, .. } => {
                let size = match level {
                    1 => 22.,
                    2 => 17.,
                    _ => 14.5,
                };
                div().pt(px(18.)).pb(px(2.)).child(self.text_input(Field::Block(id.clone()), "Encabezado", size, FontWeight::SEMIBOLD, theme::ink(), window, cx)).into_any_element()
            }
            BlockKind::Paragraph(_) => self.text_input(Field::Block(id.clone()), "Escribe algo…", 13.5, FontWeight::NORMAL, theme::ink_2(), window, cx),
            BlockKind::Callout { tone, icon, .. } => {
                let c = tone_color(tone);
                let input = self.text_input(Field::Block(id.clone()), "Nota", 13., FontWeight::NORMAL, theme::ink_2(), window, cx);
                div()
                    .flex()
                    .gap(px(10.))
                    .px(px(14.))
                    .py(px(11.))
                    .rounded(px(10.))
                    .bg(if tone == "gray" { theme::card_surface() } else { theme::alpha(c, 0.07) })
                    .border_1()
                    .border_color(if tone == "gray" { theme::card_border() } else { theme::alpha(c, 0.22) })
                    .items_start()
                    .child(div().flex_none().h(px(20.)).flex().items_center().text_size(px(14.)).child(icon.clone()))
                    .child(div().flex_1().min_w_0().child(input))
                    .into_any_element()
            }
            BlockKind::Divider => div().my(px(14.)).h(px(1.)).bg(theme::card_line()).into_any_element(),
            BlockKind::Checklist(items) => {
                let mut col = div().flex().flex_col().gap(px(2.));
                for item in items.clone() {
                    col = col.child(self.render_item(&id, &item, window, cx));
                }
                let b = id.clone();
                col.child(
                    div()
                        .id(SharedString::from(format!("nb-additem-{id}")))
                        .pl(px(26.))
                        .py(px(3.))
                        .text_size(px(12.))
                        .text_color(theme::ink_muted())
                        .cursor_pointer()
                        .hover(|s| s.text_color(theme::ink()))
                        .child("+ Agregar pendiente")
                        .on_click(cx.listener(move |this, _, _, cx| this.add_item(&b, cx))),
                )
                .into_any_element()
            }
            BlockKind::Tickets { label, tone, rows } => self.render_tickets(&id, label, tone, rows, window, cx),
            BlockKind::Unknown(t) => div().text_size(px(12.)).text_color(theme::ink_muted()).child(format!("Bloque «{t}» (actualiza la app para verlo)")).into_any_element(),
        };
        let group = SharedString::from(format!("nb-g-{id}"));
        let label = block_label(b);
        let is_title = matches!(b.kind, BlockKind::Title(_));
        let (id_add, id_del, id_ask, id_drop) = (id.clone(), id.clone(), id.clone(), id.clone());
        let ask_label = label.clone();
        let drag = BlockDrag { id: id.clone(), label: label.clone() };
        let gutter_btn = |key: String, glyph: IconName, tip: &'static str| {
            div()
                .id(SharedString::from(key))
                .size(px(20.))
                .rounded(px(5.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(|s| s.bg(theme::card_surface_2()))
                .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip).build(window, cx))
                .child(ui::icon(glyph, 12., theme::ink_muted()))
        };
        let gutter = div()
            .absolute()
            .left(px(-50.))
            .top(px(2.))
            .flex()
            .gap(px(1.))
            .invisible()
            .group_hover(group.clone(), |s| s.visible())
            .child(gutter_btn(format!("nb-add-{id}"), IconName::Plus, "Agregar párrafo debajo").on_click(cx.listener(move |this, _, _, cx| this.add_paragraph_after(&id_add, cx))))
            .when(!is_title, |d| {
                d.child(
                    gutter_btn(format!("nb-drag-{id}"), IconName::GripVertical, "Arrastrar para mover").cursor_grab().on_drag(drag, |d, _, _, cx| {
                        let l = d.label.clone();
                        cx.new(move |_| DragGhost(l))
                    }),
                )
            });
        let side = div()
            .absolute()
            .right(px(-34.))
            .top(px(2.))
            .flex()
            .flex_col()
            .gap(px(1.))
            .invisible()
            .group_hover(group.clone(), |s| s.visible())
            .child(gutter_btn(format!("nb-ask-{id}"), IconName::Sparkles, "Preguntarle al agente sobre este bloque").on_click(cx.listener(move |_, _, _, cx| {
                cx.emit(NotebookEvent::AskAbout { block: id_ask.clone(), label: ask_label.clone() })
            })))
            .when(!is_title, |d| d.child(gutter_btn(format!("nb-del-{id}"), IconName::Trash, "Borrar bloque").on_click(cx.listener(move |this, _, _, cx| this.delete_block(&id_del, cx)))));
        div()
            .id(SharedString::from(format!("nb-block-{id}")))
            .group(group)
            .relative()
            .w_full()
            .rounded(px(10.))
            .my(px(if is_title { 0. } else { 5. }))
            .when(glow > 0., |d| d.bg(theme::alpha(theme::card_violet(), 0.22 * glow)).border_l_2().border_color(theme::alpha(theme::card_violet(), glow)))
            .drag_over::<BlockDrag>(|s, _, _, _| s.border_t_2().border_color(theme::card_violet()))
            .on_drop(cx.listener(move |this, d: &BlockDrag, _, cx| this.drop_block(&d.id, &id_drop, cx)))
            .child({
                let (map, bid) = (self.block_bounds.clone(), id.clone());
                canvas(move |bounds, _, _| {
                    map.borrow_mut().insert(bid, bounds);
                }, |_, _, _, _| {})
                .absolute()
                .size_full()
            })
            .child(gutter)
            .child(body)
            .child(side)
            .into_any_element()
    }

    fn render_item(&mut self, block: &str, item: &Item, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let field = Field::Item { block: block.to_owned(), item: item.id.clone() };
        let input = self.text_input(field, "Pendiente", 13.5, FontWeight::NORMAL, theme::ink_2(), window, cx);
        let (b, it) = (block.to_owned(), item.clone());
        let checked = item.checked;
        div()
            .flex()
            .items_start()
            .gap(px(10.))
            .py(px(3.))
            .child(
                div()
                    .id(SharedString::from(format!("nb-ck-{}-{}", block, item.id)))
                    .mt(px(2.))
                    .size(px(16.))
                    .flex_none()
                    .rounded(px(5.))
                    .border_1()
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(checked, |d| d.bg(theme::card_green()).border_color(theme::card_green()).child(ui::icon(IconName::Check, 11., theme::card_bg())))
                    .when(!checked, |d| d.border_color(theme::card_line_2()).hover(|s| s.border_color(theme::ink_2())))
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_item(&b, &it, cx))),
            )
            .child(div().flex_1().min_w_0().child(input))
            .into_any_element()
    }

    fn render_tickets(&mut self, block: &str, label: &str, tone: &str, rows: &[Row], window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let c = tone_color(tone);
        let header = div()
            .flex()
            .items_center()
            .gap(px(9.))
            .px(px(14.))
            .pt(px(11.))
            .pb(px(8.))
            .child(div().size(px(8.)).rounded_full().bg(c).border_2().border_color(theme::alpha(c, 0.25)))
            .child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::ink()).child(label.to_owned()))
            .child(
                div()
                    .text_size(px(11.))
                    .text_color(theme::ink_muted())
                    .bg(theme::card_surface_2())
                    .rounded(px(10.))
                    .px(px(7.))
                    .child(rows.len().to_string()),
            );
        let cols = |a: AnyElement, b: AnyElement, c3: AnyElement, d: AnyElement| {
            div()
                .flex()
                .items_center()
                .gap(px(14.))
                .px(px(14.))
                .child(div().w(px(86.)).flex_none().flex().child(a))
                .child(div().flex_1().min_w_0().child(b))
                .child(div().w(px(190.)).flex_none().min_w_0().child(c3))
                .child(div().w(px(52.)).flex_none().flex().child(d))
        };
        let caption = |s: &'static str| div().text_size(px(10.)).text_color(theme::ink_muted()).child(s).into_any_element();
        let mut card = div()
            .w_full()
            .rounded(px(12.))
            .border_1()
            .border_color(theme::card_border())
            .bg(theme::card_surface())
            .overflow_hidden()
            .child(header)
            .child(cols(caption("TICKET"), caption("TÍTULO"), caption("SIGUIENTE"), caption("PR")).pb(px(6.)));
        if rows.is_empty() {
            card = card.child(div().px(px(16.)).py(px(10.)).border_t_1().border_color(theme::card_line()).text_size(px(12.)).text_color(theme::ink_muted()).child("Sin tickets"));
        }
        for r in rows {
            let title = self.text_input(Field::RowTitle { block: block.to_owned(), row: r.id.clone() }, "Título", 13., FontWeight::NORMAL, theme::ink(), window, cx);
            let next = self.text_input(Field::RowNext { block: block.to_owned(), row: r.id.clone() }, "Siguiente paso", 12.5, FontWeight::NORMAL, theme::ink_2(), window, cx);
            let ticket_in = self.plain_input(block, r, "ticket", "ID", window, cx);
            let who_in = self.plain_input(block, r, "who", "Quién", window, cx);
            let pr_in = self.plain_input(block, r, "pr", "—", window, cx);
            let chars = r.ticket.chars().count().max(2) as f32;
            let pill = div()
                .w(px((chars * 6.9 + 16.).clamp(34., 86.)))
                .rounded(px(6.))
                .bg(theme::alpha(c, 0.13))
                .child(Input::new(&ticket_in).appearance(false).with_size(Size::XSmall).text_color(c).font_family(theme::FONT_MONO).text_size(px(11.)))
                .into_any_element();
            let who = r.who.trim();
            let avatar = div()
                .size(px(18.))
                .flex_none()
                .rounded_full()
                .bg(person_color(who))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(9.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::card_bg())
                .when(who.is_empty(), |d| d.bg(theme::card_surface_2()).border_1().border_dashed().border_color(theme::card_line_2()))
                .child(who.chars().next().map(|ch| ch.to_uppercase().to_string()).unwrap_or_default());
            // The avatar is the "who" field: a click swaps it for an input.
            let key = (block.to_owned(), r.id.clone());
            let who_cell = if self.editing_who.as_ref() == Some(&key) {
                div().w(px(72.)).flex_none().rounded(px(5.)).bg(theme::card_surface_2()).child(Input::new(&who_in).appearance(false).with_size(Size::XSmall).text_size(px(11.))).into_any_element()
            } else {
                let tip = if who.is_empty() { "Asignar".to_owned() } else { who.to_owned() };
                avatar
                    .id(SharedString::from(format!("nb-who-{block}-{}", r.id)))
                    .cursor_pointer()
                    .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.editing_who = Some(key.clone());
                        if let Some((st, _)) = this.plain.get(&(key.0.clone(), key.1.clone(), "who")) {
                            st.update(cx, |s, cx| s.focus(window, cx));
                        }
                        cx.notify();
                    }))
                    .into_any_element()
            };
            let next_cell = div().flex().items_center().gap(px(8.)).child(who_cell).child(div().flex_1().min_w_0().child(next)).into_any_element();
            let pr = div()
                .w(px(52.))
                .child(Input::new(&pr_in).appearance(false).with_size(Size::XSmall).font_family(theme::FONT_MONO).text_size(px(11.)).text_color(theme::ink_2()))
                .into_any_element();
            let drag = RowDrag { block: block.to_owned(), row: r.id.clone(), label: if r.ticket.is_empty() { "Ticket".to_owned() } else { r.ticket.clone() } };
            let (to_block, before) = (block.to_owned(), r.id.clone());
            let (del_block, del_row) = (block.to_owned(), r.id.clone());
            let rgroup = SharedString::from(format!("nb-rg-{block}-{}", r.id));
            card = card.child(
                div()
                    .id(SharedString::from(format!("nb-row-{block}-{}", r.id)))
                    .group(rgroup.clone())
                    .relative()
                    .py(px(8.))
                    .border_t_1()
                    .border_color(theme::card_line())
                    .hover(|s| s.bg(theme::card_surface_2()))
                    .drag_over::<RowDrag>(|s, _, _, _| s.border_t_2().border_color(theme::card_violet()))
                    .on_drop(cx.listener(move |this, d: &RowDrag, _, cx| this.drop_row(d, &to_block, Some(&before), cx)))
                    .child(
                        div()
                            .id(SharedString::from(format!("nb-rowgrip-{block}-{}", r.id)))
                            .absolute()
                            .left(px(1.))
                            .top(px(10.))
                            .invisible()
                            .group_hover(rgroup.clone(), |s| s.visible())
                            .cursor_grab()
                            .child(ui::icon(IconName::GripVertical, 11., theme::ink_muted()))
                            .on_drag(drag, |d, _, _, cx| {
                                let l = d.label.clone();
                                cx.new(move |_| DragGhost(l))
                            }),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("nb-rowdel-{block}-{}", r.id)))
                            .absolute()
                            .right(px(4.))
                            .top(px(9.))
                            .invisible()
                            .group_hover(rgroup, |s| s.visible())
                            .cursor_pointer()
                            .child(ui::icon(IconName::X, 11., theme::ink_muted()))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let res = this.doc.delete_row(&del_block, &del_row);
                                this.apply_local(res, cx);
                            })),
                    )
                    .child(cols(pill, title, next_cell, pr)),
            );
        }
        let (add_block, drop_block) = (block.to_owned(), block.to_owned());
        card.child(
            div()
                .id(SharedString::from(format!("nb-addrow-{block}")))
                .px(px(16.))
                .py(px(8.))
                .border_t_1()
                .border_color(theme::card_line())
                .text_size(px(12.))
                .text_color(theme::ink_muted())
                .cursor_pointer()
                .hover(|s| s.text_color(theme::ink()))
                .drag_over::<RowDrag>(|s, _, _, _| s.border_t_2().border_color(theme::card_violet()))
                .on_drop(cx.listener(move |this, d: &RowDrag, _, cx| this.drop_row(d, &drop_block, None, cx)))
                .child("+ Agregar ticket")
                .on_click(cx.listener(move |this, _, _, cx| this.add_row(&add_block, cx))),
        )
        .into_any_element()
    }
}

#[cfg(feature = "snapshot")]
impl NotebookView {
    /// `CODIBY_SNAPSHOT_NOTEBOOK_AGENT_TYPING=1`: the agent is halfway through
    /// typing into the first ticket row's next step, cursor at the caret.
    pub fn selftest_agent_typing(&mut self, cx: &mut Context<Self>) {
        let Some((block, row)) = self.blocks.iter().find_map(|b| match &b.kind {
            BlockKind::Tickets { rows, .. } => rows.first().map(|r| (b.id.clone(), r.clone())),
            _ => None,
        }) else { return };
        let field = Field::RowNext { block: block.clone(), row: row.id.clone() };
        let old = row.next.text.clone();
        let insert = " y luego desplegar en ephemeral para que Veni lo pruebe con el caso de internet sin workflow antes del viernes".to_owned();
        let half = typing_time(&insert, 14);
        let now = Instant::now();
        self.typing = Some(Typing { field: field.clone(), span: old.len()..old.len(), old, insert, began: now - half });
        self.stale.insert(field.clone());
        self.cursor = Some(AgentCursor { from: None, to: block, field: Some(field), started: now - Duration::from_secs(2), last_activity: now, travel: None, bow: 1. });
        cx.notify();
    }

    /// `CODIBY_SNAPSHOT_NOTEBOOK_TYPE=1`: type into the title the way the IME
    /// does, bold its first word and add a ticket row, as a user would.
    pub fn selftest_type(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(title) = self.blocks.iter().find(|b| matches!(b.kind, BlockKind::Title(_))).map(|b| Field::Block(b.id.clone())) else { return };
        let Some(state) = self.editors.get(&title).map(|e| e.state.clone()) else { return };
        let end = utf16_len(&state.read(cx).value());
        state.update(cx, |s, cx| s.replace_text_in_range(Some(end..end), " ✓", window, cx));
        state.update(cx, |s, cx| s.set_selected_range(0..6, cx));
        self.toggle_mark(&title, Mark::Bold, cx);
        if let Some(t) = self.blocks.iter().find(|b| matches!(b.kind, BlockKind::Tickets { .. })).map(|b| b.id.clone()) {
            self.add_row(&t, cx);
        }
    }
}

/// The rich text fields of a block, with their current text.
fn fields_of(b: &Block) -> Vec<(Field, RichText)> {
    match &b.kind {
        BlockKind::Title(t) | BlockKind::Paragraph(t) => vec![(Field::Block(b.id.clone()), t.clone())],
        BlockKind::Heading { text, .. } | BlockKind::Callout { text, .. } => vec![(Field::Block(b.id.clone()), text.clone())],
        BlockKind::Checklist(items) => items.iter().map(|i| (Field::Item { block: b.id.clone(), item: i.id.clone() }, i.text.clone())).collect(),
        BlockKind::Tickets { rows, .. } => rows
            .iter()
            .flat_map(|r| {
                [
                    (Field::RowTitle { block: b.id.clone(), row: r.id.clone() }, r.title.clone()),
                    (Field::RowNext { block: b.id.clone(), row: r.id.clone() }, r.next.clone()),
                ]
            })
            .collect(),
        BlockKind::Divider | BlockKind::Unknown(_) => vec![],
    }
}

actions!(notebook, [ToggleBold, ToggleItalic, ToggleStrike, ToggleCode, Undo, Redo]);

/// Cmd-B / Cmd-I / Cmd-Shift-X / Cmd-E inside a notebook field.
pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-b", ToggleBold, Some("Input")),
        KeyBinding::new("cmd-i", ToggleItalic, Some("Input")),
        KeyBinding::new("cmd-shift-x", ToggleStrike, Some("Input")),
        KeyBinding::new("cmd-e", ToggleCode, Some("Input")),
        // Inside the notebook, undo goes through the doc's own history (only the
        // user's edits), not the input's, which would also hold remote changes.
        KeyBinding::new("cmd-z", Undo, Some("Notebook > Input")),
        KeyBinding::new("cmd-shift-z", Redo, Some("Notebook > Input")),
        KeyBinding::new("cmd-z", Undo, Some("Notebook")),
        KeyBinding::new("cmd-shift-z", Redo, Some("Notebook")),
    ]);
}

impl Focusable for NotebookView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn ago(t: Instant) -> String {
    let s = t.elapsed().as_secs();
    match s {
        0..=44 => "hace un momento".to_owned(),
        45..=3599 => format!("hace {} min", (s + 30) / 60),
        _ => format!("hace {} h", s / 3600),
    }
}

impl NotebookView {
    /// Under the title: what is in the notebook and when the agent last touched it.
    fn render_meta(&self) -> AnyElement {
        let (mut tickets, mut open, mut done) = (0, 0, 0);
        for b in &self.blocks {
            match &b.kind {
                BlockKind::Tickets { rows, .. } => tickets += rows.len(),
                BlockKind::Checklist(items) => {
                    done += items.iter().filter(|i| i.checked).count();
                    open += items.iter().filter(|i| !i.checked).count();
                }
                _ => {}
            }
        }
        let mut parts = vec![];
        if tickets > 0 {
            parts.push(format!("{tickets} {}", if tickets == 1 { "ticket" } else { "tickets" }));
        }
        if open + done > 0 {
            parts.push(format!("{done}/{} pendientes hechos", open + done));
        }
        if let Some(t) = self.agent_at {
            parts.push(format!("el agente editó {}", ago(t)));
        }
        div()
            .pt(px(6.))
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(px(12.))
            .text_color(theme::ink_muted())
            .children(parts.into_iter().enumerate().flat_map(|(i, p)| {
                let dot = (i > 0).then(|| div().child("·").into_any_element());
                dot.into_iter().chain(std::iter::once(div().child(p).into_any_element()))
            }))
            .into_any_element()
    }

    fn render_header(&mut self, agent_busy: bool, cx: &mut Context<Self>) -> AnyElement {
        let (glyph, color, label) = if !self.loaded {
            (IconName::LoaderCircle, theme::ink_muted(), "Cargando…")
        } else if agent_busy {
            (IconName::Sparkles, theme::card_violet(), "El agente está editando")
        } else {
            (IconName::CloudCheck, theme::ink_muted(), "Guardado")
        };
        div()
            .h(px(38.))
            .flex_none()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(16.))
            .border_b_1()
            .border_color(theme::card_line())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(8.))
                    .py(px(3.))
                    .rounded(px(7.))
                    .when(agent_busy, |d| d.bg(theme::alpha(theme::card_violet(), 0.12)))
                    .text_size(px(11.5))
                    .text_color(if agent_busy { theme::card_violet() } else { theme::ink_muted() })
                    .child(ui::icon(glyph, 12., color))
                    .child(label),
            )
            .child(div().flex_1())
            .when_some(self.error.clone(), |d, e| d.child(div().text_size(px(11.5)).text_color(theme::card_red()).child(e)))
            .when(self.can_undo_agent, |d| {
                d.child(
                    div()
                        .id("nb-undo-agent")
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .px(px(9.))
                        .py(px(4.))
                        .rounded(px(7.))
                        .border_1()
                        .border_color(theme::card_line_2())
                        .cursor_pointer()
                        .text_size(px(11.5))
                        .text_color(theme::ink_2())
                        .hover(|s| s.bg(theme::card_surface_2()).text_color(theme::ink()))
                        .child(ui::icon(IconName::Undo2, 12., theme::ink_2()))
                        .child("Deshacer al agente")
                        .on_click(cx.listener(|this, _, _, cx| this.undo_agent(cx))),
                )
            })
            .into_any_element()
    }
}

/// The agent's pointer ("burbuja", the soft style the user picked): a chubby
/// rounded arrow in solid violet with a white rim and a soft shadow, rendered
/// from SVG; the viewBox leaves room around the arrow so the shadow is not cut.
const POINTER_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="68" viewBox="-3 -2 32 34">
<defs><filter id="s" x="-40%" y="-40%" width="180%" height="180%"><feDropShadow dx="0" dy="2.5" stdDeviation="2.5" flood-color="#000" flood-opacity="0.35"/></filter></defs>
<path filter="url(#s)" d="M5.5 4.5c0-1.2 1.3-1.9 2.3-1.2l12.6 8.6c1.1.7.8 2.4-.5 2.6l-4.6.8c-.6.1-1 .4-1.3.9l-2.3 4.4c-.6 1.2-2.4 1-2.7-.3z" fill="#8b7cff" stroke="#ffffff" stroke-width="2" stroke-linejoin="round"/>
</svg>"##;

/// The mockup draws the 26×28 arrow at 22×24.
const POINTER_SCALE: f32 = 22. / 26.;

fn pointer_image() -> std::sync::Arc<Image> {
    static IMG: std::sync::OnceLock<std::sync::Arc<Image>> = std::sync::OnceLock::new();
    IMG.get_or_init(|| std::sync::Arc::new(Image::from_bytes(ImageFormat::Svg, POINTER_SVG.as_bytes().to_vec()))).clone()
}

/// The arrow plus the "agente" bubble growing out of its tip.
fn agent_pointer(opacity: f32) -> impl IntoElement {
    let k = POINTER_SCALE;
    div()
        .relative()
        .opacity(opacity)
        .child(img(pointer_image()).absolute().left(px(-3. * k)).top(px(-2. * k)).w(px(32. * k)).h(px(34. * k)))
        .child(
            div()
                .absolute()
                .left(px(14.))
                .top(px(16.))
                .px(px(10.))
                .py(px(4.))
                .rounded_tl(px(4.))
                .rounded_tr(px(12.))
                .rounded_br(px(12.))
                .rounded_bl(px(12.))
                .bg(gpui_kit::rgb(0x8b7cff))
                .shadow_md()
                .text_size(px(11.))
                .line_height(px(14.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(gpui_kit::rgb(0xffffff))
                .whitespace_nowrap()
                .child("agente"),
        )
}

impl NotebookView {
    /// Where the cursor is this frame (view coordinates) and its opacity, or None when hidden.
    fn cursor_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<(Point<Pixels>, f32)> {
        let c = self.cursor.as_ref()?;
        let typing_here = self.typing.as_ref().is_some_and(|t| Some(&t.field) == c.field.as_ref());
        let idle = if typing_here { Duration::ZERO } else { c.last_activity.elapsed() };
        if idle > LINGER + FADE {
            self.cursor = None;
            self.cursor_at = None;
            return None;
        }
        let origin = self.origin.get();
        let target = match c.field.as_ref().and_then(|f| self.field_bounds.borrow().get(f).copied().map(|b| (f.clone(), b))) {
            // At the caret: where the agent is typing, or the end of the field's text.
            // The input lays its text out (wrapping included), so ask it where that index is.
            Some((field, b)) => {
                let size = *self.field_size.get(&field).unwrap_or(&13.);
                let editor = self.editors.get(&field).map(|e| e.state.clone());
                let caret_text = match &self.typing {
                    Some(t) if t.field == field => {
                        let n = typed_chars(&t.insert, t.began.elapsed());
                        format!("{}{}", &t.old[..t.span.start], t.insert.chars().take(n).collect::<String>())
                    }
                    _ => editor.as_ref().map(|e| e.read(cx).value().to_string()).unwrap_or_default(),
                };
                // Ask the input where the last typed character sits (its lookup is
                // off by a wrap for the very end of the text) and step past it.
                let ix = utf16_len(&caret_text);
                let last_w = caret_text.chars().last().map(|ch| if ch == ' ' { size * 0.3 } else { size * 0.55 }).unwrap_or(0.);
                let caret = if ix == 0 {
                    None
                } else {
                    editor.and_then(|e| e.update(cx, |s, cx| s.bounds_for_range(ix - 1..ix, b, window, cx)))
                };
                match caret {
                    Some(c) => point(c.origin.x - origin.x + px(last_w), c.origin.y - origin.y + c.size.height * 0.75),
                    None => point(b.origin.x - origin.x + px(4.), b.origin.y - origin.y + px(size * 0.9)),
                }
            }
            None => {
                let bounds = *self.block_bounds.borrow().get(&c.to)?;
                point(bounds.origin.x - origin.x + bounds.size.width * 0.35, bounds.origin.y - origin.y + bounds.size.height / 2. - px(6.))
            }
        };
        let from = c.from.unwrap_or(point(target.x - px(60.), target.y - px(40.)));
        let dist: f32 = (((target.x - from.x) / px(1.)).powi(2) + ((target.y - from.y) / px(1.)).powi(2)).sqrt();
        let travel = *self.cursor.as_mut()?.travel.get_or_insert(Duration::from_millis((260. + dist * 0.9).clamp(280., 900.) as u64));
        let c = self.cursor.as_ref()?;
        let t = (c.started.elapsed().as_secs_f32() / travel.as_secs_f32()).clamp(0., 1.);
        let pos = if t < 1. {
            // A gentle arc (a quadratic curve bowed sideways), eased in and out.
            let k = ease_in_out(t);
            let (dx, dy) = (((target.x - from.x) / px(1.)), ((target.y - from.y) / px(1.)));
            let bow = (dist * 0.18).min(60.) * c.bow;
            let len = dist.max(1.);
            let ctrl = point(px(((from.x / px(1.)) + (target.x / px(1.))) / 2. - dy / len * bow), px(((from.y / px(1.)) + (target.y / px(1.))) / 2. + dx / len * bow));
            let q = |a: f32, b: f32, m: f32| (1. - k).powi(2) * a + 2. * (1. - k) * k * m + k * k * b;
            point(px(q((from.x / px(1.)), (target.x / px(1.)), (ctrl.x / px(1.)))), px(q((from.y / px(1.)), (target.y / px(1.)), (ctrl.y / px(1.)))))
        } else {
            // Following the caret while typing: glide rather than jump letter to letter.
            let prev = self.cursor_at.unwrap_or(target);
            point(prev.x + (target.x - prev.x) * 0.6, prev.y + (target.y - prev.y) * 0.6)
        };
        let opacity = if idle > LINGER { 1. - ((idle - LINGER).as_secs_f32() / FADE.as_secs_f32()).clamp(0., 1.) } else { 1. };
        self.cursor_at = Some(pos);
        window.request_animation_frame();
        Some((pos, opacity))
    }
}

impl Render for NotebookView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.glow.retain(|_, t| t.elapsed() < GLOW);
        if !self.glow.is_empty() || self.typing.is_some() {
            window.request_animation_frame();
        }
        let agent_busy = self.agent_at.is_some_and(|t| t.elapsed() < Duration::from_millis(1500));
        if agent_busy && !self.busy_timer {
            self.busy_timer = true;
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(1600)).await;
                let _ = this.update(cx, |this, cx| {
                    this.busy_timer = false;
                    cx.notify();
                });
            })
            .detach();
        }

        let header = self.render_header(agent_busy, cx);
        let blocks = self.blocks.clone();
        // The scroll area's children are a spacer and then one row per block,
        // so scroll_to_item can bring the block the agent edits into view.
        let row = || div().w_full().max_w(px(MAX_W)).px(px(56.));
        let mut scroll = div()
            .id("nb-scroll")
            .track_scroll(&self.scroll)
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .items_center()
            .child(div().h(px(26.)).flex_none());
        if self.loaded && blocks.is_empty() {
            scroll = scroll.child(
                row().child(
                    div()
                        .mt(px(40.))
                        .p(px(22.))
                        .rounded(px(12.))
                        .border_1()
                        .border_dashed()
                        .border_color(theme::card_line_2())
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(8.))
                        .child(ui::icon(IconName::Sparkles, 18., theme::card_violet()))
                        .child(div().text_size(px(13.5)).text_color(theme::ink()).child("Este cuaderno está vacío"))
                        .child(div().text_size(px(12.)).text_color(theme::ink_muted()).child("Pídele al agente que lo arme, por ejemplo «arma mi hoja de tickets de esta semana».")),
                ),
            );
        }
        for b in &blocks {
            let el = self.render_block(b, window, cx);
            scroll = scroll.child(row().child(el));
        }
        scroll = scroll.child(div().h(px(140.)).flex_none());
        // After the blocks: their inputs now hold this frame's text, so the caret lookup agrees with them.
        let cursor = self.cursor_frame(window, cx);

        div()
            .key_context("Notebook")
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &Undo, _, cx| this.undo_local(cx)))
            .on_action(cx.listener(|this, _: &Redo, _, cx| this.redo_local(cx)))
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::card_bg())
            .relative()
            .child({
                let origin = self.origin.clone();
                canvas(move |bounds, _, _| origin.set(bounds.origin), |_, _, _, _| {}).absolute().size_full()
            })
            .child(header)
            .child(scroll)
            .when_some(cursor, |d, (pos, opacity)| d.child(div().absolute().left(pos.x).top(pos.y).child(agent_pointer(opacity))))
    }
}
