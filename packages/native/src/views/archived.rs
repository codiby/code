//! Archived sessions: every session the sidebar hides, newest first, with a
//! search box that matches the name and folder right away and, after a short
//! pause, what was said in the transcript (`GET /sessions/search` on the
//! bridge). A row opens the session; Restore puts it back in the sidebar.

use std::collections::HashMap;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde::Deserialize;
use serde_json::json;

use crate::api::{self, SessionInfo};
use crate::app::{CodibyApp, now_ms};
use crate::theme;
use crate::ui::icon;

/// Rows drawn at once; the search narrows the rest.
const MAX_ROWS: usize = 300;
/// Pause after the last keystroke before the transcript search runs.
const DEBOUNCE_MS: u64 = 300;

#[derive(Clone, Debug, Deserialize)]
pub(crate) struct TranscriptMatch {
    pub role: String,
    pub snippet: String,
}

#[derive(Deserialize)]
struct SearchHit {
    #[serde(rename = "sessionId")]
    session_id: String,
    matches: Vec<TranscriptMatch>,
}

pub(crate) struct ArchivedState {
    search: Entity<InputState>,
    /// The query `hits` answers, and whether a newer one is on its way.
    hits_query: String,
    hits: HashMap<String, Vec<TranscriptMatch>>,
    searching: bool,
    generation: u64,
    _sub: Subscription,
}

impl ArchivedState {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<CodibyApp>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search archived sessions and their messages…"));
        let sub = cx.subscribe(&search, |this, _, ev: &InputEvent, cx| {
            if matches!(ev, InputEvent::Change) {
                this.archived_query_changed(cx);
            }
        });
        Self { search, hits_query: String::new(), hits: HashMap::new(), searching: false, generation: 0, _sub: sub }
    }
}

/// Whether the name or folder contains every word of the query.
pub(crate) fn meta_matches(s: &SessionInfo, query: &str) -> bool {
    let hay = format!("{} {}", s.name, s.cwd).to_lowercase();
    query.split_whitespace().all(|w| hay.contains(&w.to_lowercase()))
}

/// Archived sessions, most recently updated first.
pub(crate) fn archived_sorted(sessions: &[SessionInfo]) -> Vec<&SessionInfo> {
    let mut out: Vec<&SessionInfo> = sessions.iter().filter(|s| s.status == "archived").collect();
    out.sort_by(|a, b| b.updated_at.total_cmp(&a.updated_at).then_with(|| a.id.cmp(&b.id)));
    out
}

fn folder_label(cwd: &str) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    match cwd.strip_prefix(&home) {
        Some(rest) if !home.is_empty() => format!("~{rest}"),
        _ => cwd.to_owned(),
    }
}

impl CodibyApp {
    fn archived_query_changed(&mut self, cx: &mut Context<Self>) {
        let query = self.archived.search.read(cx).value().trim().to_owned();
        self.archived.generation += 1;
        let generation = self.archived.generation;
        if query.chars().count() < 2 {
            self.archived.searching = false;
            self.archived.hits.clear();
            self.archived.hits_query.clear();
            cx.notify();
            return;
        }
        self.archived.searching = true;
        cx.notify();
        let port = api::server_port();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(DEBOUNCE_MS)).await;
            let stale = this.update(cx, |this, _| this.archived.generation != generation).unwrap_or(true);
            if stale {
                return;
            }
            let q = query.clone();
            let res = cx
                .background_executor()
                .spawn(async move {
                    let path = format!("/sessions/search?status=archived&q={}", encode(&q));
                    let v = api::get_json(port, &path)?;
                    Ok::<_, anyhow::Error>(serde_json::from_value::<Vec<SearchHit>>(v["results"].clone())?)
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.archived.generation != generation {
                    return;
                }
                this.archived.searching = false;
                match res {
                    Ok(hits) => {
                        this.archived.hits = hits.into_iter().map(|h| (h.session_id, h.matches)).collect();
                        this.archived.hits_query = query;
                    }
                    Err(e) => eprintln!("codiby: archived search: {e}"),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Puts an archived session back in the sidebar.
    fn restore_session(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(s) = self.sessions.iter_mut().find(|s| s.id == id) else { return };
        s.status = "open".into();
        let port = self.port_for(id);
        let sid = id.to_owned();
        cx.background_executor()
            .spawn(async move {
                if let Err(e) = api::send_json(port, "POST", &format!("/sessions/{sid}/update"), &json!({ "status": "open" })) {
                    eprintln!("codiby: restore session: {e}");
                }
            })
            .detach();
        cx.notify();
    }

    pub(crate) fn render_archived(&self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = now_ms();
        let query = self.archived.search.read(cx).value().trim().to_owned();
        let all = archived_sorted(&self.sessions);
        let total = all.len();
        // Transcript hits only count for the query they answer.
        let hits = (self.archived.hits_query == query).then_some(&self.archived.hits);
        let rows: Vec<(&SessionInfo, Option<&Vec<TranscriptMatch>>)> = all
            .into_iter()
            .filter_map(|s| {
                if query.is_empty() {
                    return Some((s, None));
                }
                let found = hits.and_then(|h| h.get(&s.id));
                (meta_matches(s, &query) || found.is_some()).then_some((s, found))
            })
            .collect();
        let shown = rows.len().min(MAX_ROWS);

        let status = if query.is_empty() {
            format!("{total} archived")
        } else if self.archived.searching {
            format!("{} matches · searching messages…", rows.len())
        } else {
            format!("{} of {total} match", rows.len())
        };

        let header = div()
            .px(px(20.))
            .pt(px(16.))
            .pb(px(12.))
            .flex()
            .items_center()
            .gap(px(12.))
            .child(
                div()
                    .flex_1()
                    .h(px(32.))
                    .px(px(10.))
                    .gap(px(8.))
                    .flex()
                    .items_center()
                    .bg(theme::surface())
                    .border_1()
                    .border_color(theme::border())
                    .rounded(px(8.))
                    .child(icon(IconName::Search, 13., theme::zinc_600()))
                    .child(div().flex_1().min_w_0().child(Input::new(&self.archived.search).appearance(false).text_size(px(12.5)).text_color(theme::zinc_200()))),
            )
            .child(div().flex_none().text_size(px(11.5)).text_color(theme::zinc_500()).child(status));

        let mut list = div().id("archived-list").flex_1().min_h_0().overflow_y_scroll().px(px(12.)).pb(px(16.)).flex().flex_col().gap(px(2.));
        if rows.is_empty() {
            list = list.child(
                div()
                    .pt(px(40.))
                    .flex()
                    .justify_center()
                    .text_size(px(12.5))
                    .text_color(theme::zinc_500())
                    .child(if total == 0 { "No archived sessions" } else if self.archived.searching { "Searching…" } else { "Nothing matches" }),
            );
        }
        for (s, found) in rows.into_iter().take(MAX_ROWS) {
            list = list.child(self.render_archived_row(s, found, now, cx));
        }
        if shown < total && (query.is_empty() || shown == MAX_ROWS) {
            list = list.child(
                div()
                    .py(px(10.))
                    .flex()
                    .justify_center()
                    .text_size(px(11.5))
                    .text_color(theme::zinc_600())
                    .child(format!("Showing the {shown} most recent — search to find older ones")),
            );
        }

        div().size_full().flex().flex_col().child(header).child(list)
    }

    fn render_archived_row(&self, s: &SessionInfo, found: Option<&Vec<TranscriptMatch>>, now: f64, cx: &mut Context<Self>) -> impl IntoElement {
        let open_id = s.id.clone();
        let restore_id = s.id.clone();
        let age = crate::tree::format_age(s.updated_at, now);
        div()
            .id(SharedString::from(format!("archived-{}", s.id)))
            .group("archived-row")
            .px(px(10.))
            .py(px(8.))
            .rounded(px(8.))
            .flex()
            .gap(px(10.))
            .hover(|d| d.bg(theme::surface_light()))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open_session(open_id.clone(), cx);
                cx.notify();
            }))
            .child(div().pt(px(2.)).flex_none().child(icon(IconName::Archive, 13., theme::zinc_600())))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(div().min_w_0().truncate().text_size(px(13.)).font_weight(FontWeight::MEDIUM).text_color(theme::zinc_200()).child(s.name.clone()))
                            .child(div().flex_none().text_size(px(11.)).text_color(theme::zinc_600()).child(age)),
                    )
                    .when(!s.cwd.is_empty(), |d| {
                        d.child(div().truncate().font_family(theme::FONT_MONO).text_size(px(10.5)).text_color(theme::zinc_500()).child(folder_label(&s.cwd)))
                    })
                    .children(found.into_iter().flatten().map(|m| {
                        div()
                            .flex()
                            .gap(px(6.))
                            .text_size(px(11.5))
                            .child(div().flex_none().text_color(theme::zinc_600()).child(if m.role == "user" { "You" } else { "Agent" }))
                            .child(div().min_w_0().line_clamp(2).text_color(theme::zinc_400()).child(m.snippet.clone()))
                    })),
            )
            .child(
                div()
                    .id(SharedString::from(format!("archived-restore-{}", s.id)))
                    .flex_none()
                    .h(px(24.))
                    .px(px(9.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .text_size(px(11.5))
                    .text_color(theme::zinc_400())
                    .invisible()
                    .group_hover("archived-row", |d| d.visible())
                    .hover(|d| d.bg(theme::surface_lighter()).text_color(theme::zinc_100()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.restore_session(&restore_id, cx);
                    }))
                    .child(icon(IconName::ArchiveRestore, 12., theme::zinc_400()))
                    .child("Restore"),
            )
    }
}

/// Percent-encodes a query-string value.
fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{archived_sorted, encode, meta_matches};
    use crate::api::SessionInfo;
    use serde_json::json;

    fn s(id: &str, name: &str, cwd: &str, status: &str, updated: f64) -> SessionInfo {
        serde_json::from_value(json!({ "id": id, "name": name, "cwd": cwd, "status": status, "updated_at": updated })).unwrap()
    }

    #[test]
    fn lists_only_archived_newest_first() {
        let all = vec![s("a", "A", "", "archived", 1.), s("b", "B", "", "open", 9.), s("c", "C", "", "archived", 5.)];
        let ids: Vec<&str> = archived_sorted(&all).iter().map(|s| s.id.as_str()).collect();
        assert_eq!(ids, vec!["c", "a"]);
    }

    #[test]
    fn matches_every_word_in_name_or_folder() {
        let x = s("a", "Fix Sidebar Order", "/Users/me/src/codiby", "archived", 0.);
        assert!(meta_matches(&x, "sidebar codiby"));
        assert!(meta_matches(&x, "ORDER"));
        assert!(!meta_matches(&x, "sidebar voice"));
    }

    #[test]
    fn encodes_query_values() {
        assert_eq!(encode("dictado en vivo&x=1"), "dictado%20en%20vivo%26x%3D1");
        assert_eq!(encode("ñ"), "%C3%B1");
    }
}
