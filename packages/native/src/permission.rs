//! Tool permission prompts: the card at the end of the thread in
//! `ChatApp.tsx` (`permRequest`), answered with `permission_response`.
//! `AskUserQuestion` arrives the same way and is answered by picking options.

use std::collections::HashMap;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};

use gpui_kit::assets::IconName;
use crate::app::CodibyApp;
use crate::theme;
use crate::ui::icon;

// Tailwind v4 accents; the light theme shifts them like global.css does.
fn green_400() -> Rgba { theme::green_400() }
fn red_400() -> Rgba { theme::red_400() }
fn amber_400() -> Rgba { theme::amber_400() }
fn violet_400() -> Rgba { theme::rgb(0xa684ff) }
fn violet_300() -> Rgba { theme::rgb(0xc4b4ff) }

/// A pending `PermissionRequest` plus the answers picked so far.
#[derive(Clone, Debug)]
pub(crate) struct PermRequest {
    pub request_id: String,
    pub tool_name: String,
    pub description: Option<String>,
    pub input: Value,
    /// Question index → chosen label (`AskUserQuestion`).
    pub picks: HashMap<usize, String>,
}

impl PermRequest {
    pub fn parse(v: &Value) -> Option<Self> {
        Some(Self {
            request_id: v.get("requestId")?.as_str()?.to_owned(),
            tool_name: v.get("toolName").and_then(Value::as_str).unwrap_or_default().to_owned(),
            description: v.get("description").and_then(Value::as_str).map(str::to_owned),
            input: v.get("input").cloned().unwrap_or(Value::Null),
            picks: HashMap::new(),
        })
    }
}

impl CodibyApp {
    /// `permission_request` / `permission_cancelled`. Returns whether it claimed `kind`.
    pub(crate) fn on_permission_frame(&mut self, kind: &str, frame: &Value) -> bool {
        let sid = frame.get("sessionId").and_then(Value::as_str).unwrap_or_default().to_owned();
        match kind {
            "permission_request" => {
                let req = frame.get("request").and_then(PermRequest::parse);
                self.chats.entry(sid).or_default().perm_request = req;
                true
            }
            "permission_cancelled" => {
                let rid = frame.get("requestId").and_then(Value::as_str).unwrap_or_default();
                if let Some(c) = self.chats.get_mut(&sid) {
                    if c.perm_request.as_ref().is_some_and(|r| r.request_id == rid) {
                        c.perm_request = None;
                    }
                }
                true
            }
            _ => false,
        }
    }

    fn respond_permission(&mut self, sid: &str, allow: bool, updated_input: Option<Value>, mode: Option<&str>) {
        let Some(req) = self.chats.get_mut(sid).and_then(|c| c.perm_request.take()) else { return };
        let mut frame = json!({"type": "permission_response", "sessionId": sid, "requestId": req.request_id, "allow": allow});
        if let Some(u) = updated_input {
            frame["updatedInput"] = u;
        }
        self.client_for(sid).send(frame);
        if let Some(mode) = mode {
            self.client_for(sid).send(json!({"type": "set_permission_mode", "sessionId": sid, "mode": mode}));
            if let Some(s) = self.sessions.iter_mut().find(|s| s.id == sid) {
                s.permission_mode = mode.to_owned();
            }
            let (port, sid, mode) = (self.port_for(sid), sid.to_owned(), mode.to_owned());
            std::thread::spawn(move || {
                let _ = crate::api::send_json(port, "POST", &format!("/sessions/{sid}/update"), &json!({"permissionMode": mode}));
            });
        }
    }

    pub(crate) fn render_permission(&self, sid: &str, req: &PermRequest, cx: &mut Context<Self>) -> AnyElement {
        let input = &req.input;
        let s = |k: &str| input.get(k).and_then(Value::as_str);
        let is_ask = req.tool_name == "AskUserQuestion";
        let is_plan = req.tool_name == "ExitPlanMode";
        let file_path = s("file_path");

        let mut card = div()
            .py(px(4.))
            .pl(px(12.))
            .ml(px(4.))
            .border_l_2()
            .border_color(if is_ask { violet_400().opacity(0.5) } else { amber_400().opacity(0.5) })
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .font_family(theme::FONT_MONO)
                            .text_size(px(11.))
                            .text_color(violet_400())
                            .child(if is_ask { "Question".to_owned() } else { req.tool_name.clone() }),
                    )
                    .when(!is_ask, |d| {
                        d.child(
                            div()
                                .text_size(px(10.))
                                .px(px(6.))
                                .py(px(2.))
                                .rounded(px(4.))
                                .bg(amber_400().opacity(0.1))
                                .text_color(amber_400())
                                .child("permission required"),
                        )
                    }),
            );
        if let Some(fp) = file_path {
            card = card.child(div().font_family(theme::FONT_MONO).text_size(px(11.)).text_color(theme::zinc_500()).truncate().child(fp.to_owned()));
        } else if let Some(d) = &req.description {
            card = card.child(div().text_size(px(12.)).text_color(theme::zinc_400()).child(d.clone()));
        }

        let code_box = |text: String, color: Rgba| {
            div()
                .max_h(px(300.))
                .overflow_hidden()
                .rounded(px(4.))
                .border_1()
                .border_color(theme::border())
                .bg(theme::rgb(0x0d0d0d))
                .px(px(12.))
                .py(px(8.))
                .font_family(theme::FONT_MONO)
                .text_size(px(12.))
                .line_height(px(17.))
                .text_color(color)
                .child(text)
        };
        match (req.tool_name.as_str(), s("old_string"), s("new_string"), s("command"), s("content")) {
            ("Edit", Some(old), Some(new), _, _) => {
                card = card.child(crate::diff_view::render(old, new, 360.));
            }
            ("Bash", _, _, Some(cmd), _) => {
                card = card.child(code_box(format!("$ {cmd}"), green_400()));
            }
            ("Write", _, _, _, Some(content)) => {
                card = card.child(code_box(content.to_owned(), theme::zinc_300()));
            }
            _ if is_plan => {
                let first = s("plan").and_then(|p| p.lines().find(|l| !l.trim().is_empty())).unwrap_or("No plan content");
                card = card.child(
                    div()
                        .rounded(px(4.))
                        .border_1()
                        .border_color(violet_400().opacity(0.3))
                        .bg(violet_400().opacity(0.05))
                        .px(px(12.))
                        .py(px(8.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .text_size(px(11.))
                        .child(div().text_size(px(10.)).text_color(violet_400()).child("◆"))
                        .child(div().font_weight(FontWeight::SEMIBOLD).text_color(violet_300()).child("PLAN"))
                        .child(div().min_w_0().truncate().text_color(theme::zinc_500()).child(first.chars().take(80).collect::<String>())),
                );
            }
            _ if is_ask => {
                card = card.child(self.render_questions(sid, req, cx));
            }
            _ => {
                let pretty = serde_json::to_string_pretty(input).unwrap_or_default();
                card = card.child(
                    div()
                        .max_h(px(160.))
                        .overflow_hidden()
                        .font_family(theme::FONT_MONO)
                        .text_size(px(11.))
                        .line_height(px(14.))
                        .text_color(theme::zinc_500())
                        .child(pretty),
                );
            }
        }

        if !is_ask {
            let button = |id: &str, label: &'static str, color: Rgba| {
                div()
                    .id(SharedString::from(format!("perm-{id}-{}", req.request_id)))
                    .px(px(12.))
                    .py(px(4.))
                    .rounded(px(4.))
                    .text_size(px(12.))
                    .bg(color.opacity(0.15))
                    .text_color(color)
                    .hover(move |st| st.bg(color.opacity(0.25)))
                    .cursor_pointer()
                    .child(label)
            };
            let (a, b, c, d) = (sid.to_owned(), sid.to_owned(), sid.to_owned(), sid.to_owned());
            let mut row = div().flex().items_center().gap(px(8.)).child(button("allow", "Allow", green_400()).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.respond_permission(&a, true, None, None);
                    cx.notify();
                },
            )));
            if is_plan {
                row = row
                    .child(button("accept", "Approve & Accept Edits", violet_400()).on_click(cx.listener(move |this, _, _, cx| {
                        this.respond_permission(&b, true, None, Some("acceptEdits"));
                        cx.notify();
                    })))
                    .child(button("bypass", "Approve & Bypass", amber_400()).on_click(cx.listener(move |this, _, _, cx| {
                        this.respond_permission(&c, true, None, Some("bypassPermissions"));
                        cx.notify();
                    })));
            }
            row = row.child(button("deny", "Deny", red_400()).on_click(cx.listener(move |this, _, _, cx| {
                this.respond_permission(&d, false, None, None);
                cx.notify();
            })));
            card = card.child(row);
        }
        card.into_any_element()
    }

    /// `AskUserQuestionForm`: one pick per question; a single question submits
    /// on click, several wait for Submit. Answers are keyed by question text.
    fn render_questions(&self, sid: &str, req: &PermRequest, cx: &mut Context<Self>) -> AnyElement {
        let questions = req.input.get("questions").and_then(Value::as_array).cloned().unwrap_or_default();
        let single = questions.len() == 1;
        let mut col = div().flex().flex_col().gap(px(12.)).mb(px(8.));
        for (qi, q) in questions.iter().enumerate() {
            let text = q.get("question").and_then(Value::as_str).unwrap_or_default().to_owned();
            let mut block = div().flex().flex_col().gap(px(6.));
            if let Some(h) = q.get("header").and_then(Value::as_str) {
                block = block.child(div().text_size(px(10.)).font_weight(FontWeight::SEMIBOLD).text_color(violet_300()).child(h.to_uppercase()));
            }
            block = block.child(div().text_size(px(13.)).text_color(theme::zinc_200()).child(text));
            let options = q.get("options").and_then(Value::as_array).cloned().unwrap_or_default();
            for (oi, o) in options.iter().enumerate() {
                let label = o.get("label").and_then(Value::as_str).unwrap_or_default().to_owned();
                let selected = req.picks.get(&qi) == Some(&label);
                let sid = sid.to_owned();
                let pick = label.clone();
                block = block.child(
                    div()
                        .id(SharedString::from(format!("ask-{}-{qi}-{oi}", req.request_id)))
                        .px(px(10.))
                        .py(px(6.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(if selected { violet_400().opacity(0.6) } else { theme::border() })
                        .when(selected, |d| d.bg(violet_400().opacity(0.1)))
                        .hover(|st| st.bg(theme::surface_light()))
                        .cursor_pointer()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(div().text_size(px(12.)).text_color(theme::zinc_200()).child(label))
                        .when_some(o.get("description").and_then(Value::as_str), |d, desc| {
                            d.child(div().text_size(px(11.)).text_color(theme::zinc_500()).child(desc.to_owned()))
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.pick_answer(&sid, qi, pick.clone(), single);
                            cx.notify();
                        })),
                );
            }
            col = col.child(block);
        }
        if !single {
            let all = (0..questions.len()).all(|i| req.picks.contains_key(&i));
            let sid = sid.to_owned();
            col = col.child(
                div()
                    .id(SharedString::from(format!("ask-submit-{}", req.request_id)))
                    .w(px(80.))
                    .px(px(12.))
                    .py(px(4.))
                    .rounded(px(4.))
                    .text_size(px(12.))
                    .bg(violet_400().opacity(if all { 0.2 } else { 0.08 }))
                    .text_color(if all { violet_300() } else { theme::zinc_600() })
                    .when(all, |d| d.cursor_pointer())
                    .child("Submit")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.submit_answers(&sid);
                        cx.notify();
                    })),
            );
        }
        col.into_any_element()
    }

    fn pick_answer(&mut self, sid: &str, qi: usize, label: String, submit: bool) {
        if let Some(req) = self.chats.get_mut(sid).and_then(|c| c.perm_request.as_mut()) {
            req.picks.insert(qi, label);
        }
        if submit {
            self.submit_answers(sid);
        }
    }

    fn submit_answers(&mut self, sid: &str) {
        let Some(req) = self.chats.get(sid).and_then(|c| c.perm_request.clone()) else { return };
        let questions = req.input.get("questions").and_then(Value::as_array).cloned().unwrap_or_default();
        if !(0..questions.len()).all(|i| req.picks.contains_key(&i)) {
            return;
        }
        let mut answers = serde_json::Map::new();
        for (i, q) in questions.iter().enumerate() {
            if let (Some(text), Some(pick)) = (q.get("question").and_then(Value::as_str), req.picks.get(&i)) {
                answers.insert(text.to_owned(), Value::from(pick.as_str()));
            }
        }
        let mut updated = req.input.clone();
        updated["answers"] = Value::Object(answers);
        self.respond_permission(sid, true, Some(updated), None);
    }
}

/// The answer to each question, in order, read from the call's result: the
/// bridge writes `{"answers": {question: answer}}`, Claude a sentence with
/// `"question"="answer"` pairs. A question left unanswered gives `None`.
fn answers(questions: &[Value], result: &str) -> Vec<Option<String>> {
    let texts: Vec<&str> = questions.iter().map(|q| q.get("question").and_then(Value::as_str).unwrap_or_default()).collect();
    if let Some(map) = serde_json::from_str::<Value>(result).ok().and_then(|v| v.get("answers").cloned()) {
        return texts
            .iter()
            .map(|t| match map.get(*t)? {
                Value::String(s) => Some(s.clone()),
                Value::Array(a) => Some(a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")),
                _ => None,
            })
            .collect();
    }
    let marks: Vec<String> = texts.iter().map(|t| format!("\"{t}\"=\"")).collect();
    marks
        .iter()
        .map(|mark| {
            let rest = &result[result.find(mark.as_str())? + mark.len()..];
            // The answer may be free text with quotes in it, so it ends where
            // what follows it begins, not at the first quote.
            let end = marks
                .iter()
                .filter_map(|m| rest.find(&format!("\", {m}")))
                .chain(rest.find("\". You can now"))
                .chain(rest.find("\" selected preview:"))
                .chain(rest.find("\" user notes:"))
                .min()
                .or_else(|| rest.rfind('"'))?;
            Some(rest[..end].to_owned())
        })
        .collect()
}

/// Which of `labels` an answer picked, and what it says besides them (a typed
/// answer). Several picks come joined with commas.
fn split_answer(answer: &str, labels: &[&str], multi: bool) -> (Vec<bool>, Option<String>) {
    if let Some(i) = labels.iter().position(|l| *l == answer) {
        return ((0..labels.len()).map(|k| k == i).collect(), None);
    }
    let mut picked = vec![false; labels.len()];
    let mut rest = format!(", {answer}, ");
    if multi {
        for (i, l) in labels.iter().enumerate().filter(|(_, l)| !l.is_empty()) {
            let piece = format!(", {l}, ");
            if rest.contains(&piece) {
                picked[i] = true;
                rest = rest.replacen(&piece, ", ", 1);
            }
        }
    }
    let rest = rest.trim_matches([',', ' ']).to_owned();
    (picked, (!rest.is_empty()).then_some(rest))
}

/// An `AskUserQuestion` call in the thread: one line with what was answered,
/// and on click every question with its options, the chosen ones marked.
/// `None` when the input is not a list of questions.
pub(crate) fn question_row(
    id: &str,
    input: Option<&Value>,
    result: Option<(String, bool)>,
    open: bool,
    toggle: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Option<AnyElement> {
    let questions = input?.get("questions")?.as_array().filter(|q| !q.is_empty())?;
    let (text, failed) = result.unwrap_or_default();
    let given = if failed { vec![None; questions.len()] } else { answers(questions, &text) };
    let field = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default().to_owned();

    let summary = given.iter().flatten().cloned().collect::<Vec<_>>().join(" · ");
    let answered = !summary.is_empty();
    let title = match questions.as_slice() {
        [q] if !field(q, "header").is_empty() => field(q, "header"),
        [_] => "Question".to_owned(),
        many => format!("{} questions", many.len()),
    };
    let row = div()
        .id(SharedString::from(format!("question-{id}")))
        .w_full()
        .py(px(3.))
        .flex()
        .items_center()
        .gap(px(6.))
        .text_size(px(12.))
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(toggle)
        .child(icon(if open { IconName::ChevronDown } else { IconName::ChevronRight }, 12., theme::zinc_600()))
        .child(div().flex_none().font_weight(FontWeight::MEDIUM).text_color(theme::zinc_400()).child(title))
        .when(!open, |d| {
            d.when(answered, |d| d.child(icon(IconName::Check, 12., violet_400()))).child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(if answered { theme::zinc_200() } else { theme::zinc_500() })
                    .child(if answered { summary } else { field(&questions[0], "question") }),
            )
        });
    let mut col = div().w_full().flex().flex_col().child(row);
    if !open {
        return Some(col.into_any_element());
    }

    let mut card = div()
        .ml(px(18.))
        .mt(px(2.))
        .mb(px(4.))
        .p(px(12.))
        .flex()
        .flex_col()
        .gap(px(14.))
        .rounded(px(8.))
        .border_1()
        .border_color(theme::border())
        .bg(theme::surface());
    for (q, answer) in questions.iter().zip(&given) {
        let options = q.get("options").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
        let labels: Vec<&str> = options.iter().map(|o| o.get("label").and_then(Value::as_str).unwrap_or_default()).collect();
        let multi = q.get("multiSelect").and_then(Value::as_bool).unwrap_or(false);
        let (picked, typed) = match answer {
            Some(a) => split_answer(a, &labels, multi),
            None => (vec![false; labels.len()], None),
        };
        let mut block = div().w_full().flex().flex_col().gap(px(6.));
        let header = field(q, "header");
        if questions.len() > 1 && !header.is_empty() {
            block = block.child(div().text_size(px(10.)).font_weight(FontWeight::SEMIBOLD).text_color(violet_300()).child(header.to_uppercase()));
        }
        block = block.child(div().w_full().mb(px(2.)).text_size(px(13.)).line_height(px(19.)).text_color(theme::zinc_200()).child(field(q, "question")));
        for (o, on) in options.iter().zip(picked) {
            block = block.child(option_row(field(o, "label"), field(o, "description"), on));
        }
        if let Some(t) = typed {
            block = block.child(option_row(t, String::new(), true));
        }
        card = card.child(block);
    }
    // Dismissed, or a result this cannot read: its own words.
    if !answered && !text.trim().is_empty() {
        card = card.child(
            div()
                .w_full()
                .text_size(px(12.))
                .text_color(if failed { theme::red_400() } else { theme::zinc_400() })
                .child(text.trim().chars().take(1000).collect::<String>()),
        );
    }
    col = col.child(card);
    Some(col.into_any_element())
}

fn option_row(label: String, description: String, on: bool) -> Div {
    div()
        .w_full()
        .px(px(10.))
        .py(px(6.))
        .flex()
        .items_start()
        .gap(px(8.))
        .rounded(px(6.))
        .border_1()
        .border_color(if on { violet_400().opacity(0.6) } else { theme::border() })
        .when(on, |d| d.bg(violet_400().opacity(0.1)))
        .child(div().flex_none().w(px(12.)).pt(px(3.)).when(on, |d| d.child(icon(IconName::Check, 12., violet_400()))))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(div().text_size(px(12.)).text_color(if on { theme::zinc_200() } else { theme::zinc_500() }).child(label))
                .when(!description.is_empty(), |d| {
                    d.child(div().text_size(px(11.)).text_color(if on { theme::zinc_400() } else { theme::zinc_600() }).child(description))
                }),
        )
}

#[cfg(test)]
mod tests {
    use super::{PermRequest, answers, split_answer};
    use serde_json::json;

    #[test]
    fn parses_request() {
        let r = PermRequest::parse(&json!({"requestId": "r1", "toolName": "Bash", "input": {"command": "ls"}})).unwrap();
        assert_eq!((r.request_id.as_str(), r.tool_name.as_str()), ("r1", "Bash"));
        assert_eq!(r.input["command"], "ls");
        assert!(PermRequest::parse(&json!({"toolName": "Bash"})).is_none());
    }

    #[test]
    fn answers_are_read_from_both_result_shapes() {
        let qs = [json!({"question": "Push it?"}), json!({"question": "Which \"env\"?"}), json!({"question": "Skipped?"})];
        let want = vec![Some("Yes, all".to_owned()), Some("the \"new\" one, please".to_owned()), None];
        let said = "Your questions have been answered: \"Push it?\"=\"Yes, all\", \"Which \"env\"?\"=\"the \"new\" one, please\". You can now continue with these answers in mind.";
        assert_eq!(answers(&qs, said), want);
        let wire = json!({"answers": {"Push it?": "Yes, all", "Which \"env\"?": "the \"new\" one, please"}}).to_string();
        assert_eq!(answers(&qs, &wire), want);
        assert_eq!(answers(&qs, "The user dismissed it"), vec![None, None, None]);
    }

    #[test]
    fn an_answer_marks_its_options_and_keeps_typed_text() {
        let labels = ["Yes, all", "No", "Later"];
        assert_eq!(split_answer("Yes, all", &labels, false), (vec![true, false, false], None));
        assert_eq!(split_answer("Yes, all, Later", &labels, true), (vec![true, false, true], None));
        assert_eq!(split_answer("No, and call me", &labels, true), (vec![false, true, false], Some("and call me".into())));
        assert_eq!(split_answer("No, wait", &labels, false), (vec![false; 3], Some("No, wait".into())));
    }
}
