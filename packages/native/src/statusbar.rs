//! Statusbar: branch, cwd, connection, permission mode.

use gpui_kit::assets::IconName;
use gpui_kit::*;
use gpui_kit::prelude::FluentBuilder as _;
use crate::format::{home_relative, short_cwd};
use crate::ui::icon;

use crate::app::CodibyApp;
use crate::theme;

impl CodibyApp {
    pub(crate) fn render_statusbar(&self) -> impl IntoElement {
        let session = self.active_session();
        div()
            .h(px(22.))
            .w_full()
            .flex_none()
            .px(px(12.))
            .flex()
            .items_center()
            .justify_between()
            .bg(theme::base())
            .border_t_1()
            .border_color(theme::border())
            .text_size(px(11.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .when_some(session, |d, s| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .text_color(theme::zinc_400())
                                .child(icon(IconName::GitBranch, 11., theme::zinc_500()))
                                .child(short_cwd(&s.cwd)),
                        )
                        .child(div().font_family(theme::FONT_MONO).text_color(theme::zinc_600()).child(home_relative(&s.cwd)))
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .text_color(theme::zinc_500())
                            .child(div().size(px(6.)).rounded_full().bg(if self.connected { theme::dot_run() } else { theme::zinc_600() }))
                            .child(if self.connected { "connected" } else { "disconnected" }),
                    )
                    .when_some(session.filter(|s| s.permission_mode == "bypassPermissions"), |d, _| {
                        d.child(
                            div()
                                .px(px(4.))
                                .rounded(px(4.))
                                .bg(theme::amber_300_10())
                                .text_color(theme::amber_300())
                                .child("bypassPermissions"),
                        )
                    }),
            )
    }
}
