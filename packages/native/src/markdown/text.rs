//! `RichText`: one run of styled prose that takes part in the window's text
//! selection (like gpui-base's `SelectableText`), and on top of it paints the
//! rounded backgrounds of inline code and makes link ranges clickable.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::base::{TextSelectionHandle, TextSelectionRegistration, TextSelectionRun};
use gpui_kit::*;

pub type LinkHandler = Rc<dyn Fn(&str, &mut Window, &mut App)>;

/// The pieces a run is made of, built by [`RunBuilder`].
#[derive(Default, Clone)]
pub struct Runs {
    pub text: String,
    pub highlights: Vec<(Range<usize>, HighlightStyle)>,
    pub fonts: Vec<(Range<usize>, SharedString)>,
    /// Inline-code pills and chips: range and look.
    pub pills: Vec<(Range<usize>, Pill)>,
    pub links: Vec<(Range<usize>, String)>,
}

/// Appends text segment by segment, each with its whole style, so the
/// highlights come out ordered and disjoint.
#[derive(Default)]
pub struct RunBuilder {
    pub runs: Runs,
}

/// A rounded box painted under a range: inline code, session and file chips.
#[derive(Clone, Copy, PartialEq, Default)]
pub struct Pill {
    pub fill: Hsla,
    pub border: Option<(Hsla, BorderStyle)>,
}

impl From<Rgba> for Pill {
    fn from(fill: Rgba) -> Self {
        Hsla::from(fill).into()
    }
}

impl From<Hsla> for Pill {
    fn from(fill: Hsla) -> Self {
        Self { fill, border: None }
    }
}

#[derive(Clone, Default)]
pub struct SegStyle {
    pub color: Option<Hsla>,
    pub weight: Option<FontWeight>,
    pub italic: bool,
    pub strike: bool,
    pub background: Option<Hsla>,
    pub font: Option<SharedString>,
    pub pill: Option<Pill>,
    pub link: Option<String>,
}

impl RunBuilder {
    pub fn push(&mut self, text: &str, s: &SegStyle) {
        if text.is_empty() {
            return;
        }
        let start = self.runs.text.len();
        self.runs.text.push_str(text);
        let r = start..self.runs.text.len();
        let hl = HighlightStyle {
            color: s.color,
            font_weight: s.weight,
            font_style: s.italic.then_some(FontStyle::Italic),
            background_color: s.background,
            strikethrough: s.strike.then(|| StrikethroughStyle { thickness: px(1.), color: s.color }),
            ..Default::default()
        };
        if hl != HighlightStyle::default() {
            self.runs.highlights.push((r.clone(), hl));
        }
        if let Some(f) = &s.font {
            push_merged(&mut self.runs.fonts, r.clone(), f.clone());
        }
        if let Some(p) = s.pill {
            push_merged(&mut self.runs.pills, r.clone(), p);
        }
        if let Some(l) = &s.link {
            push_merged(&mut self.runs.links, r, l.clone());
        }
    }

    pub fn finish(self) -> Runs {
        self.runs
    }
}

fn push_merged<T: PartialEq>(v: &mut Vec<(Range<usize>, T)>, r: Range<usize>, t: T) {
    if let Some((last, lt)) = v.last_mut() {
        if last.end == r.start && *lt == t {
            last.end = r.end;
            return;
        }
    }
    v.push((r, t));
}

pub struct RichText {
    id: ElementId,
    runs: Runs,
    on_link: Option<LinkHandler>,
    order: u64,
    /// The message this run belongs to and its reading-order base
    /// (`selection::with_owner`), when it is part of a thread.
    owner: Option<(SharedString, u64)>,
    styled: Option<StyledText>,
}

impl RichText {
    pub fn new(id: impl Into<ElementId>, runs: Runs) -> Self {
        let owner = crate::selection::current_owner();
        let order = owner.as_ref().map_or(0, |o| o.1);
        Self { id: id.into(), runs, on_link: None, order, owner, styled: None }
    }

    pub fn on_link(mut self, f: Option<LinkHandler>) -> Self {
        self.on_link = f;
        self
    }

    /// Reading order among the runs of one message.
    pub fn order(mut self, n: u64) -> Self {
        self.order = self.owner.as_ref().map_or(0, |o| o.1) + n;
        self
    }
}

pub struct State {
    handle: TextSelectionHandle,
    _refresh: Subscription,
    hovered: Cell<Option<usize>>,
    pressed: Cell<Option<(usize, Point<Pixels>)>>,
}

fn link_at(links: &[(Range<usize>, String)], layout: &TextLayout, pos: Point<Pixels>) -> Option<usize> {
    let ix = layout.index_for_position(pos).ok()?;
    links.iter().position(|(r, _)| r.contains(&ix))
}

impl Element for RichText {
    type RequestLayoutState = Rc<State>;
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let text: SharedString = self.runs.text.clone().into();
        let state = window.with_element_state(global_id.expect("RichText has an id"), |s: Option<Rc<State>>, window| {
            let s = s.unwrap_or_else(|| {
                let handle = TextSelectionHandle::new(text.clone(), cx);
                let refresh = handle.refresh_window_on_change(window, cx);
                Rc::new(State { handle, _refresh: refresh, hovered: Cell::new(None), pressed: Cell::new(None) })
            });
            (s.clone(), s)
        });
        let mut highlights = self.runs.highlights.clone();
        if let Some(r) = state.hovered.get().and_then(|i| self.runs.links.get(i)).map(|l| l.0.clone()) {
            for (hr, hl) in &mut highlights {
                if hr.start >= r.start && hr.end <= r.end {
                    hl.underline = Some(UnderlineStyle { thickness: px(1.), color: hl.color, wavy: false });
                }
            }
        }
        let mut styled = StyledText::new(text).with_highlights(highlights);
        if !self.runs.fonts.is_empty() {
            styled = styled.with_font_family_overrides(self.runs.fonts.clone());
        }
        let (id, ()) = styled.request_layout(global_id, inspector_id, window, cx);
        self.styled = Some(styled);
        (id, state)
    }

    fn prepaint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Hitbox {
        let styled = self.styled.as_mut().unwrap();
        styled.prepaint(global_id, inspector_id, bounds, &mut (), window, cx);
        if let Some((owner, _)) = &self.owner {
            crate::selection::prepaint_run(owner, self.order, &self.runs.text);
        }
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let reg = TextSelectionRegistration::new(hitbox.clone(), bounds)
            .with_document_order(self.order)
            .with_text_bounds(vec![bounds])
            .with_rendered_element(&state.handle, window, cx);
        state.handle.register(reg, window, cx);
        hitbox
    }

    fn paint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        state: &mut Self::RequestLayoutState,
        hitbox: &mut Hitbox,
        window: &mut Window,
        cx: &mut App,
    ) {
        let styled = self.styled.as_mut().unwrap();
        let layout = styled.layout().clone();
        let text: SharedString = self.runs.text.clone().into();

        // Inline-code pills, under everything else.
        let line_h = layout.line_height();
        let font_size = window.text_style().font_size.to_pixels(window.rem_size());
        for (r, pill) in &self.runs.pills {
            for (x0, x1, y) in line_spans(&layout, &self.runs.text, r.clone(), font_size) {
                let h = (font_size + px(5.)).min(line_h);
                let top = y + (line_h - h) / 2.;
                let b = Bounds::from_corners(point(x0 - px(3.), top), point(x1 + px(3.), top + h));
                let (border, style) = pill.border.unwrap_or((transparent_black(), BorderStyle::Solid));
                let width = if pill.border.is_some() { px(1.) } else { px(0.) };
                window.paint_quad(quad(b, px(4.), pill.fill, width, border, style));
            }
        }

        let projection = state
            .handle
            .update_runs(&[TextSelectionRun::new(text, layout.clone(), bounds).with_document_order(self.order)], cx);
        let selected = projection.ranges().iter().flatten().cloned().next();
        if let Some((owner, _)) = &self.owner {
            let marks = crate::selection::paint_run(state.handle.entity_id(), owner, self.order, &self.runs.text, &layout, selected.clone());
            paint_marks(&layout, &self.runs.text, &marks, font_size, window, cx);
        }
        let color = gpui_kit::base::Theme::global(cx).tokens.colors.selection;
        for range in projection.ranges().iter().flatten().cloned() {
            paint_selection(&layout, range, color, window);
        }
        styled.paint(global_id, inspector_id, bounds, &mut (), &mut (), window, cx);

        if self.runs.links.is_empty() {
            return;
        }
        let links = Rc::new(self.runs.links.clone());
        if hitbox.is_hovered(window) && link_at(&links, &layout, window.mouse_position()).is_some() {
            window.set_cursor_style(CursorStyle::PointingHand, hitbox);
        }
        {
            let (links, layout, hitbox, state) = (links.clone(), layout.clone(), hitbox.clone(), state.clone());
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, _| {
                if phase != DispatchPhase::Bubble {
                    return;
                }
                let now = if hitbox.is_hovered(window) { link_at(&links, &layout, e.position) } else { None };
                if now != state.hovered.get() {
                    state.hovered.set(now);
                    window.refresh();
                }
            });
        }
        {
            let (links, layout, hitbox, state) = (links.clone(), layout.clone(), hitbox.clone(), state.clone());
            window.on_mouse_event(move |e: &MouseDownEvent, phase, window, _| {
                if phase == DispatchPhase::Bubble && e.button == MouseButton::Left && hitbox.is_hovered(window) {
                    state.pressed.set(link_at(&links, &layout, e.position).map(|i| (i, e.position)));
                }
            });
        }
        let on_link = self.on_link.clone();
        let state = state.clone();
        window.on_mouse_event(move |e: &MouseUpEvent, phase, window, cx| {
            if phase != DispatchPhase::Bubble || e.button != MouseButton::Left {
                return;
            }
            let Some((i, at)) = state.pressed.take() else { return };
            let moved = (e.position.x - at.x).abs() + (e.position.y - at.y).abs();
            if moved < px(4.) && link_at(&links, &layout, e.position) == Some(i) {
                let url = links[i].1.clone();
                match &on_link {
                    Some(f) => f(&url, window, cx),
                    None => cx.open_url(&url),
                }
            }
        });
    }
}

/// Horizontal extents of `range` per visual line: `(x0, x1, line_top)`.
fn line_spans(layout: &TextLayout, text: &str, range: Range<usize>, font_size: Pixels) -> Vec<(Pixels, Pixels, Pixels)> {
    let mut out: Vec<(Pixels, Pixels, Pixels)> = Vec::new();
    let mut idx: Vec<usize> = text[range.clone()].char_indices().map(|(i, _)| range.start + i).collect();
    idx.push(range.end);
    let pos: Vec<Option<Point<Pixels>>> = idx.iter().map(|i| layout.position_for_index(*i)).collect();
    // Mono advance, for the last glyph before a wrap.
    let advance = pos
        .windows(2)
        .find_map(|w| match (w[0], w[1]) {
            (Some(a), Some(b)) if a.y == b.y && b.x > a.x => Some(b.x - a.x),
            _ => None,
        })
        .unwrap_or(font_size * 0.6);
    for k in 0..idx.len().saturating_sub(1) {
        let Some(a) = pos[k] else { continue };
        if text[idx[k]..idx[k + 1]].starts_with('\n') {
            continue;
        }
        let end_x = match pos[k + 1] {
            Some(b) if b.y == a.y => b.x,
            _ => a.x + advance,
        };
        match out.last_mut() {
            Some(last) if last.2 == a.y => last.1 = end_x.max(last.1),
            _ => out.push((a.x, end_x, a.y)),
        }
    }
    out
}

/// Pending quotes over the text (`::highlight(codiby-reply)` in
/// global.css): a violet wash and underline, brighter for the hot one, and
/// a numbered badge at the end of each when several are pending.
fn paint_marks(layout: &TextLayout, text: &str, marks: &[crate::selection::RunMark], font_size: Pixels, window: &mut Window, cx: &mut App) {
    let line_h = layout.line_height();
    let violet = crate::theme::rgb(0xa78bfa);
    for m in marks {
        let (wash, line) = if m.hot { (0.38, 1.) } else { (0.18, 0.9) };
        let spans = line_spans(layout, text, m.range.clone(), font_size);
        for (x0, x1, y) in &spans {
            window.paint_quad(gpui_kit::fill(Bounds::from_corners(point(*x0, *y), point(*x1, *y + line_h)), crate::theme::alpha(violet, wash)));
            let base = *y + (line_h + font_size) / 2. + px(1.);
            window.paint_quad(gpui_kit::fill(Bounds::from_corners(point(*x0, base), point(*x1, base + px(1.5))), crate::theme::alpha(violet, line)));
        }
        let (Some(n), Some((_, x1, y))) = (m.badge, spans.last()) else { continue };
        let label: SharedString = n.to_string().into();
        let run = TextRun {
            len: label.len(),
            font: Font { weight: FontWeight::BOLD, ..font(crate::theme::FONT_SANS) },
            color: gpui_kit::white(),
            background_color: None,
            underline: None,
            strikethrough: None,
        };
        let shaped = window.text_system().shape_line(label, px(9.5), &[run], None);
        let w = (shaped.width + px(8.)).max(px(15.));
        let b = Bounds::new(point(*x1 + px(2.), *y - px(7.) + (line_h - font_size) / 2.), size(w, px(15.)));
        let fill = if m.hot { crate::theme::rgb(0x8b5cf6) } else { crate::theme::rgb(0x7c3aed) };
        if m.hot {
            window.paint_quad(quad(b.dilate(px(2.)), px(10.), crate::theme::alpha(crate::theme::rgb(0xc4b5fd), 0.6), px(0.), transparent_black(), BorderStyle::Solid));
        }
        window.paint_quad(quad(b, px(7.5), fill, px(0.), transparent_black(), BorderStyle::Solid));
        let origin = point(b.left() + (w - shaped.width) / 2., b.top());
        let _ = shaped.paint(origin, px(15.), TextAlign::Left, None, window, cx);
    }
}

fn paint_selection(layout: &TextLayout, range: Range<usize>, color: Hsla, window: &mut Window) {
    let (Some(start), Some(end)) = (layout.position_for_index(range.start), layout.position_for_index(range.end)) else {
        return;
    };
    let lh = layout.line_height();
    let b = layout.bounds();
    let quads = if start.y == end.y {
        vec![Bounds::from_corners(start, point(end.x, end.y + lh))]
    } else {
        let mut q = vec![Bounds::from_corners(start, point(b.right(), start.y + lh))];
        if end.y > start.y + lh {
            q.push(Bounds::from_corners(point(b.left(), start.y + lh), point(b.right(), end.y)));
        }
        q.push(Bounds::from_corners(point(b.left(), end.y), point(end.x, end.y + lh)));
        q
    };
    for q in quads {
        window.paint_quad(gpui_kit::fill(q, color));
    }
}
