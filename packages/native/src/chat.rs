//! Chat thread (`ChatThread.tsx` / `MessageBubble.tsx`).

use gpui_kit::assets::IconName;
use gpui_kit::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::component::text::TextViewStyle;
use serde_json::Value;
use std::rc::Rc;

use crate::api::ChatMessage;
use crate::markdown::{self, Actions, MdCtx, ThreadEnv};
use crate::ui::icon;

use crate::app::CodibyApp;
use crate::theme;

/// One entry of the virtualized thread.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Row {
    /// The thread's top padding.
    Top,
    /// `messages[i]`.
    Msg(usize),
    Perm,
    Thinking,
    Partial,
    Working,
    /// `queued[i]`: a message waiting for the running turn.
    Queued(usize),
    Loading,
    /// The thread's bottom padding.
    Bottom,
}

/// What the list shows for the active chat, rebuilt only when the chat
/// changes: the rows, a key per row to tell which ones changed, and the
/// thread-wide markdown state.
#[derive(Default)]
pub(crate) struct ThreadCache {
    session: String,
    /// (rev, len, buffer address, loaded) of the messages it was built from.
    built: Option<(u64, usize, usize, bool)>,
    body: Vec<Row>,
    body_keys: Vec<u64>,
    rows: Vec<Row>,
    keys: Vec<u64>,
    env: ThreadEnv,
}

/// How far past the viewport rows are laid out, so a scroll step lands on
/// rows already measured.
pub(crate) const OVERDRAW: f32 = 1000.;

pub(crate) fn new_chat_list() -> ListState {
    let list = ListState::new(0, ListAlignment::Top, px(OVERDRAW));
    list.set_follow_mode(FollowMode::Tail);
    list
}

fn content_len(v: &Value) -> usize {
    match v {
        Value::String(s) => s.len(),
        Value::Null => 0,
        other => other.to_string().len(),
    }
}

fn row_key(m: &ChatMessage, result: Option<&ChatMessage>) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    m.id.hash(&mut h);
    content_len(&m.content).hash(&mut h);
    m.images.len().hash(&mut h);
    m.tool_input.as_ref().map(content_len).hash(&mut h);
    (m.is_error, m.terminal_exited, m.exit_code).hash(&mut h);
    if let Some(r) = result {
        r.id.hash(&mut h);
        content_len(&r.content).hash(&mut h);
        r.is_error.hash(&mut h);
    }
    h.finish()
}

fn queued_key(q: &crate::api::QueuedMessage) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    ("queued", &q.id, q.content.len(), q.images.len()).hash(&mut h);
    h.finish()
}

fn tail_key(row: Row) -> u64 {
    // Out of the range a hash is likely to hit, one per kind.
    u64::MAX - row_kind(row)
}

fn row_kind(row: Row) -> u64 {
    match row {
        Row::Top => 0,
        Row::Msg(_) => 1,
        Row::Perm => 2,
        Row::Thinking => 3,
        Row::Partial => 4,
        Row::Working => 5,
        Row::Loading => 6,
        Row::Bottom => 7,
        Row::Queued(_) => 8,
    }
}

impl CodibyApp {
    /// Brings the row list in step with chat `id`, splicing the list where
    /// rows came or went so the others keep their measured heights.
    fn sync_thread(&self, id: &str, cx: &mut Context<Self>) {
        let chat = self.chats.get(id).filter(|c| c.loaded);
        let built = chat.map(|c| (c.rev, c.messages.len(), c.messages.as_ptr() as usize, c.loaded));
        let mut t = self.thread.borrow_mut();
        let switched = t.session != id;
        if switched || t.built != built {
            let old_explain = t.env.explain.clone();
            t.env = match chat {
                Some(c) => ThreadEnv::new(&c.messages, Some(self.markdown_actions(id, cx))),
                None => ThreadEnv::default(),
            };
            t.body.clear();
            t.body_keys.clear();
            if let Some(c) = chat {
                for (i, m) in c.messages.iter().enumerate() {
                    if m.parent_tool_use_id.is_some() || m.is_tool_result || t.env.hidden.contains(&m.id) {
                        continue;
                    }
                    let result = t.env.result_of(&m.id, &c.messages);
                    let key = row_key(m, result);
                    t.body.push(Row::Msg(i));
                    t.body_keys.push(key);
                }
            }
            // An answer folds into an earlier explain figure: those rows
            // keep their keys but may change height.
            if !switched && *old_explain != *t.env.explain {
                self.chat_list.remeasure();
            }
            t.built = built;
        }
        let mut rows = vec![Row::Top];
        rows.extend_from_slice(&t.body);
        match chat {
            Some(c) => {
                if c.perm_request.is_some() {
                    rows.push(Row::Perm);
                }
                if !c.partial_thinking.is_empty() {
                    rows.push(Row::Thinking);
                }
                if !c.partial_text.is_empty() {
                    rows.push(Row::Partial);
                } else if c.streaming && c.perm_request.is_none() {
                    rows.push(Row::Working);
                }
                // After the live reply, as the web's queued bubbles are.
                rows.extend((0..c.queued.len()).map(Row::Queued));
            }
            None => rows.push(Row::Loading),
        }
        rows.push(Row::Bottom);
        let mut keys = Vec::with_capacity(rows.len());
        keys.push(tail_key(Row::Top));
        keys.extend_from_slice(&t.body_keys);
        keys.extend(rows[1 + t.body.len()..].iter().map(|r| match (r, chat) {
            (Row::Queued(i), Some(c)) => queued_key(&c.queued[*i]),
            _ => tail_key(*r),
        }));

        if switched {
            t.session = id.to_owned();
            self.chat_list.reset(rows.len());
            self.chat_list.set_follow_mode(FollowMode::Tail);
        } else if keys != t.keys {
            let old = &t.keys;
            let prefix = old.iter().zip(&keys).take_while(|(a, b)| a == b).count();
            let max_suffix = old.len().min(keys.len()) - prefix;
            let suffix = old.iter().rev().zip(keys.iter().rev()).take(max_suffix).take_while(|(a, b)| a == b).count();
            self.chat_list.splice(prefix..old.len() - suffix, keys.len() - prefix - suffix);
        }
        t.rows = rows;
        t.keys = keys;
    }

    /// Row `ix` of the active thread, inside the thread's centred column.
    fn render_chat_row(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (row, sid, env) = {
            let t = self.thread.borrow();
            (t.rows.get(ix).copied(), t.session.clone(), t.env.clone())
        };
        let col = div().w_full().max_w(px(864.)).mx_auto().px(px(16.));
        let Some(row) = row else { return div().into_any_element() };
        let Some(c) = self.chats.get(&sid) else {
            return col.child(loading()).into_any_element();
        };
        let el = match row {
            Row::Top => return col.h(px(12.)).into_any_element(),
            Row::Bottom => return col.h(px(16.)).into_any_element(),
            Row::Msg(i) => c.messages.get(i).and_then(|m| {
                crate::selection::with_owner(m.id.clone().into(), crate::selection::order_base(i), || render_message(m, &c.messages, &env, window, cx))
            }),
            Row::Perm => c.perm_request.as_ref().map(|req| self.render_permission(&sid, req, cx)),
            Row::Thinking => Some(thought_row(&c.partial_thinking).into_any_element()),
            Row::Partial => Some(assistant_text(&c.partial_text, env.streaming_ctx("partial"), window, cx).into_any_element()),
            Row::Working => Some(div().py(px(6.)).text_size(px(12.)).text_color(theme::zinc_500()).child("Working…").into_any_element()),
            Row::Queued(i) => c.queued.get(i).map(|q| {
                let (sid2, qid) = (sid.clone(), q.id.clone());
                let cancel: Rc<dyn Fn(&mut Window, &mut App)> = {
                    let weak = cx.entity().downgrade();
                    Rc::new(move |_, cx| {
                        let _ = weak.update(cx, |this, cx| this.cancel_queued(&sid2, &qid, cx));
                    })
                };
                let (text, replies) = crate::reply::read_replies(&q.content);
                let body = user_body(&q.id, &text, &env, window, cx);
                user_bubble(&q.id, body, &replies, &q.images, open_image(&env), Some(cancel))
            }),
            Row::Loading => Some(loading().into_any_element()),
        };
        match el {
            Some(el) => col.pt(px(4.)).child(el).into_any_element(),
            None => div().into_any_element(),
        }
    }

    pub(crate) fn render_chat(&self, id: &str, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_thread(id, cx);
        let thread = list(self.chat_list.clone(), cx.processor(|this, ix, window, cx| this.render_chat_row(ix, window, cx))).size_full();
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
                            .track_focus(&self.thread_focus)
                            .key_context(if self.quotes.bar.is_some() { "ChatThread SelectionBar" } else { "ChatThread" })
                            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.thread_focus.focus(window, cx)))
                            .on_scroll(cx.listener(|this, _, _, cx| this.dismiss_selection_bar(cx)))
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .child(thread),
                    )
                    .children(self.render_drawer(cx)),
            )
            .child(div().flex_none().w_full().max_w(px(896.)).mx_auto().px(px(0.)).pb(px(12.)).child(self.render_composer(true, cx)))
            .children(self.render_terminals_bar(id, cx))
    }

    /// The list row that shows message `id` of the active thread.
    pub(crate) fn thread_row_of(&self, id: &str) -> Option<usize> {
        let t = self.thread.borrow();
        let c = self.chats.get(&t.session)?;
        t.rows.iter().position(|r| matches!(r, Row::Msg(i) if c.messages.get(*i).is_some_and(|m| m.id == id)))
    }

    /// Follows the end of the thread again, as after opening it.
    pub(crate) fn chat_follow(&self) {
        self.chat_list.set_follow_mode(FollowMode::Tail);
    }
}

fn loading() -> impl IntoElement {
    div().py(px(40.)).flex().justify_center().text_size(px(12.)).text_color(theme::zinc_600()).child("Loading…")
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
            open_image: {
                let (weak, sid) = (cx.entity().downgrade(), session_id.to_owned());
                Rc::new(move |key, window, cx| {
                    let _ = weak.update(cx, |this, cx| this.open_image(&sid, &key, window, cx));
                })
            },
        })
    }
}

/// One thread entry. `all` is the whole thread `env` was built from, so a
/// tool call can find its result.
pub(crate) fn render_message(m: &ChatMessage, all: &[ChatMessage], env: &ThreadEnv, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    if m.is_tool_result || env.hidden.contains(&m.id) {
        return None;
    }
    if m.is_terminal {
        return crate::terminal::render_terminal_bubble(m);
    }
    let text = m.text();
    Some(match m.role.as_str() {
        "user" => {
            let (body, replies) = crate::reply::read_replies(&text);
            let body = user_body(&m.id, &body, env, window, cx);
            user_bubble(&m.id, body, &replies, &m.images, open_image(env), None)
        }
        "system" if !m.images.is_empty() => {
            // A picture posted into the chat (`post_image_to_session`).
            let open = open_image(env);
            div()
                .w_full()
                .py(px(8.))
                .px(px(8.))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.))
                .child(div().flex().flex_wrap().justify_center().gap(px(6.)).children(
                    m.images.iter().enumerate().map(|(i, im)| crate::images::thumb(&crate::images::key(&m.id, i), im, 800., 288., false, open.clone())),
                ))
                .when(!text.is_empty(), |d| {
                    d.child(div().max_w(relative(0.75)).text_size(px(11.)).text_color(theme::zinc_500()).child(text))
                })
                .into_any_element()
        }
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
        _ if m.tool_name.is_some() => tool_row(m, env.result_of(&m.id, all), open_image(env), window, cx).into_any_element(),
        _ => assistant_text(&text, env.ctx(m.id.clone()), window, cx).into_any_element(),
    })
}

fn open_image(env: &ThreadEnv) -> Option<Rc<dyn Fn(String, &mut Window, &mut App)>> {
    env.actions.as_ref().map(|a| a.open_image.clone())
}

/// A user bubble (`MessageBubble.tsx`): its pictures, then its text. With
/// `cancel` it is a queued one: dimmed, dashed, a `Queued` line and an `×`.
pub(crate) fn user_bubble(
    id: &str,
    body: Option<AnyElement>,
    replies: &[crate::reply::MessageReply],
    images: &[crate::api::WireImage],
    open: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    cancel: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
) -> AnyElement {
    let pending = cancel.is_some();
    let group = SharedString::from(format!("user-bubble-{id}"));
    let bubble = div()
        .px(px(14.))
        .py(px(8.))
        .rounded(px(16.))
        .rounded_br(px(4.))
        .bg(theme::user_bubble())
        .border_1()
        .border_color(theme::user_bubble_border())
        .text_size(px(13.))
        .line_height(relative(1.625))
        .text_color(theme::zinc_300())
        .when(pending, |d| d.opacity(0.5).border_1().border_dashed().border_color(theme::rgba(0xfb718566)))
        .when(!replies.is_empty(), |d| {
            d.child(div().mb(px(8.)).flex().flex_col().gap(px(6.)).children(
                replies.iter().enumerate().map(|(i, r)| crate::quote_ui::reply_card(r, (replies.len() > 1).then_some(i), None)),
            ))
        })
        .when(!images.is_empty(), |d| {
            d.child(div().flex().flex_wrap().gap(px(6.)).when(body.is_some() || pending, |d| d.mb(px(6.))).children(
                images.iter().enumerate().map(|(i, im)| crate::images::thumb(&crate::images::key(id, i), im, 560., 160., true, open.clone())),
            ))
        })
        .children(body)
        .when(pending, |d| {
            d.child(
                div()
                    .mt(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(10.))
                    .text_color(theme::alpha(theme::rgb(0x93c5fd), 0.7))
                    .child(div().size(px(6.)).rounded_full().bg(theme::alpha(theme::blue_400(), 0.6)))
                    .child("QUEUED"),
            )
        });
    let mut wrap = div().id(group.clone()).group(group.clone()).relative().max_w(relative(0.75)).child(bubble);
    if let Some(cancel) = cancel {
        wrap = wrap.child(
            div()
                .id(SharedString::from(format!("cancel-queued-{id}")))
                .absolute()
                .top(px(-6.))
                .left(px(-6.))
                .size(px(20.))
                .rounded_full()
                .bg(theme::rgb(0x09090b))
                .border_1()
                .border_color(theme::alpha(theme::rgb(0x3b82f6), 0.4))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(11.))
                .text_color(theme::alpha(theme::rgb(0x93c5fd), 0.8))
                .cursor_pointer()
                // `opacity-0 group-hover:opacity-100`; snapshots show it.
                .when(!cfg!(feature = "snapshot"), |d| d.opacity(0.).group_hover(group.clone(), |s| s.opacity(1.)))
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    cancel(window, cx);
                })
                .child("×"),
        );
    }
    div().w_full().flex().justify_end().py(px(6.)).child(wrap).into_any_element()
}

/// A user message's own text: Markdown in `text-zinc-200`, as the web
/// renders it, so it can be selected and quoted like a reply.
fn user_body(id: &str, text: &str, env: &ThreadEnv, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    if text.is_empty() {
        return None;
    }
    Some(div().text_color(theme::zinc_200()).child(markdown::render(text, &env.ctx(id.to_owned()), window, cx)).into_any_element())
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
pub(crate) fn tool_row(
    m: &ChatMessage,
    result: Option<&ChatMessage>,
    open_image: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    _window: &mut Window,
    _cx: &mut App,
) -> impl IntoElement {
    // In the process-wide store: a row scrolled out of the list is dropped
    // with its element state, and must come back as the reader left it.
    let key = format!("tool-open:{}", m.id);
    let open = markdown::state::get::<Option<bool>>(&key).unwrap_or_else(|| {
        // Snapshots can show every tool call opened.
        cfg!(feature = "snapshot") && std::env::var_os("CODIBY_SNAPSHOT_TOOLS_OPEN").is_some()
    });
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
    let row = div()
        .id(SharedString::from(format!("tool-{}", m.id)))
        .w_full()
        .py(px(3.))
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(px(12.))
        .cursor_pointer()
        .on_click(move |_, window, _| {
            markdown::state::set(&key, Some(!open));
            window.refresh();
        })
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
        col = col.child(tool_details(&name, m.tool_input.as_ref(), result, open_image));
    }
    col
}

/// The expanded body: the input in the shape that reads best for the tool,
/// then the result.
fn tool_details(name: &str, input: Option<&Value>, result: Option<&ChatMessage>, open: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>) -> impl IntoElement {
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
    if let Some((r, pics)) = result.and_then(|r| crate::images::tool_result_images(r).map(|p| (r, p))) {
        // `ToolResultContent`: the pictures and the text beside them, not the JSON.
        let open = open.clone();
        body = body.child(
            div()
                .w_full()
                .rounded(px(4.))
                .border_1()
                .border_color(theme::border())
                .bg(gpui_kit::rgb(0x0d0d0d))
                .p(px(8.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .children(pics.images.iter().enumerate().map(|(i, im)| crate::images::thumb(&crate::images::key(&r.id, i), im, 760., 320., false, open.clone())))
                .when(!pics.text.is_empty(), |d| {
                    d.child(div().font_family(theme::FONT_MONO).text_size(px(11.)).text_color(theme::zinc_400()).child(clip(&pics.text, 6000)))
                }),
        );
    } else if let Some(r) = result {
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
    /// Scrolls to `y` px from the top of the thread (all rows measured: see
    /// `markdown_pages`).
    pub(crate) fn chat_scroll_to(&mut self, y: f32, cx: &mut Context<Self>) {
        // The list must hold this thread's rows before it can be scrolled.
        if let Some(id) = self.active.clone() {
            self.sync_thread(&id, cx);
        }
        self.chat_list.scroll_to(ListOffset { item_ix: 0, offset_in_item: px(0.) });
        self.chat_list.scroll_by(px(y));
    }
    pub(crate) fn chat_prepended(&mut self, _id: &str, _n: usize) {}
    pub(crate) fn perf_scroll_top(&mut self) {
        self.chat_list.scroll_to(ListOffset { item_ix: 0, offset_in_item: px(0.) });
        self.perf_last_scroll.set(-1.);
    }
    pub(crate) fn perf_scroll_bottom(&mut self) {
        self.chat_follow();
    }
    pub(crate) fn perf_scroll_height(&self) -> f32 {
        f32::from(self.chat_list.max_offset_for_scrollbar().y)
    }
    /// Scrolls down by `dy`; true once at the bottom.
    pub(crate) fn perf_scroll_by(&mut self, dy: f32) -> bool {
        let y = f32::from(self.chat_list.scroll_px_offset_for_scrollbar().y);
        let stuck = (y - self.perf_last_scroll.get()).abs() < 0.5;
        self.perf_last_scroll.set(y);
        self.chat_list.scroll_by(px(dy));
        stuck || self.chat_list.is_scrolled_to_end() == Some(true)
    }
}
