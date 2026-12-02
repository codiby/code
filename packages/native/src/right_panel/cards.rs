//! Session notes (`SessionNotes.tsx`) and the Tools & MCP tab
//! (`McpServersSection`, list only: adding/removing servers is not ported).

use gpui_kit::assets::IconName;
use gpui_kit::component::input::Textarea;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::CodibyApp;
use crate::theme;

use super::explorer::{MCP_COLOR, MUTED_DIM, card_divider, card_header};

fn mcp_type_color(kind: &str) -> u32 {
    match kind {
        "stdio" => 0xa78bfa,
        "http" | "sse" => 0x56b6e8,
        "sdk" => 0x2dd4bf,
        _ => 0x6b6e76,
    }
}

impl CodibyApp {
    pub(crate) fn render_notes_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let name = self.active_session().map(|s| s.name.clone()).unwrap_or_else(|| "This session".into());
        let dirty = match (&self.right.notes, &self.right.notes_input) {
            (Some(n), Some(i)) => i.read(cx).value().as_ref() != n.content,
            _ => false,
        };
        let status = if self.right.notes_saving {
            "Saving…"
        } else if self.right.notes.is_none() {
            "Loading…"
        } else if dirty {
            "Unsaved changes"
        } else {
            "Saved"
        };
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(
                div()
                    .mx(px(10.))
                    .px(px(4.))
                    .py(px(12.))
                    .border_b_1()
                    .border_color(theme::rgb(0x24252b))
                    .text_size(px(10.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::zinc_400())
                    .child("NOTES"),
            )
            .child(div().px(px(14.)).pt(px(14.)).pb(px(12.)).truncate().text_size(px(11.)).text_color(theme::zinc_500()).child(name))
            .child(
                div().flex_1().min_h_0().pl(px(5.)).pr(px(14.)).mt(px(-8.)).when_some(self.right.notes_input.as_ref(), |d, i| {
                    d.child(
                        Textarea::new(i)
                            .appearance(false)
                            .p_0()
                            .h_full()
                            .text_size(px(12.))
                            .line_height(relative(1.9))
                            .text_color(theme::zinc_300()),
                    )
                }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .border_t_1()
                    .border_color(theme::rgb(0x22232a))
                    .p(px(12.))
                    .text_size(px(10.))
                    .text_color(theme::zinc_500())
                    .child(status)
                    .child(
                        div()
                            .id("notes-save")
                            .rounded(px(6.))
                            .px(px(10.))
                            .py(px(4.))
                            .bg(theme::rgba(0x8e51ff26))
                            .text_color(theme::rgb(0xc4b4ff))
                            .when(!dirty, |d| d.opacity(0.4))
                            .when(dirty, |d| {
                                d.cursor_pointer().hover(|s| s.bg(theme::rgba(0x8e51ff40))).on_click(cx.listener(|this, _, _, cx| this.save_notes(cx)))
                            })
                            .child("Save"),
                    ),
            )
    }

    pub(crate) fn render_mcp_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.right.mcp_open;
        let header = card_header("mcp-hd", open, IconName::Plug, MCP_COLOR, "MCP Servers")
            .on_click(cx.listener(|this, _, _, cx| {
                this.right.mcp_open = !this.right.mcp_open;
                cx.notify();
            }))
            .when(open, |d| {
                d.child(
                    div()
                        .ml_auto()
                        .font_family(theme::FONT_MONO)
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::rgb(0x6b6e76))
                        .child(self.right.mcp.len().to_string()),
                )
            });
        let mut list = div().py(px(5.)).flex().flex_col();
        if self.right.mcp.is_empty() {
            list = list.child(div().px(px(12.)).py(px(4.)).text_size(px(11.)).text_color(rgb(MUTED_DIM)).child("No MCP servers configured."));
        }
        for s in &self.right.mcp {
            let dot = mcp_type_color(&s.kind);
            let detail = if s.kind == "stdio" { s.command.clone() } else { s.url.clone() }.unwrap_or_default();
            let builtin = s.source == "builtin";
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .px(px(11.))
                    .py(px(5.))
                    .hover(|s| s.bg(theme::rgb(0x1f2025)))
                    .child(
                        div().size(px(7.)).flex_none().rounded_full().bg(rgb(dot)).shadow(vec![BoxShadow {
                            color: Hsla::from(rgb(dot)),
                            offset: point(px(0.), px(0.)),
                            blur_radius: px(6.),
                            spread_radius: px(-1.),
                            inset: false,
                        }]),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .child(div().truncate().text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(theme::rgb(0xc4c6cc)).child(s.name.clone()))
                                    .when(s.source == "project", |d| {
                                        d.child(div().text_size(px(9.)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(MUTED_DIM)).child("· project"))
                                    }),
                            )
                            .when(!detail.is_empty(), |d| {
                                d.child(div().truncate().font_family(theme::FONT_MONO).text_size(px(10.)).text_color(rgb(MUTED_DIM)).child(detail))
                            }),
                    )
                    .child(
                        div()
                            .flex_none()
                            .px(px(6.))
                            .py(px(1.))
                            .rounded(px(6.))
                            .border_1()
                            .font_family(theme::FONT_MONO)
                            .text_size(px(9.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .map(|d| {
                                if builtin {
                                    d.text_color(theme::rgb(0x2dd4bf)).border_color(theme::rgba(0x2dd4bf33)).bg(theme::rgba(0x2dd4bf12))
                                } else {
                                    d.text_color(theme::rgb(0x9aa0a8)).border_color(theme::rgb(0x1e1f24)).bg(theme::rgb(0x191a1f))
                                }
                            })
                            .child(if builtin { "BUILT-IN".to_string() } else { s.kind.to_uppercase() }),
                    ),
            );
        }
        div().flex().flex_col().child(header).when(open, |d| d.child(card_divider()).child(list))
    }
}
