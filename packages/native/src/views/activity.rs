//! What every open session is doing, as `ChatApp.tsx` tracks it for the
//! sidebar, the Inbox and the Overview: connection status, a pending
//! permission, an interrupted turn, and turns that finished while you were
//! elsewhere (`awaitingReplyIds`).
//!
//! The web client subscribes to every open session; here the inactive ones
//! get a lite subscription (`state: false`): flags and live frames, no history.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use gpui_kit::*;
use serde_json::Value;

use crate::api::SessionInfo;
use crate::app::{CodibyApp, now_ms};

#[derive(Default)]
pub(crate) struct Activity {
    /// `statuses` in the web: connected / disconnected / connecting / error.
    pub conn: HashMap<String, String>,
    pub interrupted: HashSet<String>,
    pub permission: HashSet<String>,
    /// Turns that finished while the session wasn't in front of you.
    pub awaiting: HashSet<String>,
    /// `turnCompleteIds`: a 3 s flash after a turn ends.
    pub turn_done_at: HashMap<String, f64>,
    /// Sessions this client holds a subscription to.
    pub tracked: HashSet<String>,
}

/// `DotState` in `TabBar.tsx`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Dot {
    Error,
    Waiting,
    Working,
    Starting,
    Done,
    Idle,
    Off,
}

impl CodibyApp {
    pub(crate) fn is_streaming(&self, id: &str) -> bool {
        self.chats.get(id).is_some_and(|c| c.streaming)
    }

    /// Open sessions as the web's `orderedOpenSessions` (the Telegram
    /// pseudo-tab is hidden by default).
    pub(crate) fn open_sessions(&self) -> impl Iterator<Item = &SessionInfo> {
        self.sessions.iter().filter(|s| s.status == "open" && s.id != "main-session")
    }

    /// `dotStateOf`.
    pub(crate) fn dot_state(&self, s: &SessionInfo) -> Dot {
        let a = &self.activity;
        let conn = a.conn.get(&s.id).map(String::as_str).unwrap_or("disconnected");
        if conn == "error" || a.interrupted.contains(&s.id) {
            Dot::Error
        } else if a.permission.contains(&s.id) {
            Dot::Waiting
        } else if self.is_streaming(&s.id) {
            Dot::Working
        } else if s.runtime_status == "starting" || conn == "connecting" {
            Dot::Starting
        } else if a.turn_done_at.get(&s.id).is_some_and(|t| now_ms() - t < 3000.) {
            Dot::Done
        } else if s.runtime_status == "running" || conn == "connected" {
            Dot::Idle
        } else {
            Dot::Off
        }
    }

    /// Lite-subscribes to open sessions this client doesn't follow yet.
    pub(crate) fn track_open_sessions(&mut self) {
        let open: Vec<String> = self
            .open_sessions()
            .filter(|s| !crate::new_session::is_pending(&s.id))
            .map(|s| s.id.clone())
            .collect();
        for id in &open {
            if self.activity.tracked.insert(id.clone()) {
                self.activity.conn.entry(id.clone()).or_insert_with(|| "connecting".into());
                if self.active.as_deref() != Some(id.as_str()) {
                    self.client_for(id).subscribe_lite(id);
                }
            }
        }
        self.activity.tracked.retain(|id| open.contains(id));
    }

    /// A session stops being the one in front of you: keep following it, but
    /// lite, and its "finished" flag is read.
    pub(crate) fn activity_left(&mut self, id: &str) {
        self.activity.awaiting.remove(id);
        if self.activity.tracked.contains(id) {
            self.client_for(id).subscribe_lite(id);
        } else {
            self.client_for(id).unsubscribe(id);
        }
    }

    /// Hook for `on_event`'s `Status`, run before the chat updates its own
    /// streaming flag (a finished turn needs to know it was streaming).
    pub(crate) fn activity_status(&mut self, id: &str, status: &str, cx: &mut Context<Self>) {
        let was_streaming = self.is_streaming(id);
        let a = &mut self.activity;
        match status {
            "connected" | "disconnected" | "connecting" | "error" => {
                a.conn.insert(id.to_owned(), status.to_owned());
            }
            "turn_complete" => {
                a.interrupted.remove(id);
                if was_streaming && self.active.as_deref() != Some(id) {
                    a.awaiting.insert(id.to_owned());
                }
                a.turn_done_at.insert(id.to_owned(), now_ms());
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_millis(3050)).await;
                    let _ = this.update(cx, |_, cx| cx.notify());
                })
                .detach();
            }
            "streaming" => {
                a.awaiting.remove(id);
                a.interrupted.remove(id);
            }
            "interrupted" => {
                a.interrupted.insert(id.to_owned());
                a.permission.remove(id);
            }
            _ => {}
        }
    }

    /// Hook for a full `session_state` snapshot.
    pub(crate) fn activity_snapshot(&mut self, id: &str, perm: bool, interrupted: bool) {
        set(&mut self.activity.permission, id, perm);
        set(&mut self.activity.interrupted, id, interrupted);
    }

    pub(crate) fn activity_raw_frame(&mut self, kind: &str, frame: &Value, _cx: &mut Context<Self>) {
        let Some(id) = frame.get("sessionId").and_then(Value::as_str) else { return };
        match kind {
            "session_state_lite" => {
                let st = frame.get("state").cloned().unwrap_or(Value::Null);
                let perm = st.get("permRequest").is_some_and(|p| !p.is_null());
                let interrupted = st.get("wasInterrupted").and_then(Value::as_bool).unwrap_or(false);
                self.activity_snapshot(id, perm, interrupted);
                self.chats.entry(id.to_owned()).or_default().streaming =
                    st.get("isStreaming").and_then(Value::as_bool).unwrap_or(false);
            }
            "permission_request" => {
                self.activity.permission.insert(id.to_owned());
            }
            "permission_cancelled" => {
                self.activity.permission.remove(id);
            }
            _ => {}
        }
    }
}

fn set(s: &mut HashSet<String>, id: &str, on: bool) {
    if on {
        s.insert(id.to_owned());
    } else {
        s.remove(id);
    }
}
