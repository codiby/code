//! The notebook tab: the session's block document beside the chat, drawn the
//! way the approved mockup looks (tickets grouped in cards by status, callouts,
//! checklists) and edited in place.
//!
//! Every rich text field is a gpui-kit `TextareaState` whose runs come from the
//! Y.Text marks as decorations. The doc ([`NotebookDoc`]) is the source of
//! truth: a local edit is diffed against it and written there (the resulting
//! Yjs update is POSTed to the bridge); a remote change rewrites only the part
//! of the input that changed, so the caret stays where the user left it.

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::time::{Duration, Instant};

use base64::Engine;
use gpui_kit::assets::IconName;
use gpui_kit::component::input::{InputEvent, Textarea, TextareaState, TextDecoration};
use gpui_kit::component::{Sizable as _, Size};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};

use super::doc::{Block, BlockKind, Field, Item, Mark, Marks, NotebookDoc, RichText, Row, TextEdit};
use crate::{api, theme, ui};

const GLOW: Duration = Duration::from_millis(1800);
const MAX_W: f32 = 720.;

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
        self.refresh_blocks();
        cx.notify();
    }

    /// A `notebook_presence` frame: light up the blocks the agent just touched.
    pub fn on_presence_frame(&mut self, frame: &Value, cx: &mut Context<Self>) {
        let now = Instant::now();
        for id in frame.get("blocks").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
            self.glow.insert(id.to_owned(), now);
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
        } else if self.stale.contains(field) {
            let editor = self.editors.get_mut(field).unwrap();
            if !editor.state.read(cx).is_composing() {
                self.stale.remove(field);
                let current = editor.state.read(cx).value().to_string();
                if let Some((range, insert)) = diff_span(&current, &rich.text) {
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
                editor.shown = rich.text.clone();
                self.redecorate(field, cx);
            }
        }
        self.editors[field].state.clone()
    }

    fn text_input(&mut self, field: Field, placeholder: &'static str, size: f32, weight: FontWeight, color: Rgba, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let state = self.editor(&field, placeholder, window, cx);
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
                self.text_input(Field::Block(id.clone()), "Sin título", 28., FontWeight::BOLD, theme::ink(), window, cx)
            }
            BlockKind::Heading { level, .. } => {
                let size = match level {
                    1 => 22.,
                    2 => 17.,
                    _ => 14.5,
                };
                div().pt(px(14.)).child(self.text_input(Field::Block(id.clone()), "Encabezado", size, FontWeight::SEMIBOLD, theme::ink(), window, cx)).into_any_element()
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
                    .child(div().flex_none().text_size(px(14.)).child(icon.clone()))
                    .child(div().flex_1().min_w_0().child(input))
                    .into_any_element()
            }
            BlockKind::Divider => div().my(px(14.)).h(px(1.)).bg(theme::card_line()).into_any_element(),
            BlockKind::Checklist(items) => {
                let mut col = div().flex().flex_col().gap(px(2.));
                for item in items.clone() {
                    col = col.child(self.render_item(&id, &item, window, cx));
                }
                col.into_any_element()
            }
            BlockKind::Tickets { label, tone, rows } => self.render_tickets(&id, label, tone, rows, window, cx),
            BlockKind::Unknown(t) => div().text_size(px(12.)).text_color(theme::ink_muted()).child(format!("Bloque «{t}» (actualiza la app para verlo)")).into_any_element(),
        };
        div()
            .id(SharedString::from(format!("nb-block-{id}")))
            .w_full()
            .rounded(px(10.))
            .my(px(3.))
            .when(glow > 0., |d| d.bg(theme::alpha(theme::card_violet(), 0.22 * glow)).border_l_2().border_color(theme::alpha(theme::card_violet(), glow)))
            .child(body)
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
                .child(div().w(px(52.)).flex_none().flex().justify_end().child(d))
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
            let pill = div()
                .px(px(7.))
                .py(px(2.))
                .rounded(px(6.))
                .bg(theme::alpha(c, 0.13))
                .text_color(c)
                .font_family(theme::FONT_MONO)
                .text_size(px(11.))
                .child(if r.ticket.is_empty() { "—".to_owned() } else { r.ticket.clone() })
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
                .child(who.chars().next().map(|ch| ch.to_uppercase().to_string()).unwrap_or_default());
            let next_cell = div().flex().items_center().gap(px(8.)).when(!who.is_empty(), |d| d.child(avatar)).child(div().flex_1().min_w_0().child(next)).into_any_element();
            let pr = div()
                .font_family(theme::FONT_MONO)
                .text_size(px(11.))
                .text_color(if r.pr.is_empty() { theme::ink_muted() } else { theme::ink_2() })
                .child(if r.pr.is_empty() { "—".to_owned() } else { r.pr.clone() })
                .into_any_element();
            card = card.child(
                div()
                    .id(SharedString::from(format!("nb-row-{block}-{}", r.id)))
                    .py(px(8.))
                    .border_t_1()
                    .border_color(theme::card_line())
                    .hover(|s| s.bg(theme::card_surface_2()))
                    .child(cols(pill, title, next_cell, pr)),
            );
        }
        card.into_any_element()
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

actions!(notebook, [ToggleBold, ToggleItalic, ToggleStrike, ToggleCode]);

/// Cmd-B / Cmd-I / Cmd-Shift-X / Cmd-E inside a notebook field.
pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-b", ToggleBold, Some("Input")),
        KeyBinding::new("cmd-i", ToggleItalic, Some("Input")),
        KeyBinding::new("cmd-shift-x", ToggleStrike, Some("Input")),
        KeyBinding::new("cmd-e", ToggleCode, Some("Input")),
    ]);
}

impl Focusable for NotebookView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for NotebookView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.glow.retain(|_, t| t.elapsed() < GLOW);
        if !self.glow.is_empty() {
            window.request_animation_frame();
        }
        let agent_busy = self.agent_at.is_some_and(|t| t.elapsed() < Duration::from_millis(1500));
        if agent_busy {
            let t = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(1600)).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            });
            t.detach();
        }

        let status = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(22.))
            .py(px(8.))
            .text_size(px(11.5))
            .text_color(theme::ink_muted())
            .child(div().size(px(7.)).rounded_full().bg(if agent_busy { theme::card_violet() } else { theme::card_green() }))
            .child(if agent_busy { "El agente está editando" } else if self.loaded { "Sincronizado" } else { "Cargando…" })
            .child(div().flex_1())
            .when_some(self.error.clone(), |d, e| d.child(div().text_color(theme::card_red()).child(e)))
            .when(self.can_undo_agent, |d| {
                d.child(
                    div()
                        .id("nb-undo-agent")
                        .px(px(9.))
                        .py(px(3.))
                        .rounded(px(7.))
                        .cursor_pointer()
                        .text_color(theme::ink_2())
                        .hover(|s| s.bg(theme::card_surface_2()))
                        .child("↶ Deshacer cambios del agente")
                        .on_click(cx.listener(|this, _, _, cx| this.undo_agent(cx))),
                )
            });

        let blocks = self.blocks.clone();
        let mut page = div().w_full().max_w(px(MAX_W)).mx_auto().px(px(40.)).pt(px(14.)).pb(px(120.)).flex().flex_col();
        if self.loaded && blocks.is_empty() {
            page = page.child(
                div()
                    .pt(px(40.))
                    .text_size(px(13.))
                    .text_color(theme::ink_muted())
                    .child("El cuaderno está vacío. Pídele al agente que lo arme, por ejemplo «arma mi hoja de tickets».")
                    .into_any_element(),
            );
        }
        for b in &blocks {
            page = page.child(self.render_block(b, window, cx));
        }

        div()
            .key_context("Notebook")
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::card_bg())
            .child(status)
            .child(div().id("nb-scroll").flex_1().min_h_0().overflow_y_scroll().child(page))
    }
}
