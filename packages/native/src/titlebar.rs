//! Titlebar: sidebar toggle, project switcher, session path, search, layout buttons.

use gpui_kit::assets::IconName;
use gpui_kit::*;
use gpui_kit::prelude::FluentBuilder as _;
use crate::format::short_cwd;
use crate::ui::{icon, icon_button, kbd};

use crate::app::CodibyApp;
use crate::theme;

impl CodibyApp {
    // ── Titlebar ───────────────────────────────────────────────────────────

    pub(crate) fn render_titlebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let session = self.active_session();
        let pal = self.active_space_palette();
        let active_space = self.active_space_section();
        let space_label = active_space.map(|s| s.name.clone()).unwrap_or_else(|| "Inbox".into());
        let sep = || div().text_size(px(13.)).text_color(theme::zinc_700()).px(px(2.)).child("/");
        div()
            .id("titlebar")
            .h(px(38.))
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .pr(px(8.))
            .bg(pal.shell_bg)
            .on_mouse_down(MouseButton::Left, |ev, window, _| {
                if ev.click_count == 2 {
                    window.titlebar_double_click();
                } else {
                    window.start_window_move();
                }
            })
            .child(
                div()
                    .flex_1()
                    .flex_basis(px(0.))
                    .min_w_0()
                    .flex()
                    .items_center()
                    .pl(px(80.))
                    .gap(px(4.))
                    .child(
                        icon_button("toggle-sidebar", IconName::PanelLeft, false)
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx))),
                    )
                    .child(sep())
                    .child(
                        div()
                            .id("project-switcher")
                            .h(px(28.))
                            .pl(px(4.))
                            .pr(px(6.))
                            .rounded(px(7.))
                            .flex()
                            .items_center()
                            .gap(px(7.))
                            .when(self.spaces.switcher_open, |d| d.bg(pal.row_active))
                            .hover(move |s| s.bg(pal.row_hover))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.spaces.switcher_open = !this.spaces.switcher_open;
                                this.spaces.tint_popover = false;
                                cx.notify();
                            }))
                            .child(if let Some(sec) = active_space {
                                div()
                                    .size(px(20.))
                                    .rounded(px(5.))
                                    .bg(pal.accent_soft)
                                    .border_1()
                                    .border_color(pal.accent_border)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .font_family(theme::FONT_MONO)
                                    .text_size(px(10.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.accent)
                                    .child(crate::spaces::space_initial(&sec.name))
                                    .into_any_element()
                            } else {
                                div()
                                    .size(px(20.))
                                    .rounded(px(5.))
                                    .bg(pal.tile_bg)
                                    .border_1()
                                    .border_color(pal.shell_border)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icon(IconName::Inbox, 12., theme::zinc_300()))
                                    .into_any_element()
                            })
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::zinc_100())
                                    .child(space_label),
                            )
                            .child(icon(IconName::ChevronsUpDown, 12., theme::zinc_500())),
                    )
                    .when_some(session, |d, s| {
                        d.child(sep())
                            .child(
                                div()
                                    .h(px(28.))
                                    .px(px(8.))
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .rounded(px(6.))
                                    .child(icon(IconName::GitBranch, 13., theme::zinc_500()))
                                    .child(
                                        div()
                                            .font_family(theme::FONT_MONO)
                                            .text_size(px(12.))
                                            .text_color(theme::zinc_300())
                                            .truncate()
                                            .child(short_cwd(&s.cwd)),
                                    ),
                            )
                            .child(sep())
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::zinc_200())
                                    .child(s.name.clone()),
                            )
                    }),
            )
            .when(self.layout.sidebar_collapsed, |d| {
                d.child(
                    div()
                        .id("search")
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.toggle_palette(window, cx);
                            cx.notify();
                        }))
                        .h(px(28.))
                        .w(px(320.))
                        .flex_none()
                        .pl(px(10.))
                        .pr(px(6.))
                        .rounded(px(7.))
                        .bg(pal.tile_bg)
                        .border_1()
                        .border_color(pal.shell_border)
                        .hover(move |s| s.bg(pal.tile_hover))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .cursor_pointer()
                        .child(icon(IconName::Search, 14., theme::zinc_500()))
                        .child(div().flex_1().text_size(px(12.5)).text_color(theme::zinc_500()).child("Jump or run…"))
                        .child(kbd(&crate::overlays::settings::chord_label("mod+k"))),
                )
            })
            .child(
                div()
                    .flex_1()
                    .flex_basis(px(0.))
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(2.))
                    .child(icon_button("history", IconName::RotateCcwClock, false))
                    .child(icon_button("running", IconName::LoaderCircle, false))
                    .child(div().w(px(1.)).h(px(16.)).mx(px(6.)).bg(theme::border()))
                    .child(
                        icon_button("theme", if theme::is_light() { IconName::Moon } else { IconName::Sun }, false)
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_theme(cx))),
                    )
                    .child(icon_button("terminal", IconName::Terminal, false).on_click(cx.listener(|this, _, window, cx| this.spawn_terminal(window, cx))))
                    .child(div().w(px(1.)).h(px(16.)).mx(px(6.)).bg(theme::border()))
                    .child(icon_button("layout-tabs", IconName::PanelsTopLeft, true))
                    .child(icon_button("layout-grid", IconName::LayoutGrid, false))
                    .child(
                        icon_button("right-panel", IconName::PanelRight, !self.right.collapsed && self.nav == crate::model::NavView::Sessions)
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_right_panel(cx))),
                    ),
            )
    }
}
