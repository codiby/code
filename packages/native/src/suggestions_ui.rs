//! What the agent suggests at the end of a turn, shown above the composer:
//! the "this task looks done" pill (`suggest_archive`) and the "this deserves
//! its own session" card (`suggest_new_session`).
//!
//! Like the web UI (`archive-suggestion.ts`, `new-session-suggestion.ts`),
//! nothing is stored on the bridge: the suggestion is read back out of the
//! transcript, and stands while the tool call is the latest thing in the
//! session and the user hasn't answered it. Answered ids are kept in
//! `~/.codiby/native-suggestions.json` so they stay answered after a restart.

use std::collections::HashSet;
use std::path::PathBuf;

use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};

use crate::api::ChatMessage;
use crate::app::CodibyApp;
use crate::theme;
use crate::ui::icon;

const MAX_ANSWERED: usize = 400;

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ArchiveSuggestion {
    /// The tool call's message id, also the dismissal key.
    pub(crate) id: String,
    pub(crate) reason: String,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct NewSessionSuggestion {
    pub(crate) id: String,
    pub(crate) title: String,
    pub(crate) reason: String,
    pub(crate) prompt: String,
    /// Folder for the new session; `None` = the source session's.
    pub(crate) cwd: Option<String>,
}

#[derive(Default)]
pub(crate) struct SuggestionsUi {
    answered: HashSet<String>,
    /// Suggestion ids whose brief ("What it starts with") is unfolded.
    pub(crate) show_brief: HashSet<String>,
    /// The new-session suggestion being created right now.
    pub(crate) creating: Option<String>,
    /// `(suggestion id, message)` when creating it failed.
    pub(crate) error: Option<(String, String)>,
}

impl SuggestionsUi {
    /// The answered ids saved by earlier runs.
    pub(crate) fn load() -> Self {
        let mut ui = Self::default();
        if let Some(text) = store_path().and_then(|p| std::fs::read_to_string(p).ok()) {
            if let Ok(Value::Array(ids)) = serde_json::from_str::<Value>(&text) {
                ui.answered.extend(ids.into_iter().filter_map(|v| v.as_str().map(str::to_owned)));
            }
        }
        ui
    }

    pub(crate) fn is_answered(&self, id: &str) -> bool {
        self.answered.contains(id)
    }

    pub(crate) fn answer(&mut self, id: &str) {
        if !self.answered.insert(id.to_owned()) {
            return;
        }
        let mut ids: Vec<String> = self.answered.iter().cloned().collect();
        ids.sort();
        if ids.len() > MAX_ANSWERED {
            // Order is lost on disk; dropping arbitrary old ids only means an
            // ancient suggestion could show again, which the "no user message
            // after it" rule already prevents in practice.
            ids.truncate(MAX_ANSWERED);
        }
        if let Some(p) = store_path() {
            let _ = std::fs::write(p, serde_json::to_string(&ids).unwrap_or_else(|_| "[]".into()));
        }
    }
}

fn store_path() -> Option<PathBuf> {
    let home = std::env::var("HOME").ok()?;
    Some(PathBuf::from(home).join(".codiby").join("native-suggestions.json"))
}

// ── Reading the transcript ─────────────────────────────────────────────────

/// `mcp__codiby-code__suggest_archive`, `…__ui_suggest_archive`, or bare.
fn is_tool(name: Option<&str>, tool: &str) -> bool {
    let Some(name) = name else { return false };
    let base = name.rsplit("__").next().unwrap_or(name);
    base == tool || base.strip_prefix("ui_") == Some(tool)
}

fn failed(messages: &[ChatMessage], call_id: &str) -> bool {
    messages.iter().any(|r| r.is_tool_result && r.tool_use_id.as_deref() == Some(call_id) && r.is_error)
}

fn input_str(m: &ChatMessage, key: &str) -> String {
    m.tool_input
        .as_ref()
        .and_then(|v| v.get(key))
        .and_then(Value::as_str)
        .map(|s| s.trim().to_owned())
        .unwrap_or_default()
}

/// The latest call to `tool` with no user message after it.
fn latest_call<'a>(messages: &'a [ChatMessage], tool: &str) -> Option<&'a ChatMessage> {
    for m in messages.iter().rev() {
        if m.role == "user" && !m.is_tool_result {
            return None;
        }
        if m.is_tool_result || !is_tool(m.tool_name.as_deref(), tool) {
            continue;
        }
        return (!failed(messages, &m.id)).then_some(m);
    }
    None
}

pub(crate) fn pending_archive(messages: &[ChatMessage]) -> Option<ArchiveSuggestion> {
    let m = latest_call(messages, "suggest_archive")?;
    let reason = input_str(m, "reason");
    (!reason.is_empty()).then(|| ArchiveSuggestion { id: m.id.clone(), reason })
}

pub(crate) fn pending_new_session(messages: &[ChatMessage]) -> Option<NewSessionSuggestion> {
    let m = latest_call(messages, "suggest_new_session")?;
    let title = input_str(m, "title");
    let prompt = input_str(m, "prompt");
    if title.is_empty() || prompt.is_empty() {
        return None;
    }
    let cwd = input_str(m, "cwd");
    Some(NewSessionSuggestion {
        id: m.id.clone(),
        title,
        reason: input_str(m, "reason"),
        prompt,
        cwd: (!cwd.is_empty()).then_some(cwd),
    })
}

/// First message of the new session: the agent's brief, plus where it came
/// from so the new agent can read the source session if it needs more.
pub(crate) fn seeded_prompt(s: &NewSessionSuggestion, source_id: &str, source_name: &str) -> String {
    format!("{}\n\n_Started from [{}](codiby-session:{})._", s.prompt, source_name, source_id)
}

// ── Views ──────────────────────────────────────────────────────────────────

impl CodibyApp {
    /// The pill and/or the card for `sid`, to sit right above its composer.
    /// Hidden while the agent works; the pill also hides while the user types.
    pub(crate) fn render_suggestions(&self, sid: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let chat = self.chats.get(sid)?;
        if chat.streaming {
            return None;
        }
        let archive = pending_archive(&chat.messages).filter(|s| !self.suggestions.is_answered(&s.id));
        let fresh = pending_new_session(&chat.messages).filter(|s| !self.suggestions.is_answered(&s.id));
        let typing = self.composer_target().as_deref() == Some(sid) && !self.composer.read(cx).value().trim().is_empty();
        let archive = archive.filter(|_| !typing);
        if archive.is_none() && fresh.is_none() {
            return None;
        }
        Some(
            div()
                .w_full()
                .pb(px(6.))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(6.))
                .children(fresh.map(|s| self.render_new_session_card(sid, s, cx)))
                .children(archive.map(|s| self.render_archive_pill(sid, s, cx)))
                .into_any_element(),
        )
    }

    fn render_archive_pill(&self, sid: &str, s: ArchiveSuggestion, cx: &mut Context<Self>) -> AnyElement {
        let (archive_sid, dismiss_id) = (sid.to_owned(), s.id.clone());
        div()
            .id(SharedString::from(format!("archive-pill-{}", s.id)))
            .max_w(px(560.))
            .min_w_0()
            .h(px(30.))
            .pl(px(12.))
            .pr(px(4.))
            .rounded_full()
            .border_1()
            .border_color(theme::card_line())
            .bg(theme::card_surface())
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(px(12.))
            .text_color(theme::zinc_400())
            .child(icon(IconName::Check, 13., theme::emerald_400()))
            .child(div().min_w_0().truncate().child(s.reason))
            .child(
                div()
                    .id(SharedString::from(format!("archive-pill-go-{}", s.id)))
                    .flex_none()
                    .h(px(22.))
                    .px(px(10.))
                    .rounded_full()
                    .bg(theme::card_surface_2())
                    .flex()
                    .items_center()
                    .text_color(theme::zinc_200())
                    .cursor_pointer()
                    .hover(|st| st.bg(theme::surface_lighter()))
                    .child("Archive")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.close_session_with_undo(&archive_sid, cx);
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .id(SharedString::from(format!("archive-pill-x-{}", s.id)))
                    .flex_none()
                    .size(px(22.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|st| st.bg(theme::card_surface_2()))
                    .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new("Not yet").build(window, cx))
                    .child(icon(IconName::Close, 11., theme::zinc_500()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.suggestions.answer(&dismiss_id);
                        cx.notify();
                    })),
            )
            .into_any_element()
    }

    fn render_new_session_card(&self, sid: &str, s: NewSessionSuggestion, cx: &mut Context<Self>) -> AnyElement {
        let busy = self.suggestions.creating.as_deref() == Some(s.id.as_str());
        let error = self.suggestions.error.as_ref().filter(|(id, _)| id == &s.id).map(|(_, e)| e.clone());
        let brief_open = self.suggestions.show_brief.contains(&s.id);
        let (brief_id, cont_id, cont_sid) = (s.id.clone(), s.id.clone(), sid.to_owned());
        let (create_sid, create_s) = (sid.to_owned(), s.clone());
        let button = |id: String, label: &'static str, primary: bool| {
            div()
                .id(SharedString::from(id))
                .h(px(28.))
                .px(px(12.))
                .rounded(px(8.))
                .flex()
                .items_center()
                .text_size(px(12.5))
                .when(primary, |d| {
                    d.bg(theme::emerald_500()).text_color(gpui_kit::rgb(0xffffff)).font_weight(FontWeight::MEDIUM)
                })
                .when(!primary, |d| d.text_color(theme::zinc_300()).hover(|st| st.bg(theme::card_surface_2())))
                .when(busy, |d| d.opacity(0.55))
                .when(!busy, |d| d.cursor_pointer())
                .child(label)
        };
        div()
            .id(SharedString::from(format!("new-session-card-{}", s.id)))
            .w_full()
            .max_w(px(560.))
            .min_w_0()
            .px(px(14.))
            .py(px(12.))
            .rounded(px(12.))
            .border_1()
            .border_color(theme::card_line())
            .bg(theme::card_surface())
            .flex()
            .flex_col()
            .gap(px(10.))
            .text_size(px(12.5))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(10.))
                    .child(div().pt(px(2.)).child(icon(IconName::MessageSquarePlus, 15., theme::emerald_400())))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::zinc_100())
                                    .child(format!("New session · {}", s.title)),
                            )
                            .when(!s.reason.is_empty(), |d| d.child(div().text_color(theme::zinc_400()).child(s.reason.clone())))
                            .child(
                                div()
                                    .id(SharedString::from(format!("new-session-brief-{}", s.id)))
                                    .mt(px(2.))
                                    .text_size(px(11.5))
                                    .text_color(theme::zinc_500())
                                    .cursor_pointer()
                                    .hover(|st| st.text_color(theme::zinc_300()))
                                    .child(if brief_open { "Hide what it starts with" } else { "What it starts with" })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if !this.suggestions.show_brief.remove(&brief_id) {
                                            this.suggestions.show_brief.insert(brief_id.clone());
                                        }
                                        cx.notify();
                                    })),
                            )
                            .when(brief_open, |d| {
                                d.child(
                                    div()
                                        .id(SharedString::from(format!("new-session-brief-body-{}", s.id)))
                                        .mt(px(4.))
                                        .max_h(px(160.))
                                        .overflow_y_scroll()
                                        .px(px(10.))
                                        .py(px(8.))
                                        .rounded(px(8.))
                                        .bg(theme::card_surface_2())
                                        .text_size(px(12.))
                                        .text_color(theme::zinc_300())
                                        .child(s.prompt.clone()),
                                )
                            })
                            .children(error.map(|e| div().mt(px(4.)).text_size(px(12.)).text_color(theme::red_400()).child(e))),
                    ),
            )
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(button(format!("new-session-continue-{}", s.id), "Continue here", false).when(!busy, |d| {
                        d.on_click(cx.listener(move |this, _, _, cx| {
                            this.suggestions.answer(&cont_id);
                            this.client_for(&cont_sid).send_message(&cont_sid, "Continue here, in this session.");
                            cx.notify();
                        }))
                    }))
                    .child(
                        button(format!("new-session-create-{}", s.id), if busy { "Creating…" } else { "Create session" }, true).when(!busy, |d| {
                            d.on_click(cx.listener(move |this, _, _, cx| this.create_suggested_session(&create_sid, create_s.clone(), cx)))
                        }),
                    ),
            )
            .into_any_element()
    }

    /// "Create session": a sibling of `source_id` (same folder, provider,
    /// model, effort, mode and group, unless the agent named another folder),
    /// opened and seeded with the agent's brief.
    fn create_suggested_session(&mut self, source_id: &str, s: NewSessionSuggestion, cx: &mut Context<Self>) {
        let Some(source) = self.sessions.iter().find(|x| x.id == source_id).cloned() else { return };
        let cwd = s.cwd.clone().unwrap_or_else(|| source.cwd.clone());
        if cwd.is_empty() {
            self.suggestions.error = Some((s.id.clone(), "This session has no folder to open the new one in.".into()));
            cx.notify();
            return;
        }
        // Groups live in this machine's preferences: only a local session's
        // group can be handed to the bridge.
        let group = if source.remote_id.is_none() { self.prefs.as_ref().and_then(|p| p.map.get(source_id).cloned()) } else { None };
        let mut body = json!({
            "cwd": cwd,
            "name": s.title,
            "provider": if source.provider.is_empty() { "claude" } else { source.provider.as_str() },
            "model": source.model,
            "effort": source.effort,
            "permissionMode": if source.permission_mode.is_empty() { "default" } else { source.permission_mode.as_str() },
        });
        match &group {
            Some(g) => body["groupId"] = json!(g),
            None => body["ungrouped"] = json!(true),
        }
        let port = self.port_for(source_id);
        let prompt = seeded_prompt(&s, &source.id, &source.name);
        let sid = s.id.clone();
        self.suggestions.creating = Some(sid.clone());
        self.suggestions.error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let res = cx.background_executor().spawn(async move { crate::api::create_session(port, &body) }).await;
            let _ = this.update(cx, |this, cx| {
                this.suggestions.creating = None;
                match res.ok().and_then(|v| v.get("id").and_then(Value::as_str).map(str::to_owned)) {
                    Some(new_id) => {
                        this.suggestions.answer(&sid);
                        if let (Some(g), Some(p)) = (group, this.prefs.as_mut()) {
                            p.map.insert(new_id.clone(), g);
                        }
                        this.open_session(new_id.clone(), cx);
                        this.client_for(&new_id).send_message(&new_id, &prompt);
                    }
                    None => {
                        this.suggestions.error = Some((sid, "Could not create the session. Please retry.".into()));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    // Not `super::*`: it brings gpui's own `test` attribute into scope.
    use super::{ArchiveSuggestion, ChatMessage, is_tool, pending_archive, pending_new_session, seeded_prompt};
    use serde_json::{Value, json};

    fn msg(id: &str, role: &str, tool: Option<&str>, input: Value) -> ChatMessage {
        serde_json::from_value(json!({
            "id": id, "role": role, "content": "", "timestamp": 0,
            "toolName": tool, "toolInput": input,
        }))
        .unwrap()
    }

    fn result(id: &str, of: &str, error: bool) -> ChatMessage {
        serde_json::from_value(json!({
            "id": id, "role": "user", "content": "", "timestamp": 0,
            "isToolResult": true, "toolUseId": of, "isError": error,
        }))
        .unwrap()
    }

    #[test]
    fn archive_stands_until_the_user_writes() {
        let mut m = vec![
            msg("u1", "user", None, Value::Null),
            msg("t1", "assistant", Some("mcp__codiby-code__suggest_archive"), json!({"reason": "PR #4 opened"})),
            result("r1", "t1", false),
            msg("a1", "assistant", None, Value::Null),
        ];
        assert_eq!(pending_archive(&m), Some(ArchiveSuggestion { id: "t1".into(), reason: "PR #4 opened".into() }));
        m.push(msg("u2", "user", None, Value::Null));
        assert_eq!(pending_archive(&m), None);
    }

    #[test]
    fn failed_or_empty_calls_suggest_nothing() {
        let m = vec![
            msg("t1", "assistant", Some("mcp__codiby-code__ui_suggest_archive"), json!({"reason": "done"})),
            result("r1", "t1", true),
        ];
        assert_eq!(pending_archive(&m), None);
        let m = vec![msg("t1", "assistant", Some("suggest_archive"), json!({"reason": "  "}))];
        assert_eq!(pending_archive(&m), None);
    }

    #[test]
    fn new_session_needs_title_and_prompt() {
        let m = vec![msg(
            "t1",
            "assistant",
            Some("mcp__codiby-code__suggest_new_session"),
            json!({"title": "FEAT-1 Export", "reason": "separate work", "prompt": "Implement FEAT-1", "cwd": ""}),
        )];
        let s = pending_new_session(&m).unwrap();
        assert_eq!((s.title.as_str(), s.cwd.as_deref()), ("FEAT-1 Export", None));
        assert!(seeded_prompt(&s, "abc", "Board").ends_with("_Started from [Board](codiby-session:abc)._"));
        let m = vec![msg("t1", "assistant", Some("suggest_new_session"), json!({"title": "x"}))];
        assert_eq!(pending_new_session(&m), None);
    }

    #[test]
    fn tool_names_match_on_the_last_segment() {
        assert!(is_tool(Some("mcp__codiby-code-sdk__suggest_archive"), "suggest_archive"));
        assert!(!is_tool(Some("mcp__x__not_suggest_archive"), "suggest_archive"));
        assert!(!is_tool(None, "suggest_archive"));
    }
}
