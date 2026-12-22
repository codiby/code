//! Tables with whatever columns the user or the agent give them: editable
//! column names, a menu per column (kind, move, delete), and cells drawn by
//! their column's kind. Also the "add a block" menu.

use std::time::{Duration, Instant};

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{Sizable as _, Size};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::doc::{Column, ColumnKind, Field, RichText, Row};
use super::view::{DragGhost, NotebookView, RowDrag, new_id, person_color, tone_color};
use crate::{theme, ui};

/// Room at the end of every row: the "+" of the header, the "×" of the rows.
const TAIL_W: f32 = 22.;
const GAP: f32 = 14.;
const PAD: f32 = 14.;

/// The single-line names a table has.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum PlainKey {
    Label(String),
    Column { block: String, column: String },
}

impl PlainKey {
    pub(super) fn block(&self) -> &str {
        match self {
            PlainKey::Label(b) | PlainKey::Column { block: b, .. } => b,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum NbMenu {
    Column { block: String, column: String },
    /// "Add a block" after this one (`None`: at the end).
    Insert(Option<String>),
}

fn kind_label(k: ColumnKind) -> (&'static str, IconName) {
    match k {
        ColumnKind::Text => ("Texto", IconName::ALargeSmall),
        ColumnKind::Link => ("Link", IconName::Link),
        ColumnKind::Tag => ("Etiqueta", IconName::Tag),
        ColumnKind::Person => ("Persona", IconName::User),
        ColumnKind::Date => ("Fecha", IconName::Calendar),
        ColumnKind::Number => ("Número", IconName::Hash),
        ColumnKind::Checkbox => ("Casilla", IconName::SquareCheck),
        ColumnKind::Id => ("Código", IconName::Code),
    }
}

/// A column's width: fixed, or (minimum, share of the spare room) for prose.
enum Width {
    Fixed(f32),
    Flex(f32, f32),
}

fn width_of(columns: &[Column], ix: usize) -> Width {
    match columns[ix].kind {
        // The first prose column is usually the one that says what the row is.
        ColumnKind::Text if columns.iter().position(|c| c.kind == ColumnKind::Text) == Some(ix) => Width::Flex(170., 1.6),
        ColumnKind::Text => Width::Flex(130., 1.),
        ColumnKind::Id => Width::Fixed(96.),
        ColumnKind::Tag => Width::Fixed(112.),
        ColumnKind::Person => Width::Fixed(104.),
        ColumnKind::Date => Width::Fixed(92.),
        ColumnKind::Number => Width::Fixed(74.),
        ColumnKind::Checkbox => Width::Fixed(64.),
        ColumnKind::Link => Width::Fixed(110.),
    }
}

pub(super) fn min_width(columns: &[Column]) -> f32 {
    let cols: f32 = (0..columns.len()).map(|i| match width_of(columns, i) { Width::Fixed(w) | Width::Flex(w, _) => w }).sum();
    cols + GAP * columns.len() as f32 + TAIL_W + PAD * 2.
}

/// The same word always gets the same colour; darker on the light theme, where the palette would wash out.
fn tag_color(text: &str) -> Rgba {
    let c = person_color(&text.to_lowercase());
    if theme::is_light() { Rgba { r: c.r * 0.62, g: c.g * 0.62, b: c.b * 0.62, a: c.a } } else { c }
}

/// What counts as ticked in a checkbox cell the agent (or a kind change) left as text.
pub(super) fn is_checked(text: &str) -> bool {
    matches!(text.trim().to_lowercase().as_str(), "x" | "✓" | "✔" | "✅" | "sí" | "si" | "yes" | "true" | "1")
}

/// The checkbox of a checklist item or a table cell.
pub(super) fn check_box(id: String, checked: bool) -> Stateful<Div> {
    div()
        .id(SharedString::from(id))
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
}

impl NotebookView {
    // ── Actions ─────────────────────────────────────────────────────────────

    fn toggle_menu(&mut self, menu: NbMenu, cx: &mut Context<Self>) {
        // The press that closed this same menu (mouse_down_out) must not reopen it.
        let just_closed = self.menu_closed.take().is_some_and(|(m, at)| m == menu && at.elapsed() < Duration::from_millis(300));
        self.menu = (!just_closed).then_some(menu);
        cx.notify();
    }

    fn close_menu(&mut self, cx: &mut Context<Self>) {
        if let Some(m) = self.menu.take() {
            self.menu_closed = Some((m, Instant::now()));
            cx.notify();
        }
    }

    fn insert_block(&mut self, after: Option<&str>, kind: &str, cx: &mut Context<Self>) {
        let id = new_id(&kind[..3]);
        let res = self.doc.insert_block(after, kind, &id);
        self.focus_next = match kind {
            "divider" => None,
            "checklist" => Some(Field::Item { block: id.clone(), item: format!("{id}-1") }),
            "table" => Some(Field::Cell { block: id.clone(), row: format!("{id}-1"), column: "nombre".into() }),
            _ => Some(Field::Block(id)),
        };
        self.apply_local(res, cx);
    }

    fn add_column(&mut self, block: &str, cx: &mut Context<Self>) {
        let id = new_id("col");
        let res = self.doc.insert_column(block, &id, "", ColumnKind::Text);
        // Straight to naming it.
        self.focus_plain = Some(PlainKey::Column { block: block.to_owned(), column: id });
        self.apply_local(res, cx);
    }

    pub(super) fn add_row(&mut self, block: &str, first: Option<&str>, cx: &mut Context<Self>) {
        let id = new_id("r");
        let res = self.doc.insert_row(block, &id);
        self.focus_next = first.map(|c| Field::Cell { block: block.to_owned(), row: id, column: c.to_owned() });
        self.apply_local(res, cx);
    }

    // ── Names ───────────────────────────────────────────────────────────────

    /// A single-line input over a table's or a column's name, kept in step with the doc while it is not focused.
    fn plain_input(&mut self, key: PlainKey, value: &str, placeholder: &'static str, window: &mut Window, cx: &mut Context<Self>) -> Entity<InputState> {
        let state = match self.plain.get(&key) {
            Some((state, _)) => {
                let state = state.clone();
                if state.read(cx).value() != value && !state.read(cx).focus_handle(cx).is_focused(window) {
                    state.update(cx, |s, cx| s.set_value(value.to_owned(), window, cx));
                }
                state
            }
            None => {
                let state = cx.new(|cx| {
                    let mut s = InputState::new(window, cx).placeholder(placeholder);
                    s.set_value(value.to_owned(), window, cx);
                    s
                });
                let k = key.clone();
                let sub = cx.subscribe_in(&state, window, move |this, st, ev: &InputEvent, _w, cx| {
                    if !matches!(ev, InputEvent::Change) {
                        return;
                    }
                    let v = st.read(cx).value().trim().to_owned();
                    let current = this.plain_value(&k);
                    if current.as_deref() == Some(v.as_str()) {
                        return;
                    }
                    let res = match &k {
                        PlainKey::Label(b) => this.doc.set_label(b, &v),
                        PlainKey::Column { block, column } => this.doc.rename_column(block, column, &v),
                    };
                    this.apply_local(res, cx);
                });
                self.plain.insert(key.clone(), (state.clone(), sub));
                state
            }
        };
        if self.focus_plain.as_ref() == Some(&key) {
            self.focus_plain = None;
            state.update(cx, |s, cx| s.focus(window, cx));
        }
        state
    }

    // ── Menus ───────────────────────────────────────────────────────────────

    /// A small popover hanging from the element it is a child of.
    fn popover(&self, items: Vec<AnyElement>, cx: &mut Context<Self>) -> AnyElement {
        let list = div()
            .id("nb-menu")
            .occlude()
            .w(px(188.))
            .p(px(5.))
            .rounded(px(10.))
            .bg(theme::card_surface())
            .border_1()
            .border_color(theme::card_line_2())
            .shadow_lg()
            .flex()
            .flex_col()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| this.close_menu(cx)))
            .children(items);
        div()
            .absolute()
            .top_0()
            .left_0()
            .child(deferred(anchored().anchor(Anchor::TopLeft).offset(point(px(0.), px(24.))).snap_to_window_with_margin(px(8.)).child(list)).with_priority(1))
            .into_any_element()
    }

    fn menu_item(&self, id: String, glyph: IconName, label: &'static str, on: bool, danger: bool, cx: &mut Context<Self>, act: impl Fn(&mut Self, &mut Context<Self>) + 'static) -> AnyElement {
        let color = if danger { theme::card_red() } else { theme::ink_2() };
        div()
            .id(SharedString::from(id))
            .h(px(27.))
            .px(px(7.))
            .rounded(px(6.))
            .flex()
            .items_center()
            .gap(px(8.))
            .cursor_pointer()
            .text_size(px(12.))
            .text_color(color)
            .hover(|s| s.bg(theme::card_surface_2()))
            .child(ui::icon(glyph, 13., if danger { color } else { theme::ink_muted() }))
            .child(div().flex_1().child(label))
            .when(on, |d| d.child(ui::icon(IconName::Check, 12., theme::card_violet())))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.menu = None;
                act(this, cx);
                cx.notify();
            }))
            .into_any_element()
    }

    pub(super) fn insert_menu(&self, after: Option<String>, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.menu != Some(NbMenu::Insert(after.clone())) {
            return None;
        }
        let items = [
            ("paragraph", "Párrafo", IconName::Pilcrow),
            ("heading", "Encabezado", IconName::Heading),
            ("table", "Tabla", IconName::Table),
            ("checklist", "Pendientes", IconName::ListTodo),
            ("callout", "Nota destacada", IconName::Lightbulb),
            ("divider", "Separador", IconName::Minus),
        ]
        .into_iter()
        .map(|(kind, label, glyph)| {
            let after = after.clone();
            self.menu_item(format!("nb-ins-{kind}"), glyph, label, false, false, cx, move |this, cx| this.insert_block(after.as_deref(), kind, cx))
        })
        .collect();
        Some(self.popover(items, cx))
    }

    pub(super) fn open_insert_menu(&mut self, after: Option<String>, cx: &mut Context<Self>) {
        self.toggle_menu(NbMenu::Insert(after), cx);
    }

    fn column_menu(&self, block: &str, columns: &[Column], ix: usize, cx: &mut Context<Self>) -> Option<AnyElement> {
        let col = &columns[ix];
        if self.menu != Some(NbMenu::Column { block: block.to_owned(), column: col.id.clone() }) {
            return None;
        }
        let ids = || (block.to_owned(), col.id.clone());
        let mut items: Vec<AnyElement> = ColumnKind::ALL
            .into_iter()
            .map(|k| {
                let (label, glyph) = kind_label(k);
                let (b, c) = ids();
                self.menu_item(format!("nb-kind-{}", k.key()), glyph, label, k == col.kind, false, cx, move |this, cx| {
                    let res = this.doc.set_column_kind(&b, &c, k);
                    this.apply_local(res, cx);
                    this.redecorate_all(cx);
                })
            })
            .collect();
        items.push(div().my(px(4.)).h(px(1.)).bg(theme::card_line()).into_any_element());
        for (by, label, glyph, can) in [(-1, "Mover a la izquierda", IconName::ArrowLeft, ix > 0), (1, "Mover a la derecha", IconName::ArrowRight, ix + 1 < columns.len())] {
            if can {
                let (b, c) = ids();
                items.push(self.menu_item(format!("nb-colmove-{by}"), glyph, label, false, false, cx, move |this, cx| {
                    let res = this.doc.shift_column(&b, &c, by);
                    this.apply_local(res, cx);
                }));
            }
        }
        if columns.len() > 1 {
            let (b, c) = ids();
            items.push(self.menu_item("nb-coldel".into(), IconName::Trash, "Borrar columna", false, true, cx, move |this, cx| {
                let res = this.doc.delete_column(&b, &c);
                this.apply_local(res, cx);
            }));
        }
        Some(self.popover(items, cx))
    }

    // ── Drawing ─────────────────────────────────────────────────────────────

    fn sized(columns: &[Column], ix: usize) -> Div {
        match width_of(columns, ix) {
            Width::Fixed(w) => div().w(px(w)).flex_none(),
            Width::Flex(min, share) => {
                let mut d = div().flex_1().min_w(px(min));
                d.style().flex_grow = Some(share);
                d
            }
        }
    }

    fn render_cell(&mut self, block: &str, tone: Rgba, first: bool, row: &str, col: &Column, rich: &RichText, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let field = Field::Cell { block: block.to_owned(), row: row.to_owned(), column: col.id.clone() };
        let text = rich.text.trim();
        match col.kind {
            ColumnKind::Text => {
                let color = if first { theme::ink() } else { theme::ink_2() };
                self.text_input(field, "", 13., FontWeight::NORMAL, color, None, window, cx)
            }
            ColumnKind::Id | ColumnKind::Tag => {
                let is_id = col.kind == ColumnKind::Id;
                let c = if is_id { tone } else { tag_color(text) };
                let chars = text.chars().count() as f32;
                let (per, max) = if is_id { (6.9, 96.) } else { (6.6, 112.) };
                // Empty, it is just a place to type; filled, a chip as wide as its text.
                let w = if text.is_empty() { max } else { (chars * per + 33.).clamp(40., max) };
                let input = self.text_input(field, "", 11., FontWeight::MEDIUM, c, is_id.then_some(theme::FONT_MONO), window, cx);
                div()
                    .w(px(w))
                    .px(px(6.))
                    .rounded(px(6.))
                    .when(!text.is_empty(), |d| d.bg(theme::alpha(c, 0.14)))
                    .child(input)
                    .into_any_element()
            }
            ColumnKind::Person => {
                let who = text.to_owned();
                let input = self.text_input(field, "", 12.5, FontWeight::NORMAL, theme::ink_2(), None, window, cx);
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .when(!who.is_empty(), |d| {
                        d.child(
                            div()
                                .size(px(18.))
                                .flex_none()
                                .rounded_full()
                                .bg(person_color(&who))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(9.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::card_bg())
                                .child(who.chars().next().map(|ch| ch.to_uppercase().to_string()).unwrap_or_default()),
                        )
                    })
                    .child(div().flex_1().min_w_0().child(input))
                    .into_any_element()
            }
            ColumnKind::Date => self.text_input(field, "", 12.5, FontWeight::NORMAL, theme::ink_2(), None, window, cx),
            ColumnKind::Number | ColumnKind::Link => self.text_input(field, "", 11.5, FontWeight::NORMAL, theme::ink_2(), Some(theme::FONT_MONO), window, cx),
            ColumnKind::Checkbox => {
                let checked = is_checked(text);
                let (b, r, c) = (block.to_owned(), row.to_owned(), col.id.clone());
                check_box(format!("nb-cellck-{block}-{row}-{}", col.id), checked)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let res = this.doc.set_cell_checked(&b, &r, &c, !checked);
                        this.apply_local(res, cx);
                    }))
                    .into_any_element()
            }
        }
    }

    pub(super) fn render_table(&mut self, block: &str, label: &str, tone: &str, columns: &[Column], rows: &[Row], window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let c = tone_color(tone);
        let name = self.plain_input(PlainKey::Label(block.to_owned()), label, "Nombre de la tabla", window, cx);
        let header = div()
            .flex()
            .items_center()
            .gap(px(9.))
            .px(px(PAD))
            .pt(px(9.))
            .pb(px(6.))
            .child(div().size(px(8.)).flex_none().rounded_full().bg(c))
            .child(
                // As wide as the name, so the count sits right after it.
                div()
                    .w(px((label.chars().count().max(18) as f32 * 7.4 + 14.).min(440.)))
                    .min_w_0()
                    .ml(px(-4.))
                    .child(Input::new(&name).appearance(false).with_size(Size::XSmall).text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::ink())),
            )
            .child(div().flex_1())
            .child(div().flex_none().text_size(px(11.)).text_color(theme::ink_muted()).bg(theme::card_surface_2()).rounded(px(10.)).px(px(7.)).child(rows.len().to_string()));

        let mut names = div().flex().items_center().gap(px(GAP)).px(px(PAD)).pb(px(5.));
        for (i, col) in columns.iter().enumerate() {
            let input = self.plain_input(PlainKey::Column { block: block.to_owned(), column: col.id.clone() }, &col.name, "Columna", window, cx);
            let group = SharedString::from(format!("nb-col-{block}-{}", col.id));
            let menu = self.column_menu(block, columns, i, cx);
            let key = NbMenu::Column { block: block.to_owned(), column: col.id.clone() };
            names = names.child(
                Self::sized(columns, i).group(group.clone()).relative().flex().items_center().child(
                    div().flex_1().min_w_0().ml(px(-4.)).child(Input::new(&input).appearance(false).with_size(Size::XSmall).text_size(px(11.)).text_color(theme::ink_muted())),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("nb-colmenu-{block}-{}", col.id)))
                        .relative()
                        .size(px(16.))
                        .flex_none()
                        .rounded(px(4.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .when(menu.is_none(), |d| d.invisible().group_hover(group, |s| s.visible()))
                        .hover(|s| s.bg(theme::card_surface_2()))
                        .child(ui::icon(IconName::ChevronDown, 11., theme::ink_muted()))
                        .on_click(cx.listener(move |this, _, _, cx| this.toggle_menu(key.clone(), cx)))
                        .children(menu),
                ),
            );
        }
        let add_col = block.to_owned();
        names = names.child(
            div()
                .id(SharedString::from(format!("nb-addcol-{block}")))
                .size(px(TAIL_W))
                .flex_none()
                .rounded(px(5.))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .hover(|s| s.bg(theme::card_surface_2()))
                .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new("Agregar columna").build(window, cx))
                .child(ui::icon(IconName::Plus, 12., theme::ink_muted()))
                .on_click(cx.listener(move |this, _, _, cx| this.add_column(&add_col, cx))),
        );

        let mut body = div().w_full().min_w(px(min_width(columns))).flex().flex_col().child(names);
        let main = columns.iter().position(|c| c.kind == ColumnKind::Text);
        for r in rows {
            let mut line = div().flex().items_center().gap(px(GAP)).px(px(PAD));
            for (i, col) in columns.iter().enumerate() {
                let cell = self.render_cell(block, c, main == Some(i), &r.id, col, &r.cells[i], window, cx);
                line = line.child(Self::sized(columns, i).child(cell));
            }
            let ghost = r.cells.iter().map(|c| c.text.trim()).find(|t| !t.is_empty()).unwrap_or("Fila").chars().take(40).collect::<String>();
            let drag = RowDrag { block: block.to_owned(), row: r.id.clone(), label: ghost };
            let (to_block, before) = (block.to_owned(), r.id.clone());
            let (del_block, del_row) = (block.to_owned(), r.id.clone());
            let group = SharedString::from(format!("nb-rg-{block}-{}", r.id));
            line = line.child(
                div()
                    .id(SharedString::from(format!("nb-rowdel-{block}-{}", r.id)))
                    .size(px(TAIL_W))
                    .flex_none()
                    .rounded(px(5.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .invisible()
                    .group_hover(group.clone(), |s| s.visible())
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::card_line_2()))
                    .child(ui::icon(IconName::X, 11., theme::ink_muted()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let res = this.doc.delete_row(&del_block, &del_row);
                        this.apply_local(res, cx);
                    })),
            );
            body = body.child(
                div()
                    .id(SharedString::from(format!("nb-row-{block}-{}", r.id)))
                    .group(group.clone())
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
                            .group_hover(group, |s| s.visible())
                            .cursor_grab()
                            .child(ui::icon(IconName::GripVertical, 11., theme::ink_muted()))
                            .on_drag(drag, |d, _, _, cx| {
                                let l = d.label.clone();
                                cx.new(move |_| DragGhost(l))
                            }),
                    )
                    .child(line),
            );
        }
        let (add_block, drop_block) = (block.to_owned(), block.to_owned());
        let first = main.or(columns.iter().position(|c| c.kind != ColumnKind::Checkbox)).map(|i| columns[i].id.clone());
        div()
            .w_full()
            .rounded(px(12.))
            .border_1()
            .border_color(theme::card_border())
            .bg(theme::card_surface())
            .overflow_hidden()
            .child(header)
            // More columns than fit scroll sideways inside the card.
            .child(div().id(SharedString::from(format!("nb-hscroll-{block}"))).w_full().overflow_x_scroll().child(body))
            .child(
                div()
                    .id(SharedString::from(format!("nb-addrow-{block}")))
                    .px(px(PAD))
                    .py(px(8.))
                    .border_t_1()
                    .border_color(theme::card_line())
                    .text_size(px(12.))
                    .text_color(theme::ink_muted())
                    .cursor_pointer()
                    .hover(|s| s.text_color(theme::ink()))
                    .drag_over::<RowDrag>(|s, _, _, _| s.border_t_2().border_color(theme::card_violet()))
                    .on_drop(cx.listener(move |this, d: &RowDrag, _, cx| this.drop_row(d, &drop_block, None, cx)))
                    .child("+ Agregar fila")
                    .on_click(cx.listener(move |this, _, _, cx| this.add_row(&add_block, first.as_deref(), cx))),
            )
            .into_any_element()
    }
}
