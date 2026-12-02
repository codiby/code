//! Chat thread (`ChatThread.tsx` / `MessageBubble.tsx`).

use gpui_kit::assets::IconName;
use gpui_kit::*;
use gpui_kit::component::text::{TextView, TextViewStyle};
use serde_json::Value;
use crate::api::ChatMessage;
use crate::ui::icon;

use crate::app::CodibyApp;
use crate::theme;

impl CodibyApp {
    pub(crate) fn render_chat(&self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let chat = self.chats.get(id);
        let mut thread = div().w_full().max_w(px(864.)).mx_auto().px(px(16.)).py(px(16.)).flex().flex_col().gap(px(4.));
        match chat {
            Some(c) if c.loaded => {
                for m in c.messages.iter().filter(|m| m.parent_tool_use_id.is_none()) {
                    if let Some(el) = render_message(m, window) {
                        thread = thread.child(el);
                    }
                }
                if let Some(req) = &c.perm_request {
                    thread = thread.child(self.render_permission(id, req, cx));
                }
                if !c.partial_thinking.is_empty() {
                    thread = thread.child(thought_row(&c.partial_thinking));
                }
                if !c.partial_text.is_empty() {
                    thread = thread.child(assistant_text("partial", &c.partial_text));
                } else if c.streaming && c.perm_request.is_none() {
                    thread = thread.child(
                        div().py(px(6.)).text_size(px(12.)).text_color(theme::zinc_500()).child("Working…"),
                    );
                }
            }
            _ => {
                thread = thread.child(div().py(px(40.)).flex().justify_center().text_size(px(12.)).text_color(theme::zinc_600()).child("Loading…"));
            }
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(32.))
                    .flex_none()
                    .border_b_1()
                    .border_color(theme::border())
                    .flex()
                    .items_center()
                    .justify_end()
                    .px(px(8.))
                    .gap(px(2.))
                    .child(panel_tab(IconName::LayoutGrid, "Resources"))
                    .child(panel_tab(IconName::Bot, "Agents")),
            )
            .child(
                div()
                    .id("chat-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.chat_scroll)
                    .child(thread),
            )
            .child(div().flex_none().w_full().max_w(px(896.)).mx_auto().px(px(0.)).pb(px(12.)).child(self.render_composer(true, cx)))
    }
}

pub(crate) fn panel_tab(glyph: IconName, label: &'static str) -> impl IntoElement {
    div()
        .h(px(22.))
        .pl(px(6.))
        .pr(px(8.))
        .rounded(px(6.))
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme::zinc_400())
        .hover(|s| s.bg(theme::surface_light()))
        .child(icon(glyph, 12., theme::zinc_400()))
        .child(label)
}

pub(crate) fn render_message(m: &ChatMessage, _window: &mut Window) -> Option<AnyElement> {
    if m.is_tool_result {
        return None;
    }
    let text = m.text();
    Some(match m.role.as_str() {
        "user" => div()
            .w_full()
            .flex()
            .justify_end()
            .py(px(6.))
            .child(
                div()
                    .max_w(relative(0.75))
                    .px(px(14.))
                    .py(px(8.))
                    .rounded(px(16.))
                    .rounded_br(px(4.))
                    .bg(theme::user_bubble())
                    .text_size(px(13.))
                    .line_height(relative(1.625))
                    .text_color(theme::zinc_300())
                    .child(text),
            )
            .into_any_element(),
        "system" => div()
            .w_full()
            .py(px(4.))
            .flex()
            .justify_center()
            .text_size(px(11.))
            .text_color(theme::zinc_500())
            .child(text)
            .into_any_element(),
        _ if m.is_thinking => thought_row(&text).into_any_element(),
        _ if m.tool_name.is_some() => tool_row(m).into_any_element(),
        _ => assistant_text(m.id.clone(), &text).into_any_element(),
    })
}

pub(crate) fn assistant_text(id: impl Into<SharedString>, text: &str) -> impl IntoElement {
    let id: SharedString = id.into();
    div()
        .w_full()
        .py(px(4.))
        .pr(px(32.))
        .text_size(px(13.))
        .line_height(relative(1.625))
        .text_color(theme::zinc_300())
        .child(
            TextView::markdown(ElementId::Name(format!("md-{id}").into()), text.to_owned())
                .style(markdown_style())
                .selectable(true),
        )
}

pub(crate) fn markdown_style() -> TextViewStyle {
    TextViewStyle {
        heading_base_font_size: px(13.),
        heading_font_size: Some(std::sync::Arc::new(|level, _| match level {
            1 => px(18.),
            2 => px(16.),
            3 => px(14.),
            _ => px(13.),
        })),
        ..TextViewStyle::default()
    }
}

pub(crate) fn thought_row(text: &str) -> impl IntoElement {
    let first = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_owned();
    div()
        .w_full()
        .py(px(4.))
        .flex()
        .items_start()
        .gap(px(6.))
        .text_size(px(12.))
        .child(icon(IconName::ChevronRight, 12., theme::zinc_500()))
        .child(icon(IconName::Sparkles, 12., theme::zinc_500()))
        .child(div().text_size(px(10.)).font_weight(FontWeight::MEDIUM).text_color(theme::zinc_500()).child("THOUGHT"))
        .child(div().flex_1().min_w_0().truncate().italic().text_color(Hsla::from(theme::zinc_500()).opacity(0.8)).child(first))
}

pub(crate) fn tool_row(m: &ChatMessage) -> impl IntoElement {
    let name = m.tool_name.clone().unwrap_or_default();
    let detail = m
        .tool_input
        .as_ref()
        .and_then(|v| {
            ["file_path", "command", "pattern", "path", "url", "description", "query"]
                .iter()
                .find_map(|k| v.get(*k).and_then(Value::as_str).map(str::to_owned))
        })
        .unwrap_or_default();
    div()
        .w_full()
        .py(px(3.))
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(px(12.))
        .child(icon(IconName::ChevronRight, 12., theme::zinc_600()))
        .child(div().font_weight(FontWeight::MEDIUM).text_color(theme::zinc_400()).child(name))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_family(theme::FONT_MONO)
                .text_size(px(11.5))
                .text_color(theme::zinc_500())
                .child(detail),
        )
}
