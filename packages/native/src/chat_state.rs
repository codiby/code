//! One session's thread as the bridge's frames build it: the `onSessionState`,
//! `onMessage`, `onStatus` and `onQueueUpdated` reducers of `ChatApp.tsx`.
//!
//! The live reply stays outside `messages` here (`partial_text`); the web
//! keeps it in the array as a streaming placeholder that the committed
//! message then takes over. Both come to the same rule: once a main-thread
//! text (or thought) is committed, its preview is gone.

use std::collections::HashSet;

use crate::api::{ChatMessage, QueuedMessage, TodoItem};

#[derive(Default)]
pub(crate) struct Chat {
    pub(crate) messages: Vec<ChatMessage>,
    pub(crate) partial_text: String,
    pub(crate) partial_thinking: String,
    pub(crate) streaming: bool,
    pub(crate) loaded: bool,
    /// Total messages the bridge reports for this session (including older pages).
    pub(crate) total_messages: usize,
    /// True when the bridge holds messages older than our earliest loaded message.
    pub(crate) has_more: bool,
    /// An older-history page fetch (`GET /sessions/:id/messages?before_seq=…`) is in flight.
    pub(crate) loading_older: bool,
    /// Number of automatic backfill pages fetched when a folded tail is sparse.
    pub(crate) auto_pages: u8,
    pub(crate) perm_request: Option<crate::permission::PermRequest>,
    /// User messages waiting in the bridge's turn queue, shown after the
    /// live reply until they ship.
    pub(crate) queued: Vec<QueuedMessage>,
    /// The agent's per-turn todo list (`ui.todos`, then `todos` frames).
    pub(crate) todos: Vec<TodoItem>,
    /// Bumped whenever `messages` changes in place.
    pub(crate) rev: u64,
}

impl Chat {
    /// A full `session_state`: the bridge's history plus any earlier pages
    /// already paged in here and whatever this client sent that hasn't echoed.
    pub(crate) fn apply_state(
        &mut self,
        messages: Vec<ChatMessage>,
        total_messages: usize,
        partial_text: String,
        partial_thinking: String,
        streaming: bool,
        queued: Vec<QueuedMessage>,
    ) {
        let server: HashSet<&str> = messages.iter().map(|m| m.id.as_str()).collect();
        let min_incoming_seq = messages.iter().filter_map(|m| m.seq).min();
        // Keep older history pages we already fetched before this tail snapshot.
        let mut merged: Vec<ChatMessage> = match min_incoming_seq {
            Some(min_seq) => self
                .messages
                .iter()
                .filter(|m| !m.local && !server.contains(m.id.as_str()) && m.seq.is_some_and(|s| s < min_seq))
                .cloned()
                .collect(),
            None => Vec::new(),
        };
        let local: Vec<ChatMessage> = self.messages.iter().filter(|m| m.local && !server.contains(m.id.as_str())).cloned().collect();
        merged.extend(messages);
        merged.extend(local);
        let server_count = merged.iter().filter(|m| !m.local).count();
        self.messages = merged;
        self.total_messages = total_messages.max(server_count);
        self.has_more = self.total_messages > server_count && self.oldest_seq().is_some();
        self.rev += 1;
        self.partial_text = partial_text;
        self.partial_thinking = partial_thinking;
        self.streaming = streaming;
        self.queued = queued;
        self.loaded = true;
    }

    /// Lowest `seq` among server-committed messages currently loaded.
    pub(crate) fn oldest_seq(&self) -> Option<u64> {
        self.messages.iter().filter(|m| !m.local).filter_map(|m| m.seq).min()
    }

    /// Prepends a page of older messages fetched via `/sessions/:id/messages?before_seq=…`.
    pub(crate) fn prepend_older(&mut self, older: Vec<ChatMessage>, has_more: bool) -> usize {
        self.loading_older = false;
        let have: HashSet<&str> = self.messages.iter().map(|m| m.id.as_str()).collect();
        let fresh: Vec<ChatMessage> = older.into_iter().filter(|m| !have.contains(m.id.as_str())).collect();
        let added = fresh.len();
        if added > 0 {
            let mut next = fresh;
            next.append(&mut self.messages);
            self.messages = next;
            let server_count = self.messages.iter().filter(|m| !m.local).count();
            self.total_messages = self.total_messages.max(server_count);
            self.rev += 1;
        }
        self.has_more = has_more && added > 0;
        added
    }

    /// A `message` frame.
    pub(crate) fn apply_message(&mut self, msg: ChatMessage) {
        if msg.role == "user" {
            reconcile_queued(&mut self.queued, &msg);
        }
        // The bridge re-sent one it already gave us: update it where it is.
        if let Some(slot) = self.messages.iter_mut().rev().find(|m| m.id == msg.id && !m.local) {
            *slot = msg;
            self.rev += 1;
            return;
        }
        // The echo of what this client put up itself.
        if msg.role == "user" {
            if let Some(i) = self.messages.iter().position(|m| m.local && m.role == "user" && (m.id == msg.id || m.content == msg.content || m.text() == msg.text())) {
                self.messages.remove(i);
            }
        }
        if is_main_text(&msg) {
            // The committed copy takes the live preview's place.
            if msg.is_thinking {
                self.partial_thinking.clear();
            } else {
                self.partial_text.clear();
            }
        }
        // Server messages sort by `seq`; local echoes stay at the end, as
        // `messageSortKey` puts them.
        let is_server = !msg.local;
        let at = if msg.local {
            self.messages.len()
        } else {
            self.messages.iter().rposition(|m| !m.local).map_or(0, |i| i + 1)
        };
        self.messages.insert(at, msg);
        if is_server {
            // Keep `total_messages - server_count` (earlier unloaded messages) invariant
            // as new messages arrive at the tail.
            self.total_messages = self.total_messages.saturating_add(1).max(self.messages.iter().filter(|m| !m.local).count());
        }
        self.rev += 1;
    }

    /// A `partial_text` frame.
    pub(crate) fn apply_partial_text(&mut self, text: String) {
        self.partial_text = text;
    }

    /// A `status` frame.
    pub(crate) fn apply_status(&mut self, status: &str, has_queued: bool) {
        match status {
            "streaming" => self.streaming = true,
            "turn_complete" => {
                // A queued follow-up starts right away: still busy.
                self.streaming = has_queued;
                self.end_turn();
                if !has_queued {
                    self.queued.clear();
                }
            }
            "interrupted" => {
                self.streaming = false;
                self.end_turn();
                self.queued.clear();
            }
            "disconnected" => {
                self.streaming = false;
                self.end_turn();
            }
            _ => {}
        }
    }

    fn end_turn(&mut self) {
        self.perm_request = None;
        self.partial_text.clear();
        self.partial_thinking.clear();
    }

    /// A `queue_updated` frame: the bridge's queue is the truth.
    pub(crate) fn apply_queue(&mut self, queue: Vec<QueuedMessage>) {
        self.queued = queue;
    }

    /// Shows a message just sent to an idle session before its echo lands.
    pub(crate) fn push_local(&mut self, mut msg: ChatMessage) {
        msg.local = true;
        self.messages.push(msg);
        self.rev += 1;
        self.streaming = true;
    }

    /// Shows a message sent mid-turn as queued before the bridge's queue does.
    pub(crate) fn push_queued(&mut self, q: QueuedMessage) {
        self.queued.push(q);
    }

    /// Drops a queued message locally (the caller tells the bridge).
    pub(crate) fn cancel_queued(&mut self, id: &str) -> bool {
        let before = self.queued.len();
        self.queued.retain(|q| q.id != id);
        self.queued.len() != before
    }
}

/// Text or a thought from the main thread (not a tool, a result, or a
/// sub-agent): what a live preview turns into.
fn is_main_text(m: &ChatMessage) -> bool {
    m.role == "assistant"
        && m.tool_name.is_none()
        && !m.is_tool_result
        && m.parent_tool_use_id.is_none()
        && m.agent_id.is_none()
}

/// `reconcileQueuedOnUserMessage`: a user echo ships the queued entry with
/// its id, or failing that (the bridge dispatched at once and minted a new
/// id) the oldest one with the same text.
fn reconcile_queued(queued: &mut Vec<QueuedMessage>, msg: &ChatMessage) {
    if queued.is_empty() {
        return;
    }
    if let Some(i) = queued.iter().position(|q| q.id == msg.id) {
        queued.remove(i);
        return;
    }
    let text = msg.content.as_str().unwrap_or_default();
    if let Some(i) = queued.iter().position(|q| q.content == text) {
        queued.remove(i);
    }
}

/// The messages a thread leaves out because another one already says it:
/// the turn result the bridge files after a reply it had already committed.
///
/// `onTurnComplete` adds the provider's result text as a message of its own.
/// Usually the reply only ever streamed, so that message is the reply; but
/// when its preview was committed first (a background agent's tool call
/// flushes the main preview), the result repeats it word for word.
pub(crate) fn repeated_results(messages: &[ChatMessage]) -> HashSet<String> {
    let mut out = HashSet::new();
    let mut last_text: Option<&ChatMessage> = None;
    for m in messages {
        if m.role == "user" && !m.is_tool_result {
            last_text = None;
            continue;
        }
        if !is_main_text(m) || m.is_thinking {
            continue;
        }
        let is_result = m.cost_usd.is_some() || m.duration_ms.is_some();
        if is_result && last_text.is_some_and(|t| t.content == m.content) {
            out.insert(m.id.clone());
            continue;
        }
        last_text = Some(m);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn msg(v: Value) -> ChatMessage {
        serde_json::from_value(v).unwrap()
    }

    fn ids(c: &Chat) -> Vec<&str> {
        c.messages.iter().map(|m| m.id.as_str()).collect()
    }

    fn queued(id: &str, text: &str) -> QueuedMessage {
        serde_json::from_value(json!({"id": id, "content": text, "timestamp": 1})).unwrap()
    }

    #[::core::prelude::v1::test]
    fn committed_reply_replaces_its_preview() {
        let mut c = Chat::default();
        c.apply_status("streaming", false);
        c.apply_partial_text("Hello wor".into());
        c.apply_partial_text("Hello world".into());
        c.apply_message(msg(json!({"id": "a1", "role": "assistant", "content": "Hello world", "seq": 2})));
        // One copy, before and after the turn ends.
        assert_eq!(ids(&c), ["a1"]);
        assert!(c.partial_text.is_empty());
        c.apply_status("turn_complete", false);
        assert_eq!(ids(&c), ["a1"]);
        assert!(!c.streaming);
    }

    #[::core::prelude::v1::test]
    fn tool_and_sub_agent_messages_keep_the_preview() {
        let mut c = Chat::default();
        c.apply_partial_text("still typing".into());
        c.apply_message(msg(json!({"id": "t1", "role": "assistant", "content": "Using tool", "toolName": "Bash", "seq": 1})));
        c.apply_message(msg(json!({"id": "s1", "role": "assistant", "content": "sub", "parentToolUseId": "x", "agentId": "g", "seq": 2})));
        assert_eq!(c.partial_text, "still typing");
    }

    #[::core::prelude::v1::test]
    fn committed_thought_replaces_the_thinking_preview() {
        let mut c = Chat::default();
        c.partial_thinking = "hmm".into();
        c.apply_partial_text("text".into());
        c.apply_message(msg(json!({"id": "th", "role": "assistant", "content": "hmm", "isThinking": true, "seq": 1})));
        assert!(c.partial_thinking.is_empty());
        assert_eq!(c.partial_text, "text");
    }

    #[::core::prelude::v1::test]
    fn a_resent_message_updates_in_place() {
        let mut c = Chat::default();
        c.apply_message(msg(json!({"id": "a", "role": "assistant", "content": "x", "seq": 1})));
        c.apply_message(msg(json!({"id": "b", "role": "assistant", "content": "y", "seq": 2})));
        c.apply_message(msg(json!({"id": "a", "role": "assistant", "content": "x2", "seq": 1})));
        assert_eq!(ids(&c), ["a", "b"]);
        assert_eq!(c.messages[0].text(), "x2");
    }

    #[::core::prelude::v1::test]
    fn user_echo_with_images_replaces_the_local_copy() {
        let mut c = Chat::default();
        let img = json!([{"media_type": "image/png", "data": "iVBORw0KGgo="}]);
        c.push_local(msg(json!({"id": "u1", "role": "user", "content": "look", "images": img})));
        assert!(c.streaming);
        assert!(c.messages[0].local);
        assert_eq!(c.messages[0].images.len(), 1);
        c.apply_message(msg(json!({"id": "u1", "role": "user", "content": "look", "images": img, "seq": 7})));
        assert_eq!(ids(&c), ["u1"]);
        assert!(!c.messages[0].local);
        assert_eq!(c.messages[0].images[0].media_type, "image/png");
    }

    #[::core::prelude::v1::test]
    fn user_echo_with_a_new_id_matches_by_text() {
        let mut c = Chat::default();
        c.push_local(msg(json!({"id": "local", "role": "user", "content": "hi"})));
        c.apply_message(msg(json!({"id": "server", "role": "user", "content": "hi", "seq": 3})));
        assert_eq!(ids(&c), ["server"]);
    }

    #[::core::prelude::v1::test]
    fn a_direct_chat_echo_replaces_the_text_the_user_saw() {
        let ctx = crate::direct::DirectContext::default();
        let prompt = crate::direct::direct_prompt("hello", &ctx, "");
        let mut c = Chat::default();
        c.push_local(msg(json!({"id": "local", "role": "user", "content": "hello"})));
        c.apply_message(msg(json!({"id": "server", "role": "user", "content": prompt, "seq": 1})));
        assert_eq!(ids(&c), ["server"]);
        assert_eq!(c.messages[0].text(), "hello");
        assert!(c.streaming);
    }

    #[::core::prelude::v1::test]
    fn server_messages_land_above_an_unechoed_local_one() {
        let mut c = Chat::default();
        c.apply_message(msg(json!({"id": "a", "role": "assistant", "content": "x", "seq": 1})));
        c.push_local(msg(json!({"id": "u", "role": "user", "content": "stop and do y"})));
        // A barge-in commits the interrupted preview before the user's echo.
        c.apply_message(msg(json!({"id": "p", "role": "assistant", "content": "half", "seq": 2})));
        assert_eq!(ids(&c), ["a", "p", "u"]);
        c.apply_message(msg(json!({"id": "u", "role": "user", "content": "stop and do y", "seq": 3})));
        assert_eq!(ids(&c), ["a", "p", "u"]);
        assert!(c.messages.iter().all(|m| !m.local));
    }

    #[::core::prelude::v1::test]
    fn session_state_keeps_unechoed_local_messages() {
        let mut c = Chat::default();
        c.push_local(msg(json!({"id": "u", "role": "user", "content": "x"})));
        c.apply_state(vec![msg(json!({"id": "a", "role": "assistant", "content": "y", "seq": 1}))], 1, String::new(), String::new(), true, vec![]);
        assert_eq!(ids(&c), ["a", "u"]);
        c.apply_state(
            vec![msg(json!({"id": "a", "role": "assistant", "content": "y", "seq": 1})), msg(json!({"id": "u", "role": "user", "content": "x", "seq": 2}))],
            2,
            String::new(),
            String::new(),
            true,
            vec![queued("q", "later")],
        );
        assert_eq!(ids(&c), ["a", "u"]);
        assert_eq!(c.queued.len(), 1);
    }

    #[::core::prelude::v1::test]
    fn prepend_older_dedupes_and_survives_subsequent_session_state() {
        let mut c = Chat::default();
        c.apply_state(
            vec![
                msg(json!({"id": "m3", "role": "assistant", "content": "c", "seq": 30})),
                msg(json!({"id": "m4", "role": "assistant", "content": "d", "seq": 31})),
            ],
            4,
            String::new(),
            String::new(),
            false,
            vec![],
        );
        assert!(c.has_more);
        assert_eq!(c.oldest_seq(), Some(30));

        let added = c.prepend_older(
            vec![
                msg(json!({"id": "m1", "role": "user", "content": "a", "seq": 10})),
                msg(json!({"id": "m2", "role": "assistant", "content": "b", "seq": 20})),
                msg(json!({"id": "m3", "role": "assistant", "content": "c", "seq": 30})),
            ],
            false,
        );
        assert_eq!(added, 2);
        assert!(!c.has_more);
        assert_eq!(ids(&c), ["m1", "m2", "m3", "m4"]);

        // A later tail snapshot must not drop already-loaded earlier history.
        c.apply_state(
            vec![
                msg(json!({"id": "m3", "role": "assistant", "content": "c", "seq": 30})),
                msg(json!({"id": "m4", "role": "assistant", "content": "d", "seq": 31})),
                msg(json!({"id": "m5", "role": "assistant", "content": "e", "seq": 32})),
            ],
            5,
            String::new(),
            String::new(),
            false,
            vec![],
        );
        assert_eq!(ids(&c), ["m1", "m2", "m3", "m4", "m5"]);
        assert!(!c.has_more);
    }

    #[::core::prelude::v1::test]
    fn queued_message_ships_on_its_echo() {
        let mut c = Chat::default();
        c.streaming = true;
        c.push_queued(queued("q1", "next"));
        c.apply_queue(vec![queued("q1", "next")]);
        c.apply_status("turn_complete", true);
        assert!(c.streaming, "a queued follow-up keeps the session busy");
        assert_eq!(c.queued.len(), 1, "the queue stays until it ships");
        c.apply_message(msg(json!({"id": "q1", "role": "user", "content": "next", "seq": 9})));
        assert!(c.queued.is_empty());
        assert_eq!(ids(&c), ["q1"]);
    }

    #[::core::prelude::v1::test]
    fn queued_echo_with_a_fresh_id_matches_the_oldest_same_text() {
        let mut c = Chat::default();
        c.push_queued(queued("q1", "same"));
        c.push_queued(queued("q2", "same"));
        c.apply_message(msg(json!({"id": "other", "role": "user", "content": "same", "seq": 1})));
        assert_eq!(c.queued.iter().map(|q| q.id.as_str()).collect::<Vec<_>>(), ["q2"]);
    }

    #[::core::prelude::v1::test]
    fn queue_clears_when_the_turn_ends_with_nothing_next() {
        let mut c = Chat::default();
        c.push_queued(queued("q1", "x"));
        c.apply_status("turn_complete", false);
        assert!(c.queued.is_empty());
        c.push_queued(queued("q2", "y"));
        c.apply_status("interrupted", false);
        assert!(c.queued.is_empty());
    }

    #[::core::prelude::v1::test]
    fn cancel_drops_one_queued_message() {
        let mut c = Chat::default();
        c.push_queued(queued("q1", "x"));
        c.push_queued(queued("q2", "y"));
        assert!(c.cancel_queued("q1"));
        assert!(!c.cancel_queued("q1"));
        assert_eq!(c.queued[0].id, "q2");
    }

    #[::core::prelude::v1::test]
    fn a_result_repeating_the_committed_reply_is_left_out() {
        let ms = vec![
            msg(json!({"id": "u", "role": "user", "content": "q", "seq": 1})),
            msg(json!({"id": "a", "role": "assistant", "content": "Done.", "seq": 2})),
            msg(json!({"id": "t", "role": "assistant", "content": "Using tool", "toolName": "Bash", "parentToolUseId": "x", "agentId": "g", "seq": 3})),
            msg(json!({"id": "r", "role": "assistant", "content": "Done.", "costUsd": 0.1, "durationMs": 9, "seq": 4})),
        ];
        assert_eq!(repeated_results(&ms), HashSet::from(["r".to_owned()]));
    }

    #[::core::prelude::v1::test]
    fn a_result_that_is_the_only_copy_stays() {
        let ms = vec![
            msg(json!({"id": "a", "role": "assistant", "content": "Done.", "seq": 1})),
            msg(json!({"id": "u", "role": "user", "content": "again", "seq": 2})),
            msg(json!({"id": "r", "role": "assistant", "content": "Done.", "costUsd": 0.1, "seq": 3})),
            msg(json!({"id": "r2", "role": "assistant", "content": "Other.", "costUsd": 0.1, "seq": 4})),
        ];
        assert!(repeated_results(&ms).is_empty());
    }
}
