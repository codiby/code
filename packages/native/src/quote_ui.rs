//! Quoting from the thread: the floating `Copy · Reply · Comment` bar over a
//! text selection (`SelectionReply.tsx`), the quotes waiting in the composer
//! (`ReplyQuote.tsx` and the tray in `ChatComposer.tsx`), the inline quote
//! chips Comment puts at the composer's caret, and the quotes painted over
//! their messages (`ReplyHighlights.tsx`).

use std::collections::HashMap;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::base::{ElementExt as _, TextSelection};
use gpui_kit::component::input::{InlineToken, InlineTokenContext, Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::CodibyApp;
use crate::reply::{self, InlineQuote, MessageReply};
use crate::selection::{self, Mark};
use crate::theme;
use crate::ui::icon;

actions!(codiby_selection, [ReplyToSelection, CommentOnSelection, CopySelection, DismissSelection]);

/// The key context the bar's single-key shortcuts live in: on the thread
/// while the bar shows, so they never fire while typing in a field.
pub(crate) const BAR_CONTEXT: &str = "SelectionBar";

pub(crate) fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("r", ReplyToSelection, Some(BAR_CONTEXT)),
        KeyBinding::new("c", CommentOnSelection, Some(BAR_CONTEXT)),
        KeyBinding::new(if cfg!(target_os = "macos") { "cmd-c" } else { "ctrl-c" }, CopySelection, Some(BAR_CONTEXT)),
        KeyBinding::new("escape", DismissSelection, Some(BAR_CONTEXT)),
    ]);
}

/// `BAR_WIDTH_WITH_COMMENT` in SelectionReply.tsx.
const BAR_WIDTH: f32 = 286.;

/// The bar over a selection inside one message.
#[derive(Clone, Debug)]
pub(crate) struct SelectionBar {
    pub session_id: String,
    pub message_id: String,
    pub text: String,
    pub left: Pixels,
    pub top: Pixels,
    pub copied: bool,
}

/// A quote waiting in the composer, with the field for its note.
pub(crate) struct PendingReply {
    pub reply: MessageReply,
    pub note: Entity<InputState>,
    _sub: Subscription,
}

#[derive(Default)]
pub(crate) struct Quotes {
    pub bar: Option<SelectionBar>,
    /// Session id → quotes waiting in its composer.
    pub pending: HashMap<String, Vec<PendingReply>>,
    /// The pending quote the pointer is over (`setHotReply`).
    pub hot: Option<usize>,
}

impl CodibyApp {
    /// After a press ends anywhere: once the selection has painted, place
    /// the bar over it, or take the bar away.
    pub(crate) fn selection_maybe_ended(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.refresh();
        let handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(30)).await;
            let _ = cx.update_window(handle, |_, window, cx| {
                let _ = this.update(cx, |this, cx| this.measure_selection(window, cx));
            });
        })
        .detach();
    }

    pub(crate) fn measure_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let bar = self.selection_bar_for(window, cx);
        if bar.is_some() || self.quotes.bar.is_some() {
            self.quotes.bar = bar;
            cx.notify();
        }
    }

    fn selection_bar_for(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<SelectionBar> {
        let sid = self.active.clone()?;
        let (owner, head) = selection::single_message_selection()?;
        let text = TextSelection::selected_text(window, cx).trim().to_owned();
        if text.is_empty() {
            return None;
        }
        let m = self.chats.get(&sid)?.messages.iter().find(|m| m.id == owner.as_ref())?;
        if !reply::can_reply_to(m) {
            return None;
        }
        let center = head.left() + head.size.width.min(px(240.)) / 2.;
        let vw = window.viewport_size().width;
        let left = (center - px(BAR_WIDTH / 2.)).min(vw - px(BAR_WIDTH + 8.)).max(px(8.));
        let top = (head.top() - px(40.)).max(px(8.));
        Some(SelectionBar { session_id: sid, message_id: owner.to_string(), text, left, top, copied: false })
    }

    pub(crate) fn dismiss_selection_bar(&mut self, cx: &mut Context<Self>) {
        if self.quotes.bar.take().is_some() {
            cx.notify();
        }
    }

    /// Reply: the selection becomes a quote card above the composer, whose
    /// note field takes the cursor.
    pub(crate) fn reply_to_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bar) = self.quotes.bar.take() else { return };
        crate::shortcuts::fired("ReplyToSelection");
        let Some(m) = self.chats.get(&bar.session_id).and_then(|c| c.messages.iter().find(|m| m.id == bar.message_id)) else { return };
        let quote = reply::reply_from_selection(m, &bar.text);
        self.add_pending_reply(&bar.session_id, quote, window, cx);
        TextSelection::clear(window, cx);
        cx.notify();
    }

    pub(crate) fn add_pending_reply(&mut self, session_id: &str, quote: MessageReply, window: &mut Window, cx: &mut Context<Self>) {
        let current: Vec<MessageReply> = self.quotes.pending.get(session_id).map(|v| v.iter().map(|p| p.reply.clone()).collect()).unwrap_or_default();
        let next = reply::add_reply(&current, quote);
        if next == current {
            return;
        }
        let mut old: Vec<PendingReply> = self.quotes.pending.remove(session_id).unwrap_or_default();
        let mut list = Vec::new();
        for r in next {
            match old.iter().position(|p| p.reply.id == r.id && p.reply.text == r.text) {
                Some(i) => list.push(old.remove(i)),
                None => list.push(self.new_pending(r, window, cx)),
            }
        }
        if let Some(last) = list.last() {
            last.note.update(cx, |s, cx| s.focus(window, cx));
        }
        self.quotes.pending.insert(session_id.to_owned(), list);
    }

    fn new_pending(&self, reply: MessageReply, window: &mut Window, cx: &mut Context<Self>) -> PendingReply {
        let note = cx.new(|cx| InputState::new(window, cx).placeholder("Your comment on this part (optional)…"));
        let sub = cx.subscribe_in(&note, window, move |this, state, ev: &InputEvent, window, cx| match ev {
            InputEvent::PressEnter { .. } => this.composer.update(cx, |s, cx| s.focus(window, cx)),
            InputEvent::Change => {
                let v = state.read(cx).value();
                if v.encode_utf16().count() > reply::MAX_NOTE {
                    let cut: String = v.chars().take(reply::MAX_NOTE).collect();
                    state.update(cx, |s, cx| s.set_value(cut, window, cx));
                }
                cx.notify();
            }
            _ => {}
        });
        PendingReply { reply, note, _sub: sub }
    }

    /// Escape in an empty note field drops its quote (`ReplyQuote.tsx`).
    pub(crate) fn note_escape(&mut self, session_id: &str, i: usize, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let empty = self.quotes.pending.get(session_id).and_then(|v| v.get(i)).is_some_and(|p| p.note.read(cx).value().is_empty());
        if empty {
            self.remove_pending_reply(session_id, i, window, cx);
        }
        empty
    }

    pub(crate) fn remove_pending_reply(&mut self, session_id: &str, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.quotes.hot = None;
        if let Some(v) = self.quotes.pending.get_mut(session_id) {
            if i < v.len() {
                v.remove(i);
            }
            if v.is_empty() {
                self.quotes.pending.remove(session_id);
            }
        }
        self.composer.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    /// The quotes `session_id` sends with its next message, notes included.
    pub(crate) fn pending_replies(&self, session_id: &str, cx: &App) -> Vec<MessageReply> {
        self.quotes
            .pending
            .get(session_id)
            .map(|v| {
                v.iter()
                    .map(|p| {
                        let note = p.note.read(cx).value().to_string();
                        MessageReply { note: (!note.trim().is_empty()).then_some(note), ..p.reply.clone() }
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Comment: the selection becomes an inline quote chip at the composer's caret.
    pub(crate) fn comment_on_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(bar) = self.quotes.bar.take() else { return };
        crate::shortcuts::fired("CommentOnSelection");
        let Some(m) = self.chats.get(&bar.session_id).and_then(|c| c.messages.iter().find(|m| m.id == bar.message_id)) else { return };
        let role = if m.role == "user" { "user" } else { "assistant" };
        let quote = InlineQuote { id: m.id.clone(), role: role.into(), text: bar.text.clone() };
        self.insert_inline_quote(&quote, window, cx);
        TextSelection::clear(window, cx);
        cx.notify();
    }

    /// `insertInlineQuote` at the composer's last selection, as one atomic token.
    pub(crate) fn insert_inline_quote(&mut self, quote: &InlineQuote, window: &mut Window, cx: &mut Context<Self>) {
        let token_text = reply::encode_inline_quote(quote);
        if token_text.is_empty() {
            return;
        }
        let label = reply::compact_quote_preview(&reply::parse_inline_quotes(&token_text)[0].quote.text);
        self.composer.update(cx, |s, cx| {
            let text = s.value().to_string();
            let range = s.selected_range();
            let (before, after) = reply::quote_spacing(&text, range.start, range.end);
            s.set_selected_range(range.clone(), cx);
            s.replace(if before { " " } else { "" }, window, cx);
            let start = range.start + usize::from(before);
            let token = InlineToken::new(token_text.clone(), token_text.clone()).with_label(label);
            let _ = s.replace_range_with_token(start..start, token, window, cx);
            let end = start + token_text.len();
            if after {
                s.set_selected_range(end..end, cx);
                s.insert(" ", window, cx);
            }
            let caret = end + usize::from(after);
            s.set_selected_range(caret..caret, cx);
            s.focus(window, cx);
        });
    }

    /// Gives the composer's `<codiby-quote>` text its chips back after the
    /// text was set from outside (a draft, history).
    pub(crate) fn retokenize_composer(&mut self, cx: &mut Context<Self>) {
        self.composer.update(cx, |s, cx| {
            let text = s.value().to_string();
            let parsed = reply::parse_inline_quotes(&text);
            if parsed.len() == s.tokens().len() {
                return;
            }
            let mut content = gpui_kit::component::input::InputContent::new(text.clone());
            for p in &parsed {
                let raw = &text[p.start..p.end];
                let token = InlineToken::new(raw.to_owned(), raw.to_owned()).with_label(reply::compact_quote_preview(&p.quote.text));
                match content.clone().with_token(p.start..p.end, token) {
                    Ok(c) => content = c,
                    Err(_) => return,
                }
            }
            let _ = s.set_tokens(content, cx);
        });
    }

    /// Copy: the selection to the clipboard, and the bar says so.
    pub(crate) fn copy_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = TextSelection::selected_text(window, cx);
        let text = if text.trim().is_empty() { self.quotes.bar.as_ref().map(|b| b.text.clone()).unwrap_or_default() } else { text };
        crate::shortcuts::fired("CopySelection");
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
        if let Some(b) = &mut self.quotes.bar {
            b.copied = true;
        }
        cx.notify();
    }

    /// What to paint over the active thread's messages: its pending quotes
    /// (numbered when there are several) and the inline quotes in the draft.
    pub(crate) fn sync_quote_marks(&self, cx: &App) {
        let mut marks: HashMap<SharedString, Vec<Mark>> = HashMap::new();
        if let Some(sid) = &self.active {
            if let Some(list) = self.quotes.pending.get(sid) {
                let numbered = list.len() > 1;
                for (i, p) in list.iter().enumerate() {
                    marks.entry(p.reply.id.clone().into()).or_default().push(Mark {
                        text: p.reply.text.clone(),
                        hot: self.quotes.hot == Some(i),
                        n: numbered.then_some(i + 1),
                    });
                }
            }
            if self.composer_target().as_deref() == Some(sid.as_str()) {
                for q in reply::parse_inline_quotes(&self.composer.read(cx).value()) {
                    marks.entry(q.quote.id.into()).or_default().push(Mark { text: q.quote.text, hot: false, n: None });
                }
            }
        }
        selection::set_marks(marks);
    }

    pub(crate) fn render_selection_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let bar = self.quotes.bar.as_ref()?;
        let sep = || div().w(px(1.)).h(px(16.)).bg(theme::border_light());
        let copied = bar.copied;
        Some(
            div()
                .id("selection-bar")
                .absolute()
                .left(bar.left)
                .top(bar.top)
                .keep_text_selection("selection-bar-keep")
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .relative()
                        .h(px(30.))
                        .p(px(2.))
                        .flex()
                        .items_center()
                        .rounded(px(8.))
                        .border_1()
                        .border_color(theme::border_light())
                        .bg(theme::surface_light())
                        .text_size(px(12.5))
                        .text_color(theme::zinc_200())
                        .shadow(vec![BoxShadow {
                            color: hsla(0., 0., 0., 0.45),
                            offset: point(px(0.), px(6.)),
                            blur_radius: px(20.),
                            spread_radius: px(0.),
                            inset: false,
                        }])
                        .child(
                            bar_button("sel-copy", if cfg!(target_os = "macos") { "⌘C" } else { "Ctrl+C" })
                                .child(if copied { icon(IconName::Check, 13., theme::emerald_400()) } else { icon(IconName::Copy, 13., theme::zinc_400()) })
                                .child(if copied { "Copied" } else { "Copy" })
                                .on_click(cx.listener(|this, _, window, cx| this.copy_selection(window, cx))),
                        )
                        .child(sep())
                        .child(
                            bar_button("sel-reply", "R")
                                .child(icon(IconName::Reply, 14., crate::markdown::violet_400()))
                                .child("Reply")
                                .on_click(cx.listener(|this, _, window, cx| this.reply_to_selection(window, cx))),
                        )
                        .child(sep())
                        .child(
                            bar_button("sel-comment", "C")
                                .child(icon(IconName::Quote, 13., crate::markdown::violet_400()))
                                .child("Comment")
                                .on_click(cx.listener(|this, _, window, cx| this.comment_on_selection(window, cx))),
                        )
                        // `.selection-reply::after`: the arrow under the bar.
                        .child(
                            div()
                                .absolute()
                                .bottom(px(-5.))
                                .left(relative(0.5))
                                .ml(px(-4.))
                                .size(px(8.))
                                .child(arrow()),
                        ),
                )
                .into_any_element(),
        )
    }

    /// The quotes waiting in the composer for `session_id`.
    pub(crate) fn render_reply_tray(&self, session_id: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let list = self.quotes.pending.get(session_id).filter(|v| !v.is_empty())?;
        let n = list.len();
        let mut cards = div().id("reply-tray").flex().flex_col().gap(px(6.)).max_h(px(240.)).overflow_y_scroll();
        for (i, p) in list.iter().enumerate() {
            let sid = session_id.to_owned();
            let sid2 = sid.clone();
            let msg = p.reply.id.clone();
            let note = div()
                .mt(px(4.))
                .capture_action(cx.listener(move |this, _: &gpui_kit::component::input::Escape, window, cx| {
                    if this.note_escape(&sid2, i, window, cx) {
                        cx.stop_propagation();
                    }
                }))
                .child(Input::new(&p.note).appearance(false).px(px(0.)).h(px(20.)).text_size(px(13.)).text_color(theme::zinc_100()));
            let card = reply_card(&p.reply, (n > 1).then_some(i), Some(note.into_any_element()))
                .id(("pending-reply", i))
                .on_hover(cx.listener(move |this, on: &bool, _, cx| {
                    let next = if *on { Some(i) } else if this.quotes.hot == Some(i) { None } else { this.quotes.hot };
                    if next != this.quotes.hot {
                        this.quotes.hot = next;
                        cx.notify();
                    }
                }))
                .child(
                    div()
                        .id(("pending-reply-x", i))
                        .flex_none()
                        .p(px(6.))
                        .rounded(px(6.))
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::alpha(theme::rgb(0xffffff), 0.05)))
                        .on_click(cx.listener(move |this, _, window, cx| this.remove_pending_reply(&sid, i, window, cx)))
                        .child(icon(IconName::Close, 14., theme::zinc_500())),
                )
                .on_click(cx.listener(move |this, _, _, cx| this.jump_to_message(&msg, cx)));
            cards = cards.child(card);
        }
        let sid = session_id.to_owned();
        Some(
            div()
                .px(px(12.))
                .pt(px(12.))
                .when(n > 1, |d| {
                    d.child(
                        div()
                            .mb(px(6.))
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_size(px(11.))
                            .text_color(theme::zinc_500())
                            .child(format!("{n} quotes · sent together in one message"))
                            .child(
                                div()
                                    .id("discard-replies")
                                    .cursor_pointer()
                                    .hover(|s| s.text_color(theme::zinc_200()))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.quotes.hot = None;
                                        this.quotes.pending.remove(&sid);
                                        this.composer.update(cx, |s, cx| s.focus(window, cx));
                                        cx.notify();
                                    }))
                                    .child("Discard all"),
                            ),
                    )
                })
                .child(cards)
                .into_any_element(),
        )
    }

    /// Scrolls the thread to the message a quote cites (`jumpToReply`).
    pub(crate) fn jump_to_message(&mut self, message_id: &str, cx: &mut Context<Self>) {
        if let Some(ix) = self.thread_row_of(message_id) {
            self.chat_list.scroll_to_reveal_item(ix);
            cx.notify();
        }
    }

}

/// The composer's chip for an inline quote (`.rc-quote-chip`), with its `×`
/// removing the whole token.
pub(crate) fn quote_chip(composer: Entity<gpui_kit::component::input::TextareaState>, t: &InlineTokenContext) -> AnyElement {
    {
        let range = t.range();
        chip(t.token().label().clone(), t.line_height())
            .child(
                div()
                    .id("rc-quote-rm")
                    .px(px(1.))
                    .rounded(px(3.))
                    .text_size(px(13.))
                    .opacity(0.55)
                    .cursor_pointer()
                    .hover(|s| s.opacity(1.).bg(theme::alpha(theme::rgb(0xffffff), 0.12)))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        composer.update(cx, |s, cx| remove_token(s, range.clone(), window, cx));
                    })
                    .child("×"),
            )
            .into_any_element()
    }
}

/// `removeInlineQuoteRange`: drops the token and one of the spaces around it.
fn remove_token(s: &mut gpui_kit::component::input::TextareaState, range: std::ops::Range<usize>, window: &mut Window, cx: &mut Context<gpui_kit::component::input::TextareaState>) {
    let text = s.value().to_string();
    let end = if text[..range.start].ends_with(' ') && text[range.end..].starts_with(' ') { range.end + 1 } else { range.end };
    s.set_selected_range(range.start..end, cx);
    s.replace("", window, cx);
    s.focus(window, cx);
}

/// The chip's look, shared by the composer and sent messages.
fn chip(label: SharedString, line_h: Pixels) -> Stateful<Div> {
    let light = theme::is_light();
    let (bd, bg, fg, ico) = if light {
        (gpui_kit::rgba(0x7c3aed47), gpui_kit::rgba(0x7c3aed17), gpui_kit::rgb(0x5b21b6), gpui_kit::rgb(0x7c3aed))
    } else {
        (gpui_kit::rgba(0xa78bfa5c), gpui_kit::rgba(0x8b5cf624), gpui_kit::rgb(0xddd6fe), gpui_kit::rgb(0xa78bfa))
    };
    div()
        .id("rc-quote-chip")
        .h(px(20.).min(line_h))
        .max_w(px(128.))
        .flex()
        .items_center()
        .gap(px(4.))
        .pl(px(4.5))
        .pr(px(5.))
        .mx(px(1.))
        .rounded(px(5.))
        .border_1()
        .border_color(bd)
        .bg(bg)
        .text_color(fg)
        .text_size(px(11.5))
        .line_height(px(15.))
        .cursor_pointer()
        .child(icon(IconName::Quote, 10., ico).flex_none())
        .child(div().min_w_0().flex_1().truncate().child(label))
}

fn bar_button(id: &'static str, kbd: &'static str) -> BarButton {
    BarButton { base: div().id(id), kbd }
}

/// One button of the bar: its content, then the keycap.
struct BarButton {
    base: Stateful<Div>,
    kbd: &'static str,
}

impl BarButton {
    fn child(mut self, c: impl IntoElement) -> Self {
        self.base = self.base.child(c);
        self
    }
    fn on_click(self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Stateful<Div> {
        self.base
            .h_full()
            .pl(px(8.))
            .pr(px(6.))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded(px(6.))
            .cursor_pointer()
            .hover(|s| s.bg(theme::alpha(theme::rgb(0xffffff), 0.05)).text_color(crate::markdown::violet_300()))
            .child(
                div()
                    .ml(px(2.))
                    .px(px(4.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(theme::border_light())
                    .font_family(theme::FONT_MONO)
                    .text_size(px(10.5))
                    .line_height(px(16.))
                    .text_color(theme::zinc_500())
                    .child(self.kbd),
            )
            .on_click(f)
    }
}

/// The bar's arrow: a square turned 45°, drawn as its two lower edges and
/// the fill between them.
fn arrow() -> impl IntoElement {
    canvas(
        |_, _, _| {},
        |b, _, window, _| {
            let (fill, edge) = (theme::surface_light(), theme::border_light());
            let c = b.center();
            let h = px(5.6);
            let mut p = PathBuilder::fill();
            p.move_to(point(c.x - h, c.y - px(1.5)));
            p.line_to(point(c.x + h, c.y - px(1.5)));
            p.line_to(point(c.x, c.y - px(1.5) + h));
            p.close();
            if let Ok(path) = p.build() {
                window.paint_path(path, fill);
            }
            let mut s = PathBuilder::stroke(px(1.));
            s.move_to(point(c.x - h, c.y - px(1.5)));
            s.line_to(point(c.x, c.y - px(1.5) + h));
            s.line_to(point(c.x + h, c.y - px(1.5)));
            if let Ok(path) = s.build() {
                window.paint_path(path, edge);
            }
        },
    )
    .size_full()
}

/// `ReplyQuote`: a quoted fragment. `index` numbers it among several;
/// `note` is the composer's note field, absent in a sent message (whose
/// note, if any, is in `reply.note`).
pub(crate) fn reply_card(reply: &MessageReply, index: Option<usize>, note: Option<AnyElement>) -> Div {
    let violet = crate::markdown::violet_400();
    let who = if reply.role == "user" { "You" } else { "Codiby" };
    let mut body = div()
        .min_w_0()
        .flex_1()
        .child(div().text_size(px(11.)).font_weight(FontWeight::MEDIUM).text_color(crate::markdown::violet_300()).child(who))
        .child(
            div()
                .mt(px(2.))
                .max_h(px(40.))
                .overflow_hidden()
                .text_size(px(12.))
                .line_height(px(20.))
                .text_color(theme::zinc_400())
                .child(reply.text.clone()),
        );
    match (note, &reply.note) {
        (Some(field), _) => body = body.child(field),
        (None, Some(n)) => {
            body = body.child(div().mt(px(4.)).text_size(px(13.)).line_height(px(20.)).text_color(theme::zinc_100()).child(n.clone()));
        }
        (None, None) => {}
    }
    div()
        .flex()
        .items_start()
        .gap(px(8.))
        .rounded(px(8.))
        .border_l_2()
        .border_color(violet)
        .bg(theme::alpha(if theme::is_light() { gpui_kit::rgb(0x000000) } else { gpui_kit::rgb(0xffffff) }, if theme::is_light() { 0.04 } else { 0.05 }))
        .px(px(12.))
        .py(px(8.))
        .when_some(index, |d, i| {
            d.child(
                div()
                    .mt(px(2.))
                    .flex_none()
                    .h(px(18.))
                    .min_w(px(18.))
                    .px(px(4.))
                    .rounded_full()
                    .bg(gpui_kit::rgb(0x7c3aed))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(10.5))
                    .font_weight(FontWeight::BOLD)
                    .text_color(gpui_kit::white())
                    .child((i + 1).to_string()),
            )
        })
        .child(body)
}

/// `CODIBY_SNAPSHOT_THREAD=selection[-reply|-comment|-across]`: drives a
/// drag over the fixture thread and, for the variants, the bar's keys.
#[cfg(feature = "snapshot")]
pub(crate) mod snapshot {
    use std::time::Duration;

    use gpui_kit::*;

    use crate::app::CodibyApp;

    async fn step(window: AnyWindowHandle, event: Option<PlatformInput>, cx: &mut AsyncApp) {
        let _ = cx.update_window(window, |_, window, cx| {
            if let Some(e) = event {
                window.dispatch_event(e, cx);
            }
            let _ = crate::snapshot_frame(window, cx);
        });
        cx.background_executor().timer(Duration::from_millis(60)).await;
    }

    /// Drags from the start of `from` in message `a` to the end of `to` in
    /// message `b`, or double-clicks `from` when `to` is empty.
    async fn drag(window: AnyWindowHandle, a: &str, from: &str, b: &str, to: &str, cx: &mut AsyncApp) -> bool {
        let start = cx.update(|_| crate::selection::locate_on_screen(a, from));
        let end = if to.is_empty() { start } else { cx.update(|_| crate::selection::locate_on_screen(b, to)) };
        let (Some((p0, p1)), Some((_, q1))) = (start, end) else {
            eprintln!("selection: could not find {from:?} / {to:?} on screen");
            return false;
        };
        let m = Modifiers::default();
        let (down_at, up_at, clicks) = if to.is_empty() { (point((p0.x + p1.x) / 2., p0.y), point((p0.x + p1.x) / 2., p0.y), 2) } else { (p0, q1, 1) };
        step(window, Some(PlatformInput::MouseMove(MouseMoveEvent { position: down_at, pressed_button: None, modifiers: m })), cx).await;
        if clicks == 2 {
            step(window, Some(PlatformInput::MouseDown(MouseDownEvent { button: MouseButton::Left, position: down_at, modifiers: m, click_count: 1, first_mouse: false })), cx).await;
            step(window, Some(PlatformInput::MouseUp(MouseUpEvent { button: MouseButton::Left, position: down_at, modifiers: m, click_count: 1 })), cx).await;
        }
        step(window, Some(PlatformInput::MouseDown(MouseDownEvent { button: MouseButton::Left, position: down_at, modifiers: m, click_count: clicks, first_mouse: false })), cx).await;
        for k in 1..=6 {
            let t = k as f32 / 6.;
            let pos = point(down_at.x + (up_at.x - down_at.x) * t, down_at.y + (up_at.y - down_at.y) * t);
            step(window, Some(PlatformInput::MouseMove(MouseMoveEvent { position: pos, pressed_button: Some(MouseButton::Left), modifiers: m })), cx).await;
        }
        step(window, Some(PlatformInput::MouseUp(MouseUpEvent { button: MouseButton::Left, position: up_at, modifiers: m, click_count: clicks })), cx).await;
        cx.background_executor().timer(Duration::from_millis(150)).await;
        step(window, None, cx).await;
        true
    }

    fn report(view: &Entity<CodibyApp>, what: &str, cx: &mut AsyncApp) {
        cx.update(|cx| {
            let app = view.read(cx);
            match &app.quotes.bar {
                Some(b) => eprintln!("selection: {what}: bar over {} at ({:.0}, {:.0}) quoting {:?}", b.message_id, f32::from(b.left), f32::from(b.top), b.text),
                None => eprintln!("selection: {what}: no bar"),
            }
        });
    }

    async fn key(window: AnyWindowHandle, k: &'static str, cx: &mut AsyncApp) {
        let ks = Keystroke::parse(k).unwrap();
        let _ = cx.update_window(window, move |_, window, cx| window.dispatch_keystroke(ks, cx));
        step(window, None, cx).await;
    }

    pub(crate) async fn run(view: Entity<CodibyApp>, window: AnyWindowHandle, scenario: &str, cx: &mut AsyncApp) {
        let sid = crate::thread_fixture::SESSION;
        match scenario {
            "selection-across" => {
                drag(window, "u1", "header overlap", "a1", "The header is", cx).await;
                report(&view, "across two messages", cx);
            }
            "selection-word" => {
                drag(window, "a1", "container", "", "", cx).await;
                report(&view, "double-click", cx);
            }
            _ => {
                drag(window, "a1", "inside a container", "a1", "the wrong box", cx).await;
                report(&view, "drag", cx);
            }
        }
        match scenario {
            "selection-reply" => {
                key(window, "r", cx).await;
                drag(window, "a1", "Moving the overflow", "a1", "inner list", cx).await;
                key(window, "r", cx).await;
                let _ = cx.update_window(window, |_, window, cx| view.update(cx, |app, cx| {
                    if let Some(p) = app.quotes.pending.get(sid).and_then(|v| v.first()) {
                        p.note.update(cx, |s, cx| s.set_value("Is this the only container?", window, cx));
                    }
                    let replies = app.pending_replies(sid, cx);
                    eprintln!("selection: would send {:?}", crate::reply::with_replies("Thanks", &replies));
                    cx.notify();
                }));
            }
            "selection-comment" => {
                key(window, "c", cx).await;
                cx.update(|cx| {
                    let text = view.read(cx).composer.read(cx).value();
                    eprintln!("selection: composer now {text:?}");
                });
            }
            _ => {}
        }
        step(window, None, cx).await;
    }
}
