//! Chat thread (`ChatThread.tsx` / `MessageBubble.tsx`).

use gpui_kit::assets::IconName;
use gpui_kit::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::component::text::TextViewStyle;
use serde_json::Value;
use crate::api::ChatMessage;
use crate::markdown::{self, Actions, MdCtx, ThreadEnv};
use crate::ui::icon;

use crate::app::CodibyApp;
use crate::theme;

impl CodibyApp {
    pub(crate) fn render_chat(&self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let chat = self.chats.get(id);
        let mut thread = div().w_full().max_w(px(864.)).mx_auto().px(px(16.)).py(px(16.)).flex().flex_col().gap(px(4.));
        match chat {
            Some(c) if c.loaded => {
                let env = ThreadEnv::new(&c.messages, Some(self.markdown_actions(id, cx)));
                for m in c.messages.iter().filter(|m| m.parent_tool_use_id.is_none()) {
                    if let Some(el) = render_message(m, &c.messages, &env, window, cx) {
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
                    thread = thread.child(assistant_text(&c.partial_text, env.ctx("partial"), window, cx));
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
                    .child(self.render_header_chips(cx)),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(
                        div()
                            .id("chat-scroll")
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.chat_scroll)
                            .child(thread),
                    )
                    .children(self.render_drawer(cx)),
            )
            .child(div().flex_none().w_full().max_w(px(896.)).mx_auto().px(px(0.)).pb(px(12.)).child(self.render_composer(true, cx)))
            .children(self.render_terminals_bar(id, cx))
    }
}

impl CodibyApp {
    /// What the figures in `session_id`'s messages can do: send the reader's
    /// pick as the next message, open a file or another session.
    pub(crate) fn markdown_actions(&self, session_id: &str, cx: &mut Context<Self>) -> std::rc::Rc<Actions> {
        let weak = cx.entity().downgrade();
        let sid = session_id.to_owned();
        let cwd = self.sessions.iter().find(|s| s.id == sid).map(|s| s.cwd.clone()).unwrap_or_default();
        let names: std::collections::HashMap<String, String> = self.sessions.iter().map(|s| (s.id.clone(), s.name.clone())).collect();
        std::rc::Rc::new(Actions {
            send: Box::new({
                let (weak, sid) = (weak.clone(), sid.clone());
                move |text, _, cx| {
                    let _ = weak.update(cx, |this, _| this.client_for(&sid).send_message(&sid, &text));
                }
            }),
            open_file: Box::new({
                let weak = weak.clone();
                move |path, _line, _, cx| {
                    let path = if path.starts_with('/') || cwd.is_empty() { path } else { format!("{}/{path}", cwd.trim_end_matches('/')) };
                    let _ = weak.update(cx, |this, cx| this.open_file(path, cx));
                }
            }),
            open_session: Box::new(move |id, _, cx| {
                let _ = weak.update(cx, |this, cx| this.open_session(id, cx));
            }),
            session_name: Box::new(move |id| names.get(id).cloned()),
        })
    }
}

/// One thread entry. `all` is the whole thread, so a tool call can find its result.
pub(crate) fn render_message(m: &ChatMessage, all: &[ChatMessage], env: &ThreadEnv, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    if m.is_tool_result || env.hidden.contains(&m.id) {
        return None;
    }
    if m.is_terminal {
        return crate::terminal::render_terminal_bubble(m);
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
        _ if m.tool_name.is_some() => {
            let result = all.iter().rev().find(|r| r.is_tool_result && r.tool_use_id.as_deref() == Some(m.id.as_str()));
            tool_row(m, result, window, cx).into_any_element()
        }
        _ => assistant_text(&text, env.ctx(m.id.clone()), window, cx).into_any_element(),
    })
}

/// `text-[13px] text-zinc-300 leading-relaxed` around the message markdown.
pub(crate) fn assistant_text(text: &str, ctx: MdCtx, window: &mut Window, cx: &mut App) -> impl IntoElement {
    div()
        .w_full()
        .py(px(4.))
        .pr(px(32.))
        .text_size(px(13.))
        .line_height(relative(1.625))
        .text_color(theme::zinc_300())
        .child(markdown::render(text, &ctx, window, cx))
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

/// A tool call: one line, and on click (`MessageBubble.tsx`) its input and result.
pub(crate) fn tool_row(m: &ChatMessage, result: Option<&ChatMessage>, window: &mut Window, cx: &mut App) -> impl IntoElement {
    let expanded = window.use_keyed_state(SharedString::from(format!("tool-open-{}", m.id)), cx, |_, _| {
        // Snapshots can show every tool call opened.
        cfg!(feature = "snapshot") && std::env::var_os("CODIBY_SNAPSHOT_TOOLS_OPEN").is_some()
    });
    let open = *expanded.read(cx);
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
    let toggle = expanded.clone();
    let row = div()
        .id(SharedString::from(format!("tool-{}", m.id)))
        .w_full()
        .py(px(3.))
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(px(12.))
        .cursor_pointer()
        .on_click(move |_, _, cx| toggle.update(cx, |o, cx| {
            *o = !*o;
            cx.notify();
        }))
        .child(icon(if open { IconName::ChevronDown } else { IconName::ChevronRight }, 12., theme::zinc_600()))
        .child(div().font_weight(FontWeight::MEDIUM).text_color(theme::zinc_400()).child(name.clone()))
        .when(!open, |d| {
            d.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_family(theme::FONT_MONO)
                    .text_size(px(11.5))
                    .text_color(theme::zinc_500())
                    .child(detail),
            )
        })
        .when(result.is_some_and(|r| r.is_error), |d| {
            d.child(div().text_size(px(10.)).px(px(5.)).rounded(px(4.)).bg(theme::red_500_10()).text_color(theme::red_400()).child("error"))
        });
    let mut col = div().w_full().flex().flex_col().child(row);
    if open {
        col = col.child(tool_details(&name, m.tool_input.as_ref(), result));
    }
    col
}

/// The expanded body: the input in the shape that reads best for the tool,
/// then the result.
fn tool_details(name: &str, input: Option<&Value>, result: Option<&ChatMessage>) -> impl IntoElement {
    let s = |k: &str| input.and_then(|v| v.get(k)).and_then(Value::as_str);
    let block = |text: String, color: Rgba| {
        div()
            .w_full()
            .max_h(px(320.))
            .overflow_hidden()
            .rounded(px(4.))
            .border_1()
            .border_color(theme::border())
            .bg(gpui_kit::rgb(0x0d0d0d))
            .px(px(12.))
            .py(px(8.))
            .font_family(theme::FONT_MONO)
            .text_size(px(12.))
            .line_height(px(17.))
            .text_color(color)
            .child(text)
    };
    let clip = |t: &str, n: usize| if t.chars().count() > n { format!("{}…", t.chars().take(n).collect::<String>()) } else { t.to_owned() };
    let mut body = div().ml(px(18.)).mt(px(2.)).mb(px(4.)).flex().flex_col().gap(px(4.));
    if let Some(fp) = s("file_path") {
        body = body.child(div().font_family(theme::FONT_MONO).text_size(px(10.)).text_color(theme::zinc_500()).truncate().child(fp.to_owned()));
    }
    match (name, s("old_string"), s("new_string"), s("command"), s("content")) {
        ("Edit", Some(old), Some(new), _, _) => {
            body = body.child(
                div()
                    .flex()
                    .gap(px(4.))
                    .child(div().flex_1().min_w_0().child(block(clip(old, 4000), theme::red_400())))
                    .child(div().flex_1().min_w_0().child(block(clip(new, 4000), theme::green_400()))),
            );
        }
        ("Bash", _, _, Some(cmd), _) => body = body.child(block(format!("$ {cmd}"), theme::green_400())),
        ("Write", _, _, _, Some(content)) => body = body.child(block(clip(content, 10000), theme::zinc_300())),
        _ => {
            if let Some(v) = input.filter(|v| !v.is_null()) {
                let pretty = serde_json::to_string_pretty(v).unwrap_or_default();
                body = body.child(block(clip(&pretty, 4000), theme::zinc_500()));
            }
        }
    }
    if let Some(r) = result {
        let text = r.text();
        if !text.trim().is_empty() {
            body = body.child(block(clip(text.trim_end(), 6000), if r.is_error { theme::red_400() } else { theme::zinc_400() }));
        }
    }
    body
}

/// Hooks the perf harness (`perf.rs`) drives the thread through.
#[cfg(feature = "snapshot")]
impl CodibyApp {
    pub(crate) fn chat_loaded(&mut self, _id: &str) {}
    pub(crate) fn chat_prepended(&mut self, _id: &str, _n: usize) {}
    pub(crate) fn perf_scroll_top(&mut self) {
        self.chat_scroll.set_offset(point(px(0.), px(0.)));
    }
    pub(crate) fn perf_scroll_bottom(&mut self) {
        self.chat_scroll.scroll_to_bottom();
    }
    pub(crate) fn perf_scroll_height(&self) -> f32 {
        f32::from(self.chat_scroll.max_offset().y)
    }
    /// Scrolls down by `dy`; true once at the bottom.
    pub(crate) fn perf_scroll_by(&mut self, dy: f32) -> bool {
        let max = f32::from(self.chat_scroll.max_offset().y);
        let y = (-f32::from(self.chat_scroll.offset().y) + dy).min(max);
        self.chat_scroll.set_offset(point(px(0.), px(-y)));
        y >= max - 0.5
    }
}
