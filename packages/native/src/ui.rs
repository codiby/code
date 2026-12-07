//! Small building blocks shared by every view: icons and the "nav chip" row
//! the sidebar is made of. Sizes are the ones Tailwind computes in the web UI.

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::*;
use gpui_kit::prelude::FluentBuilder as _;

use crate::theme;

pub fn icon(name: IconName, size: f32, color: impl Into<Hsla>) -> Icon {
    Icon::new(name).size(px(size)).text_color(color)
}

/// `.nav-chip`: h-30, px-8, gap-10, rounded-7, 13px label.
pub fn nav_chip(
    id: impl Into<ElementId>,
    glyph: IconName,
    label: impl Into<SharedString>,
    active: bool,
) -> Stateful<Div> {
    let fg = if active { theme::zinc_100() } else { theme::zinc_400() };
    div()
        .id(id)
        .w_full()
        .h(px(30.))
        .px(px(8.))
        .flex()
        .items_center()
        .gap(px(10.))
        .rounded(px(7.))
        .text_size(px(13.))
        .text_color(fg)
        .when(active, |d| d.bg(theme::surface_light()))
        .hover(|s| s.bg(theme::surface_light()).text_color(theme::zinc_100()))
        .cursor_pointer()
        .child(icon(glyph, 15., if active { theme::zinc_300() } else { theme::zinc_500() }))
        .child(div().flex_1().min_w_0().truncate().child(label.into()))
}

/// `.nav-count`: the counter on the right of a chip (`99+` on Inbox).
pub fn pill_badge(text: impl Into<SharedString>) -> Div {
    div()
        .flex_none()
        .min_w(px(18.))
        .h(px(17.))
        .px(px(5.))
        .rounded(px(9.))
        .bg(theme::ib_k_session())
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(gpui_kit::white())
        .flex()
        .items_center()
        .justify_center()
        .child(text.into())
}

/// Icon-only titlebar button, 28×28, rounded-6.
pub fn icon_button(id: impl Into<ElementId>, glyph: IconName, active: bool) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(28.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .when(active, |d| d.bg(theme::surface_lighter()))
        .hover(|s| s.bg(theme::surface_light()))
        .cursor_pointer()
        .child(icon(glyph, 15., if active { theme::zinc_200() } else { theme::zinc_400() }))
}

pub fn kbd(text: impl Into<SharedString>) -> Div {
    div()
        .h(px(16.))
        .px(px(4.))
        .rounded(px(4.))
        .border_1()
        .border_color(theme::border_light())
        .text_size(px(9.5))
        .text_color(theme::zinc_400())
        .flex()
        .items_center()
        .child(text.into())
}

/// Radius of the session view's cards.
pub const CARD_RADIUS: f32 = 11.;
/// Gap between two cards.
pub const CARD_GAP: f32 = 4.;
/// Gap between a card and the window edge.
pub const CARD_EDGE: f32 = 8.;
/// Height of the chat header and of every card's tab bar.
pub const CARD_BAR_H: f32 = 46.;

/// One card of the session view: rounded, a fine border, a soft shadow and
/// its own clip. `bg` is `theme::card_bg()` for panels, `chat_card_bg()` for the chat.
pub fn card(bg: Rgba) -> Div {
    div()
        .rounded(px(CARD_RADIUS))
        .overflow_hidden()
        .bg(bg)
        .border_1()
        .border_color(theme::card_border())
        .shadow(vec![BoxShadow {
            color: hsla(0., 0., 0., if theme::is_light() { 0.10 } else { 0.38 }),
            offset: point(px(0.), px(4.)),
            blur_radius: px(14.),
            spread_radius: px(-4.),
            inset: false,
        }])
        .flex()
        .flex_col()
}

/// The pill tab of a card's tab bar (radius 8): the active one a shade lighter
/// with a fine border; the others bare with a faint hover.
pub fn pill_tab(id: impl Into<ElementId>, active: bool) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(28.))
        .px(px(10.))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(7.))
        .rounded(px(8.))
        .border_1()
        .text_size(px(12.))
        .cursor_pointer()
        .map(|d| {
            if active {
                d.bg(theme::card_surface_2()).border_color(theme::card_line_2()).text_color(theme::ink())
            } else {
                d.border_color(transparent_black())
                    .text_color(theme::ink_muted())
                    .hover(|s| s.bg(theme::card_surface()).text_color(theme::ink_2()))
            }
        })
}

/// A square icon button of a card's bar.
pub fn bar_icon_button(id: impl Into<ElementId>, glyph: IconName, enabled: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .size(px(26.))
        .rounded(px(7.))
        .flex()
        .items_center()
        .justify_center()
        .when(enabled, |d| d.cursor_pointer().hover(|s| s.bg(theme::card_surface_2())))
        .child(icon(glyph, 14., if enabled { theme::ink_2() } else { theme::card_line_2() }))
}

/// The chat header's buttons: fine border, radius 7, icon + label; active is
/// a dark brown fill with amber border and text.
pub fn header_button(id: impl Into<ElementId>, glyph: IconName, label: &'static str, active: bool) -> Stateful<Div> {
    let fg = if active { theme::amber_hi() } else { theme::ink_2() };
    div()
        .id(id)
        .h(px(28.))
        .px(px(9.))
        .flex_none()
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded(px(7.))
        .border_1()
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .text_color(fg)
        .map(|d| {
            if active {
                d.bg(theme::amber_fill()).border_color(theme::amber_edge())
            } else {
                d.border_color(theme::card_line()).hover(|s| s.bg(theme::card_surface()))
            }
        })
        .child(icon(glyph, 13.5, if active { theme::amber() } else { theme::ink_muted() }))
        .child(label)
}
