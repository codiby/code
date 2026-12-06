//! Statusbar: branch, cwd, connection, permission mode.

use gpui_kit::assets::IconName;
use gpui_kit::*;
use gpui_kit::prelude::FluentBuilder as _;
use crate::ui::icon;

use crate::app::CodibyApp;
use crate::theme;

impl CodibyApp {
    pub(crate) fn render_statusbar(&self) -> impl IntoElement {
        let session = self.active_session();
        let branch = session.and_then(|s| self.git_branches.get(&s.cwd).cloned().flatten());
        let pal = self.active_space_palette();
        div()
            .h(px(22.))
            .w_full()
            .flex_none()
            .px(px(12.))
            .flex()
            .items_center()
            .justify_between()
            .bg(pal.shell_bg)
            .border_t_1()
            .border_color(pal.divider)
            .text_size(px(11.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .when_some(branch, |d, b| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .text_color(theme::zinc_500())
                                .child(icon(IconName::GitBranch, 12., theme::zinc_500()))
                                .child(b),
                        )
                    })
                    .when_some(session.filter(|s| !s.cwd.is_empty()), |d, s| {
                        // Last three segments, as the web status bar shows the explorer root.
                        let parts: Vec<&str> = s.cwd.split('/').filter(|p| !p.is_empty()).collect();
                        let tail = parts[parts.len().saturating_sub(3)..].join("/");
                        d.child(div().max_w(px(300.)).truncate().font_family(theme::FONT_MONO).text_color(theme::zinc_600()).child(tail))
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .children(self.render_remote_status())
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
