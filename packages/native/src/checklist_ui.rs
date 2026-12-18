//! The agent checklist: the strip pinned to the top of the chat (what is
//! left to finish the session's ticket, what the agent is on, whose turn it
//! is) and the progress line under a session's row in the sidebar.
//!
//! The checklist itself rides on the session list (`SessionInfo.checklist`);
//! the per-turn todo list comes from `ui.todos` / `todos` frames
//! (`Chat.todos`). Edits go to `POST /sessions/:id/checklist/edit`, and the bridge
//! answers with the new checklist and re-broadcasts the session list.

use std::collections::HashSet;

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};

use crate::api::{self, Checklist, ChecklistStep, TodoItem};
use crate::app::{CodibyApp, now_ms};
use crate::theme;
use crate::ui::icon;

/// Width of the stepper's short step labels, in characters.
const SHORT_LABEL: usize = 14;

#[derive(Default)]
pub(crate) struct ChecklistUi {
    /// Sessions whose strip is expanded (in memory only).
    pub(crate) expanded: HashSet<String>,
    /// The open "Add a step" input.
    pub(crate) adding: Option<AddStep>,
}

pub(crate) struct AddStep {
    pub(crate) session_id: String,
    pub(crate) input: Entity<InputState>,
    _sub: Subscription,
}

// ── What the checklist says ───────────────────────────────────────────────

/// `(done, total)`: skipped steps count in neither.
pub(crate) fn progress(c: &Checklist) -> (usize, usize) {
    let total = c.steps.iter().filter(|s| s.status != "skipped").count();
    let done = c.steps.iter().filter(|s| s.status == "done").count();
    (done, total)
}

/// Every step that counts is done.
pub(crate) fn is_finished(c: &Checklist) -> bool {
    let (done, total) = progress(c);
    total > 0 && done == total
}

/// Only a handoff note: the agent wrote one before making a plan.
pub(crate) fn is_note_only(c: &Checklist) -> bool {
    c.steps.is_empty()
}

fn step_with<'a>(c: &'a Checklist, status: &str) -> Option<&'a ChecklistStep> {
    c.steps.iter().find(|s| s.status == status)
}

fn non_empty(s: Option<&str>) -> Option<&str> {
    s.map(str::trim).filter(|s| !s.is_empty())
}

fn next_for_user(c: &Checklist) -> Option<&str> {
    non_empty(c.handoff.as_ref().and_then(|h| h.next_for_user.as_deref()))
}

fn handoff_did(c: &Checklist) -> Option<&str> {
    non_empty(c.handoff.as_ref().map(|h| h.did.as_str()))
}

/// The user has to act: a step waits on them, or (while the agent is idle)
/// the last handoff asks them for something.
pub(crate) fn your_turn(c: &Checklist, streaming: bool) -> Option<String> {
    if let Some(w) = step_with(c, "waiting") {
        let text = non_empty(w.ask.as_deref()).or_else(|| next_for_user(c)).unwrap_or(w.title.as_str());
        return Some(text.to_owned());
    }
    if !streaming {
        return next_for_user(c).map(str::to_owned);
    }
    None
}

/// The stepper's label for a step: its title cut to fit one line.
pub(crate) fn short_label(title: &str) -> String {
    let t = title.trim();
    if t.chars().count() <= SHORT_LABEL {
        return t.to_owned();
    }
    let cut: String = t.chars().take(SHORT_LABEL - 1).collect();
    format!("{}…", cut.trim_end())
}

/// Line 2 of the collapsed strip.
#[derive(Debug, PartialEq)]
pub(crate) enum Now {
    YourTurn(String),
    Working(String),
    Finished(Option<String>),
    Idle { did: String, next: Option<String> },
}

pub(crate) fn now_line(c: &Checklist, streaming: bool, todos: &[TodoItem]) -> Now {
    if let Some(ask) = your_turn(c, streaming) {
        return Now::YourTurn(ask);
    }
    if streaming {
        let todo = todos.iter().find(|t| t.status == "in_progress").map(|t| non_empty(t.active_form.as_deref()).unwrap_or(t.content.as_str()));
        let text = todo
            .or_else(|| step_with(c, "active").map(|s| s.title.as_str()))
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("Working…");
        return Now::Working(text.to_owned());
    }
    if is_finished(c) {
        return Now::Finished(handoff_did(c).map(str::to_owned));
    }
    let did = handoff_did(c)
        .map(str::to_owned)
        .or_else(|| step_with(c, "active").map(|s| s.title.clone()))
        .or_else(|| step_with(c, "todo").map(|s| format!("Next: {}", s.title)))
        .unwrap_or_else(|| c.goal.clone());
    Now::Idle { did, next: None }
}

/// The second line under a sidebar row.
#[derive(Debug, PartialEq)]
pub(crate) enum RowLine {
    /// `Your turn · <what>`.
    YourTurn(String),
    Done,
    /// `<lead>` in the step tone, then `rest` (` · next …`).
    Progress { lead: String, rest: String },
    Note(String),
}

pub(crate) fn row_line(c: &Checklist, streaming: bool) -> Option<RowLine> {
    if let Some(w) = step_with(c, "waiting") {
        return Some(RowLine::YourTurn(w.title.clone()));
    }
    if !streaming {
        if let Some(n) = next_for_user(c) {
            return Some(RowLine::YourTurn(n.to_owned()));
        }
    }
    if is_note_only(c) {
        return handoff_did(c).map(|d| RowLine::Note(d.to_owned()));
    }
    if is_finished(c) {
        return Some(RowLine::Done);
    }
    if let Some(a) = step_with(c, "active") {
        let rest = step_with(c, "todo").map(|n| format!(" · next {}", n.title)).unwrap_or_default();
        return Some(RowLine::Progress { lead: a.title.clone(), rest });
    }
    handoff_did(c).map(|d| RowLine::Note(d.to_owned()))
}

// ── Colours ───────────────────────────────────────────────────────────────

/// The tool spinner's teal (`ToolSteps`).
fn teal() -> Rgba {
    gpui_kit::rgb(0x2dd4bf)
}

/// Status glyph of a step: `(icon, colour)`. User-owned steps are boxes.
fn step_glyph(s: &ChecklistStep) -> (IconName, Rgba) {
    let mine = s.owner == "user";
    match s.status.as_str() {
        "done" => (if mine { IconName::SquareCheck } else { IconName::Check }, theme::dot_run()),
        "active" => (IconName::CircleDot, teal()),
        "waiting" => (IconName::User, theme::dot_wait()),
        "skipped" => (IconName::Circle, theme::zinc_700()),
        _ if s.added_by == "agent" => (if mine { IconName::Square } else { IconName::Circle }, theme::card_violet()),
        _ => (if mine { IconName::Square } else { IconName::Circle }, theme::zinc_700()),
    }
}

fn glyph_box(size: f32, child: impl IntoElement) -> Div {
    div().size(px(size)).flex_none().flex().items_center().justify_center().child(child)
}

/// A section of the expanded strip: a rule, a small caps title and, at the
/// right of the title, an optional count.
fn section(title: &str, right: Option<String>) -> Div {
    div().border_t_1().border_color(theme::card_line()).px(px(6.)).pt(px(8.)).pb(px(6.)).flex().flex_col().child(
        div()
            .mx(px(6.))
            .mb(px(4.))
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(px(10.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme::zinc_600())
            .child(title.to_uppercase())
            .when_some(right, |d, r| d.child(div().ml_auto().text_size(px(11.)).font_weight(FontWeight::NORMAL).child(r))),
    )
}

fn tag(text: &'static str, fg: Rgba, border: Rgba, bg: Option<Rgba>) -> Div {
    div()
        .flex_none()
        .px(px(5.))
        .py(px(1.))
        .rounded(px(4.))
        .border_1()
        .border_color(border)
        .when_some(bg, |d, bg| d.bg(bg))
        .text_size(px(10.))
        .text_color(fg)
        .child(text)
}

/// `prefix` muted, then `text`, wrapping as one paragraph.
fn labelled(prefix: &str, text: &str) -> StyledText {
    let full = format!("{prefix} {text}");
    StyledText::new(full).with_highlights(vec![(0..prefix.len(), HighlightStyle { color: Some(theme::zinc_500().into()), ..Default::default() })])
}

// ── Views ─────────────────────────────────────────────────────────────────

impl CodibyApp {
    fn session_streaming(&self, sid: &str) -> bool {
        self.chats.get(sid).is_some_and(|c| c.streaming)
    }

    /// The strip pinned above session `sid`'s thread, when it has a checklist.
    pub(crate) fn render_checklist_strip(&self, sid: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let c = self.sessions.iter().find(|s| s.id == sid)?.checklist.as_ref()?;
        let streaming = self.session_streaming(sid);
        let todos: &[TodoItem] = self.chats.get(sid).map(|c| c.todos.as_slice()).unwrap_or(&[]);
        let turn = your_turn(c, streaming).is_some();

        let panel = if is_note_only(c) {
            if handoff_did(c).is_none() && next_for_user(c).is_none() {
                return None;
            }
            self.note_panel(sid, c, streaming)
        } else {
            let open = self.checklist.expanded.contains(sid);
            let mut panel = div().flex().flex_col().child(self.strip_head(sid, c, streaming, todos, open, cx));
            if open {
                panel = panel.child(self.strip_body(sid, c, streaming, todos, cx));
            }
            panel
        };

        Some(
            div()
                .flex_none()
                .w_full()
                .flex()
                .justify_center()
                .child(
                    div().w_full().min_w_0().max_w(px(864.)).px(px(16.)).pt(px(10.)).pb(px(6.)).child(
                        panel
                            .id(SharedString::from(format!("checklist-{sid}")))
                            .w_full()
                            .rounded(px(10.))
                            .overflow_hidden()
                            .bg(theme::card_surface())
                            .border_1()
                            .map(|d| {
                                if turn {
                                    d.border_color(theme::alpha(theme::dot_wait(), 0.3))
                                } else {
                                    d.border_color(theme::card_line()).hover(|s| s.border_color(theme::card_line_2()))
                                }
                            }),
                    ),
                )
                .into_any_element(),
        )
    }

    /// A checklist with only a handoff: one line, no stepper.
    fn note_panel(&self, sid: &str, c: &Checklist, streaming: bool) -> Div {
        let did = handoff_did(c).unwrap_or_default().to_owned();
        let next = if streaming { None } else { next_for_user(c).map(str::to_owned) };
        let (glyph, color) = if next.is_some() { (IconName::User, theme::dot_wait()) } else { (IconName::MessageSquare, theme::zinc_500()) };
        div().child(
            div()
                .id(SharedString::from(format!("checklist-note-{sid}")))
                .h(px(34.))
                .pl(px(11.))
                .pr(px(10.))
                .flex()
                .items_center()
                .gap(px(8.))
                .min_w_0()
                .child(glyph_box(16., icon(glyph, 13., color)))
                .when(!did.is_empty(), |d| {
                    d.child(
                        div()
                            .min_w_0()
                            .when(next.is_some(), |d| d.flex_shrink(1.))
                            .when(next.is_none(), |d| d.flex_1())
                            .truncate()
                            .text_size(px(12.5))
                            .text_color(theme::zinc_400())
                            .child(did.clone()),
                    )
                })
                .when_some(next, |d, n| {
                    d.child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.5))
                            .text_color(theme::dot_wait())
                            .child(if did.is_empty() { format!("Your turn: {n}") } else { format!("· Your turn: {n}") }),
                    )
                }),
        )
    }

    /// The collapsed strip: ticket + stepper, then what is happening now.
    fn strip_head(&self, sid: &str, c: &Checklist, streaming: bool, todos: &[TodoItem], open: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let (done, total) = progress(c);
        let mut steps = div().flex_1().min_w_0().overflow_hidden().flex().items_center();
        for (i, s) in c.steps.iter().enumerate() {
            if i > 0 {
                steps = steps.child(div().flex_none().w(px(14.)).h(px(1.)).mx(px(6.)).bg(theme::card_line_2()));
            }
            let (glyph, gcolor) = step_glyph(s);
            let (fg, strong) = match s.status.as_str() {
                "done" => (theme::zinc_500(), false),
                "active" | "waiting" => (theme::ink(), true),
                "skipped" => (theme::zinc_700(), false),
                _ => (theme::zinc_600(), false),
            };
            let glyph = if s.status == "skipped" { IconName::Circle } else { glyph };
            steps = steps.child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .whitespace_nowrap()
                    .text_size(px(11.5))
                    .text_color(fg)
                    .when(strong, |d| d.font_weight(FontWeight::MEDIUM))
                    .child(glyph_box(14., icon(glyph, 11., gcolor)))
                    .child(div().when(s.status == "skipped", |d| d.line_through()).child(short_label(&s.title))),
            );
        }

        let line1 = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .min_w_0()
            .when_some(non_empty(c.ticket.as_deref()), |d, t| {
                d.child(div().flex_none().font_family(theme::FONT_MONO).text_size(px(11.)).text_color(theme::zinc_400()).child(t.to_owned()))
            })
            .child(steps)
            .child(div().flex_none().font_family(theme::FONT_MONO).text_size(px(11.)).text_color(theme::zinc_500()).child(format!("{done}/{total}")))
            .child(glyph_box(14., icon(if open { IconName::ChevronDown } else { IconName::ChevronRight }, 13., theme::zinc_600())));

        let (glyph, text, text_color, sub): (AnyElement, String, Rgba, Option<String>) = match now_line(c, streaming, todos) {
            Now::YourTurn(ask) => (icon(IconName::User, 13., theme::dot_wait()).into_any_element(), format!("Your turn: {ask}"), theme::dot_wait(), None),
            Now::Working(what) => (crate::chat::tool_spinner(SharedString::from(format!("checklist-spin-{sid}"))).into_any_element(), what, theme::ink(), None),
            Now::Finished(did) => (icon(IconName::Check, 13., theme::dot_run()).into_any_element(), "Ticket finished".to_owned(), theme::ink(), did),
            Now::Idle { did, next } => (icon(IconName::CirclePause, 13., theme::zinc_500()).into_any_element(), did, theme::zinc_400(), next),
        };
        let line2 = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .min_w_0()
            .pt(px(6.))
            .border_t_1()
            .border_color(theme::card_line())
            .child(glyph_box(16., glyph))
            .child(div().min_w_0().truncate().text_size(px(12.5)).text_color(text_color).child(text))
            .when_some(sub, |d, s| {
                d.child(div().flex_1().min_w_0().truncate().font_family(theme::FONT_MONO).text_size(px(11.5)).text_color(theme::zinc_500()).child(s))
            });

        let toggle_id = sid.to_owned();
        div()
            .id(SharedString::from(format!("checklist-head-{sid}")))
            .cursor_pointer()
            .pt(px(8.))
            .pb(px(8.))
            .pl(px(11.))
            .pr(px(10.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .on_click(cx.listener(move |this, _, _, cx| this.toggle_checklist(&toggle_id, cx)))
            .child(line1)
            .child(line2)
    }

    /// The expanded sections.
    fn strip_body(&self, sid: &str, c: &Checklist, streaming: bool, todos: &[TodoItem], cx: &mut Context<Self>) -> Stateful<Div> {
        let mut body = div().id(SharedString::from(format!("checklist-body-{sid}"))).max_h(px(460.)).overflow_y_scroll().flex().flex_col();

        // Where you left off.
        let did = handoff_did(c);
        if !c.goal.trim().is_empty() || did.is_some() {
            let mut recap = div().mx(px(6.)).mb(px(2.)).flex().flex_col().text_size(px(12.5)).line_height(px(20.)).text_color(theme::zinc_300());
            if !c.goal.trim().is_empty() {
                recap = recap.child(labelled("You asked:", c.goal.trim()));
            }
            if let Some(d) = did {
                recap = recap.child(labelled("Last update:", d));
            }
            if let Some(n) = next_for_user(c) {
                recap = recap.child(
                    div()
                        .mt(px(6.))
                        .px(px(9.))
                        .py(px(7.))
                        .rounded(px(7.))
                        .bg(theme::alpha(theme::dot_wait(), 0.07))
                        .flex()
                        .items_start()
                        .gap(px(8.))
                        .text_color(theme::zinc_200())
                        .child(div().pt(px(3.)).flex_none().child(icon(IconName::User, 13., theme::dot_wait())))
                        .child(div().flex_1().min_w_0().child(n.to_owned())),
                );
            }
            body = body.child(section("Where you left off", None).child(recap));
        }

        // To finish.
        let (done, total) = progress(c);
        let title = match non_empty(c.ticket.as_deref()) {
            Some(t) => format!("To finish {t}"),
            None => "To finish this".to_owned(),
        };
        let mut finish = section(&title, Some(format!("{done} of {total}")));

        if let Some(ch) = c.last_change.as_ref().filter(|ch| !ch.summary.trim().is_empty()) {
            let who = if ch.by == "user" { "You" } else { "Agent" };
            let age = crate::tree::format_age(ch.at, now_ms());
            let when = match age.as_str() {
                "" => String::new(),
                "now" => " just now".to_owned(),
                a => format!(" {a} ago"),
            };
            let can_undo = ch.can_undo && ch.by == "agent";
            let undo_sid = sid.to_owned();
            finish = finish.child(
                div()
                    .mx(px(6.))
                    .mb(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .text_size(px(11.5))
                    .text_color(theme::zinc_400())
                    .child(div().size(px(6.)).flex_none().rounded_full().bg(theme::card_violet()))
                    .child(div().flex_1().min_w_0().truncate().child(format!("{who} changed the plan{when}: {}", ch.summary.trim())))
                    .when(can_undo, |d| {
                        d.child(
                            div()
                                .id(SharedString::from(format!("checklist-undo-{sid}")))
                                .flex_none()
                                .text_color(theme::zinc_600())
                                .cursor_pointer()
                                .hover(|s| s.text_color(theme::zinc_300()))
                                .on_click(cx.listener(move |this, _, _, cx| this.send_checklist_op(&undo_sid, json!({"op": "undo"}), cx)))
                                .child("Undo"),
                        )
                    }),
            );
        }

        for s in &c.steps {
            finish = finish.child(self.step_row(sid, s, streaming, cx));
        }

        // Add a step.
        let adding = self.checklist.adding.as_ref().filter(|a| a.session_id == sid);
        finish = finish.child(match adding {
            Some(a) => div()
                .id(SharedString::from(format!("checklist-add-input-{sid}")))
                .h(px(28.))
                .px(px(6.))
                .flex()
                .items_center()
                .gap(px(9.))
                .rounded(px(6.))
                .bg(theme::card_surface_2())
                .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                    if ev.keystroke.key == "escape" {
                        this.checklist.adding = None;
                        cx.stop_propagation();
                        cx.notify();
                    }
                }))
                .child(glyph_box(16., icon(IconName::Plus, 13., theme::zinc_500())))
                .child(div().flex_1().min_w_0().child(Input::new(&a.input).appearance(false).text_size(px(12.5))))
                .into_any_element(),
            None => {
                let add_sid = sid.to_owned();
                div()
                    .id(SharedString::from(format!("checklist-add-{sid}")))
                    .h(px(26.))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(6.))
                    .text_size(px(12.))
                    .text_color(theme::zinc_600())
                    .cursor_pointer()
                    .hover(|s| s.text_color(theme::zinc_400()).bg(theme::card_surface_2()))
                    .on_click(cx.listener(move |this, _, window, cx| this.start_add_step(add_sid.clone(), window, cx)))
                    .child(glyph_box(16., icon(IconName::Plus, 13., theme::zinc_600())))
                    .child("Add a step")
                    .into_any_element()
            }
        });
        body = body.child(finish);

        // Agent is on.
        if !todos.is_empty() {
            let mut list = section("Agent is on", None);
            for (i, t) in todos.iter().enumerate() {
                let (glyph, fg, bg): (AnyElement, Rgba, Option<Rgba>) = match t.status.as_str() {
                    "completed" => (icon(IconName::Check, 13., theme::dot_run()).into_any_element(), theme::zinc_500(), None),
                    "in_progress" if streaming => (
                        crate::chat::tool_spinner(SharedString::from(format!("checklist-todo-spin-{sid}-{i}"))).into_any_element(),
                        theme::ink(),
                        Some(theme::alpha(teal(), 0.06)),
                    ),
                    "in_progress" => (icon(IconName::CircleDot, 13., teal()).into_any_element(), theme::ink(), Some(theme::alpha(teal(), 0.06))),
                    _ => (icon(IconName::Circle, 13., theme::zinc_700()).into_any_element(), theme::zinc_400(), None),
                };
                list = list.child(
                    div()
                        .min_h(px(24.))
                        .px(px(6.))
                        .flex()
                        .items_center()
                        .gap(px(9.))
                        .rounded(px(6.))
                        .text_size(px(12.))
                        .text_color(fg)
                        .when_some(bg, |d, bg| d.bg(bg))
                        .child(glyph_box(16., glyph))
                        .child(div().flex_1().min_w_0().truncate().child(t.content.clone())),
                );
            }
            body = body.child(list);
        }
        body
    }

    /// One step of "To finish".
    fn step_row(&self, sid: &str, s: &ChecklistStep, streaming: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let skipped = s.status == "skipped";
        let mine = s.owner == "user";
        let clickable = mine || !skipped;
        let (fg, bg) = match s.status.as_str() {
            "done" => (theme::zinc_500(), None),
            "active" => (theme::ink(), Some(theme::alpha(teal(), 0.06))),
            "waiting" => (theme::ink(), Some(theme::alpha(theme::dot_wait(), 0.07))),
            "skipped" => (theme::zinc_600(), None),
            _ => (theme::zinc_400(), None),
        };
        let glyph: AnyElement = if s.status == "active" && streaming {
            crate::chat::tool_spinner(SharedString::from(format!("checklist-step-spin-{sid}-{}", s.id))).into_any_element()
        } else {
            let (g, color) = step_glyph(s);
            icon(g, 13., color).into_any_element()
        };
        let reason = non_empty(s.reason.as_deref()).map(str::to_owned);
        let right = match s.status.as_str() {
            "done" => non_empty(s.evidence.as_deref()),
            "waiting" => non_empty(s.ask.as_deref()).or(Some("waiting on you")),
            _ => None,
        }
        .map(str::to_owned);
        let tall = reason.is_some();
        let toggle_sid = sid.to_owned();
        let step_id = s.id.clone();

        div()
            .id(SharedString::from(format!("checklist-step-{sid}-{}", s.id)))
            .min_h(px(28.))
            .px(px(6.))
            .flex()
            .gap(px(9.))
            .rounded(px(6.))
            .text_size(px(12.5))
            .text_color(fg)
            .when_some(bg, |d, bg| d.bg(bg))
            .map(|d| if tall { d.items_start().pt(px(5.)) } else { d.items_center() })
            .when(clickable, |d| {
                d.cursor_pointer()
                    .when(bg.is_none(), |d| d.hover(|st| st.bg(theme::card_surface_2())))
                    .on_click(cx.listener(move |this, _, _, cx| this.send_checklist_op(&toggle_sid, json!({"op": "toggle", "step": step_id}), cx)))
            })
            .child(glyph_box(16., glyph).when(tall, |d| d.mt(px(2.))))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().min_w_0().truncate().when(skipped, |d| d.line_through()).child(s.title.clone()))
                    .when_some(reason, |d, r| d.child(div().mt(px(-2.)).pb(px(5.)).text_size(px(11.)).text_color(theme::zinc_500()).child(r))),
            )
            .when(s.added_by == "agent" && !skipped, |d| {
                d.child(tag("agent added", theme::card_violet(), theme::alpha(theme::card_violet(), 0.35), Some(theme::alpha(theme::card_violet(), 0.08))))
            })
            .when(skipped, |d| d.child(tag("skipped", theme::zinc_500(), theme::card_line_2(), None)))
            .when(mine && !skipped, |d| {
                d.child(
                    div()
                        .flex_none()
                        .px(px(5.))
                        .py(px(1.))
                        .rounded(px(4.))
                        .bg(theme::alpha(theme::dot_wait(), 0.12))
                        .text_size(px(10.))
                        .text_color(theme::dot_wait())
                        .child("you"),
                )
            })
            .when_some(right, |d, r| {
                d.child(
                    div()
                        .flex_none()
                        .max_w(px(220.))
                        .truncate()
                        .font_family(theme::FONT_MONO)
                        .text_size(px(10.5))
                        .text_color(theme::zinc_600())
                        .child(r),
                )
            })
    }

    pub(crate) fn toggle_checklist(&mut self, sid: &str, cx: &mut Context<Self>) {
        if !self.checklist.expanded.remove(sid) {
            self.checklist.expanded.insert(sid.to_owned());
        } else if self.checklist.adding.as_ref().is_some_and(|a| a.session_id == sid) {
            self.checklist.adding = None;
        }
        cx.notify();
    }

    fn start_add_step(&mut self, session_id: String, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("New step"));
        let sub = cx.subscribe_in(&input, window, |this, _, ev: &InputEvent, _window, cx| match ev {
            InputEvent::PressEnter { .. } => this.commit_add_step(cx),
            InputEvent::Blur => {
                this.checklist.adding = None;
                cx.notify();
            }
            _ => {}
        });
        input.update(cx, |s, cx| s.focus(window, cx));
        self.checklist.adding = Some(AddStep { session_id, input, _sub: sub });
        cx.notify();
    }

    fn commit_add_step(&mut self, cx: &mut Context<Self>) {
        let Some(a) = self.checklist.adding.take() else { return };
        let title = a.input.read(cx).value().trim().to_owned();
        if !title.is_empty() {
            self.send_checklist_op(&a.session_id, json!({"op": "add", "title": title}), cx);
        }
        cx.notify();
    }

    /// `POST /sessions/:id/checklist/edit`. The reply's checklist is shown at once;
    /// the session list the bridge re-broadcasts confirms it.
    pub(crate) fn send_checklist_op(&mut self, sid: &str, op: Value, cx: &mut Context<Self>) {
        let port = self.port_for(sid);
        let id = sid.to_owned();
        cx.spawn(async move |this, cx| {
            let req_id = id.clone();
            let res = cx.background_executor().spawn(async move { api::checklist_op(port, &req_id, &op) }).await;
            match res {
                Ok(Some(checklist)) => {
                    let _ = this.update(cx, |this, cx| {
                        if let Some(s) = this.sessions.iter_mut().find(|s| s.id == id) {
                            s.checklist = Some(checklist);
                        }
                        this.rebuild_sections();
                        cx.notify();
                    });
                }
                Ok(None) => {}
                Err(e) => eprintln!("codiby: checklist {id}: {e}"),
            }
        })
        .detach();
    }

    /// Progress pips for a sidebar row (skipped steps left out).
    pub(crate) fn checklist_pips(c: &Checklist) -> Option<Div> {
        if is_note_only(c) {
            return None;
        }
        let mut pips = div().flex_none().flex().items_center().gap(px(2.));
        for s in c.steps.iter().filter(|s| s.status != "skipped") {
            let color = match s.status.as_str() {
                "done" => theme::zinc_500(),
                "active" => teal(),
                "waiting" => theme::dot_wait(),
                _ => theme::zinc_700(),
            };
            pips = pips.child(div().size(px(5.)).rounded_full().bg(color));
        }
        Some(pips)
    }

    /// The second line of a sidebar row.
    pub(crate) fn checklist_row_line(c: &Checklist, streaming: bool) -> Option<Div> {
        let line = row_line(c, streaming)?;
        let (lead, lead_color, rest) = match line {
            RowLine::YourTurn(what) => ("Your turn".to_owned(), theme::dot_wait(), format!(" · {what}")),
            RowLine::Done => ("Done".to_owned(), theme::zinc_500(), String::new()),
            RowLine::Progress { lead, rest } => (lead, theme::zinc_500(), rest),
            RowLine::Note(text) => (String::new(), theme::zinc_600(), text),
        };
        Some(
            div()
                .w_full()
                .min_w_0()
                .pl(px(15.))
                .flex()
                .items_center()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_size(px(11.))
                .font_weight(FontWeight::NORMAL)
                .text_color(theme::zinc_600())
                .when(!lead.is_empty(), |d| d.child(div().flex_none().max_w(relative(0.7)).truncate().text_color(lead_color).child(lead)))
                .when(!rest.is_empty(), |d| d.child(div().flex_1().min_w_0().truncate().child(rest))),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn checklist(v: Value) -> Checklist {
        serde_json::from_value(v).unwrap()
    }

    fn sample() -> Checklist {
        checklist(json!({
            "goal": "Add currency and tax rate to the billing CSV export.",
            "ticket": "FEAT-F90",
            "steps": [
                {"id": "s1", "title": "Implement the change", "owner": "agent", "status": "done", "evidence": "3 files · +84 −12", "added_by": "template"},
                {"id": "s2", "title": "Tests pass", "owner": "agent", "status": "active", "added_by": "template"},
                {"id": "s3", "title": "Backfill tax_rate on old invoices", "owner": "agent", "status": "todo", "added_by": "agent", "reason": "Old rows have no tax_rate"},
                {"id": "s4", "title": "QA on staging", "owner": "user", "status": "skipped", "added_by": "template"},
            ],
            "handoff": {"did": "Added both columns.", "next_for_user": null, "at": 1, "source": "agent"},
            "last_change": {"at": 1, "by": "agent", "summary": "Added a backfill step, skipped QA", "can_undo": true},
            "updated_at": 1
        }))
    }

    #[::core::prelude::v1::test]
    fn parses_the_bridge_shape_and_tolerates_gaps() {
        let c = sample();
        assert_eq!(c.ticket.as_deref(), Some("FEAT-F90"));
        assert_eq!(c.steps.len(), 4);
        assert!(c.last_change.as_ref().unwrap().can_undo);
        let sparse = checklist(json!({"steps": [{"id": "x", "title": "T", "status": "todo", "signal": "weird", "unknown": 1}], "handoff": null}));
        assert_eq!(sparse.steps[0].signal, None);
        assert!(sparse.handoff.is_none());
        let s: crate::api::SessionInfo = serde_json::from_value(json!({"id": "a", "name": "n", "checklist": null})).unwrap();
        assert!(s.checklist.is_none());
        let s: crate::api::SessionInfo = serde_json::from_value(json!({"id": "a", "name": "n", "checklist": 3})).unwrap();
        assert!(s.checklist.is_none(), "a malformed checklist must not drop the session");
    }

    #[::core::prelude::v1::test]
    fn progress_leaves_skipped_steps_out() {
        assert_eq!(progress(&sample()), (1, 3));
        assert!(!is_finished(&sample()));
    }

    #[::core::prelude::v1::test]
    fn short_labels_fit_one_line() {
        assert_eq!(short_label("Tests pass"), "Tests pass");
        assert_eq!(short_label("Backfill tax_rate on old invoices"), "Backfill tax_…");
        assert!(short_label("Backfill tax_rate on old invoices").chars().count() <= SHORT_LABEL);
    }

    #[::core::prelude::v1::test]
    fn now_line_prefers_the_users_turn_then_the_live_todo() {
        let mut c = sample();
        let todos = vec![TodoItem { content: "Update the tests".into(), status: "in_progress".into(), active_form: Some("Updating the tests".into()) }];
        assert_eq!(now_line(&c, true, &todos), Now::Working("Updating the tests".into()));
        assert_eq!(now_line(&c, true, &[]), Now::Working("Tests pass".into()));
        assert_eq!(now_line(&c, false, &[]), Now::Idle { did: "Added both columns.".into(), next: None });
        c.steps[2].status = "waiting".into();
        c.steps[2].ask = Some("Approve the migration".into());
        assert_eq!(now_line(&c, true, &todos), Now::YourTurn("Approve the migration".into()));
    }

    #[::core::prelude::v1::test]
    fn next_for_user_is_the_users_turn_only_while_idle() {
        let mut c = sample();
        c.handoff.as_mut().unwrap().next_for_user = Some("Review PR #412".into());
        assert_eq!(now_line(&c, false, &[]), Now::YourTurn("Review PR #412".into()));
        assert!(matches!(now_line(&c, true, &[]), Now::Working(_)));
        assert_eq!(row_line(&c, false), Some(RowLine::YourTurn("Review PR #412".into())));
        assert!(matches!(row_line(&c, true), Some(RowLine::Progress { .. })));
    }

    #[::core::prelude::v1::test]
    fn finished_checklists_say_so() {
        let mut c = sample();
        for s in &mut c.steps {
            if s.status != "skipped" {
                s.status = "done".into();
            }
        }
        assert!(is_finished(&c));
        assert_eq!(now_line(&c, false, &[]), Now::Finished(Some("Added both columns.".into())));
        assert_eq!(row_line(&c, false), Some(RowLine::Done));
    }

    #[::core::prelude::v1::test]
    fn sidebar_line_names_the_active_and_next_steps() {
        let c = sample();
        assert_eq!(
            row_line(&c, true),
            Some(RowLine::Progress { lead: "Tests pass".into(), rest: " · next Backfill tax_rate on old invoices".into() })
        );
    }

    #[::core::prelude::v1::test]
    fn a_note_only_checklist_shows_just_the_handoff() {
        let c = checklist(json!({"goal": "", "steps": [], "handoff": {"did": "Answered the question.", "next_for_user": null, "at": 1, "source": "agent"}}));
        assert!(is_note_only(&c));
        assert_eq!(row_line(&c, false), Some(RowLine::Note("Answered the question.".into())));
        let c = checklist(json!({"goal": "", "steps": [], "handoff": {"did": "Answered.", "next_for_user": "Pick a name", "at": 1, "source": "agent"}}));
        assert_eq!(row_line(&c, false), Some(RowLine::YourTurn("Pick a name".into())));
        assert!(CodibyApp::checklist_pips(&c).is_none());
    }
}
