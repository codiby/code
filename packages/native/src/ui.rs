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
