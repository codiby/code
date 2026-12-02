//! Composer (`ChatComposer.tsx`): input, provider/model/effort/mode selects, send/stop.

use gpui_kit::assets::IconName;
use gpui_kit::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::component::input::Textarea;
use crate::format::capitalize;
use crate::ui::icon;

use crate::app::CodibyApp;
use crate::theme;

impl CodibyApp {
    pub(crate) fn render_composer(&self, in_session: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let target = self.composer_target();
        let session = target.as_ref().and_then(|id| self.sessions.iter().find(|s| &s.id == id));
        let streaming = target.as_ref().and_then(|id| self.chats.get(id)).is_some_and(|c| c.streaming);
        let select = |id: &'static str, label: String, danger: bool| {
            div()
                .id(id)
                .h(px(28.))
                .pl(px(10.))
                .pr(px(8.))
                .rounded(px(9.))
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if danger { theme::rose_300() } else { theme::zinc_400() })
                .when(danger, |d| d.bg(theme::red_500_10()))
                .hover(|s| s.bg(theme::surface_lighter()))
                .cursor_pointer()
                .child(label)
                .child(icon(IconName::ChevronDown, 12., if danger { theme::rose_300() } else { theme::zinc_500() }))
        };
        let model_label = match session.and_then(|s| s.model.clone()).filter(|m| !m.is_empty()) {
            Some(m) => self.model_label(&m),
            None => {
                let provider = session.map(|s| s.provider.as_str()).filter(|p| !p.is_empty()).unwrap_or("claude");
                let id = self
                    .default_models
                    .get(provider)
                    .cloned()
                    .or_else(|| session.and_then(|s| s.provider_default_model.clone()));
                match id {
                    Some(id) => format!("Default ({})", self.model_label(&id)),
                    None => "Default".into(),
                }
            }
        };
        let effort = session.and_then(|s| s.effort.clone()).filter(|e| !e.is_empty()).map(|e| capitalize(&e)).unwrap_or_else(|| "Effort".into());
        let mode = session.map(|s| s.permission_mode.as_str()).unwrap_or("bypassPermissions");
        let (mode_label, danger) = match mode {
            "acceptEdits" => ("Accept Edits", false),
            "plan" => ("Plan", false),
            "default" => ("Ask", false),
            _ => ("Bypass All", true),
        };
        let send_active = streaming || !self.composer.read(cx).value().trim().is_empty();
        div()
            .w_full()
            .rounded(px(18.))
            .bg(theme::composer_frame())
            .shadow(vec![
                BoxShadow { color: hsla(0., 0., 1., 0.12), offset: point(px(0.), px(1.)), blur_radius: px(0.), spread_radius: px(0.), inset: true },
                BoxShadow { color: hsla(0., 0., 0., 0.28), offset: point(px(0.), px(8.)), blur_radius: px(22.), spread_radius: px(0.), inset: false },
                BoxShadow { color: hsla(0., 0., 1., 0.06), offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(1.), inset: false },
            ])
            .child(
                div().pt(px(14.)).px(px(16.)).child(
                    Textarea::new(&self.composer)
                        .appearance(false)
                        .text_size(px(14.))
                        .text_color(theme::zinc_200()),
                ),
            )
            .child(
                div()
                    .px(px(8.))
                    .pb(px(8.))
                    .pt(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        div()
                            .size(px(28.))
                            .rounded_full()
                            .border_1()
                            .border_color(theme::border_light())
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(IconName::Plus, 14., theme::zinc_400())),
                    )
                    .when(in_session, |d| {
                        d.child(
                            div()
                                .h(px(28.))
                                .px(px(8.))
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .text_size(px(12.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::zinc_400())
                                .child(div().size(px(10.)).rounded(px(3.)).bg(rgb(0xd97757)))
                                .child(capitalize(session.map(|s| s.provider.as_str()).unwrap_or("claude")))
                                .child(icon(IconName::ChevronDown, 12., theme::zinc_500())),
                        )
                    })
                    .child(select("model", model_label, false))
                    .child(select("effort", effort, false))
                    .child(select("mode", mode_label.into(), danger))
                    .child(div().flex_1())
                    .child(icon(IconName::Mic, 15., theme::zinc_500()))
                    .child(
                        div()
                            .id("send")
                            .ml(px(8.))
                            .size(px(30.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(if send_active { rgb(0x6d4ee0) } else { theme::surface_light() })
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if streaming {
                                    if let Some(id) = this.composer_target() {
                                        this.client.interrupt(&id);
                                    }
                                } else {
                                    this.submit(window, cx);
                                }
                            }))
                            .child(if streaming {
                                div().size(px(10.)).rounded(px(2.)).bg(gpui_kit::white()).into_any_element()
                            } else {
                                icon(IconName::Send, 14., if send_active { gpui_kit::white().into() } else { Hsla::from(theme::zinc_600()) })
                                    .into_any_element()
                            }),
                    ),
            )
    }
}
