//! Tool permission prompts: the card at the end of the thread in
//! `ChatApp.tsx` (`permRequest`), answered with `permission_response`.
//! `AskUserQuestion` arrives the same way and is answered by picking options.

use std::collections::HashMap;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};

use crate::app::CodibyApp;
use crate::theme;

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
                let _ = crate::api::send_json(port, "PATCH", &format!("/sessions/{sid}"), &json!({"permissionMode": mode}));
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
                card = card.child(
                    div()
                        .flex()
                        .gap(px(4.))
                        .child(div().flex_1().min_w_0().child(code_box(old.to_owned(), red_400())))
                        .child(div().flex_1().min_w_0().child(code_box(new.to_owned(), green_400()))),
                );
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

#[cfg(test)]
mod tests {
    use super::PermRequest;
    use serde_json::json;

    #[test]
    fn parses_request() {
        let r = PermRequest::parse(&json!({"requestId": "r1", "toolName": "Bash", "input": {"command": "ls"}})).unwrap();
        assert_eq!((r.request_id.as_str(), r.tool_name.as_str()), ("r1", "Bash"));
        assert_eq!(r.input["command"], "ls");
        assert!(PermRequest::parse(&json!({"toolName": "Bash"})).is_none());
    }
}
