//! The first Space: the Inbox. What waits on you, then the sessions you last
//! wrote in, from every project, the same list the phone opens on
//! (`packages/mobile/src/lib/spaces.ts`).

use std::collections::HashMap;

use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::api::SessionInfo;
use crate::app::CodibyApp;
use crate::model::NavView;
use crate::sidebar::{DraggedSession, DraggedSessionView};
use crate::spaces::{self, SpacePalette};
use crate::theme;
use crate::tree;
use crate::ui::icon;
use crate::views::activity::Dot;

/// How many sessions `Continue` offers to go back to.
const MAX_RECENT: usize = 20;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Waits on you: says for what.
    Need,
    /// The last one you wrote in: a card, with its state too.
    Latest,
    Recent,
}

/// Each session once: waiting on you beats being recent. `Continue` goes by
/// when *you* last wrote, so agents working on their own never push down the
/// session you were in.
pub(crate) fn split_inbox<'a>(
    sessions: impl Iterator<Item = &'a SessionInfo>,
    needs: impl Fn(&SessionInfo) -> bool,
    temporary: impl Fn(&SessionInfo) -> bool,
) -> (Vec<&'a SessionInfo>, Vec<&'a SessionInfo>) {
    let (mut waiting, mut recent): (Vec<_>, Vec<_>) = sessions.partition(|s| needs(s));
    waiting.sort_by(|a, b| b.updated_at.total_cmp(&a.updated_at));
    // A direct chat lives in the Hub; here only while it waits on you.
    recent.retain(|s| !temporary(s));
    recent.sort_by(|a, b| sent_at(b).total_cmp(&sent_at(a)));
    recent.truncate(MAX_RECENT);
    (waiting, recent)
}

fn sent_at(s: &SessionInfo) -> f64 {
    if s.last_sent_at > 0.0 { s.last_sent_at } else { s.updated_at }
}

/// A message you sent as one line, without the quotes or the context the apps
/// wrap around it. `None` when nothing readable is left, e.g. a long quote the
/// bridge cut in half.
pub(crate) fn own_text(raw: &str) -> Option<String> {
    let raw = raw.split("<codiby-direct-context>").next().unwrap_or("");
    let (text, _) = crate::reply::read_replies(raw);
    let text = crate::reply::inline_quotes_to_plain_text(&text);
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
    (!text.is_empty() && !text.starts_with("<codiby-")).then_some(text)
}

impl CodibyApp {
    /// How many open sessions wait on you, in any Space.
    pub(crate) fn inbox_waiting(&self) -> usize {
        self.open_sessions().filter(|s| self.needs_you(s)).count()
    }

    fn needs_you(&self, s: &SessionInfo) -> bool {
        matches!(self.dot_state(s), Dot::Waiting | Dot::Error)
    }

    pub(crate) fn render_inbox_rows(&self, now: f64, pal: &SpacePalette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let (waiting, recent) = split_inbox(self.open_sessions(), |s| self.needs_you(s), |s| {
            self.hub_section().is_some_and(|hub| spaces::nodes_contain(&hub.nodes, &s.id))
        });
        let mut owners: HashMap<&str, (&str, Rgba)> = HashMap::new();
        for sec in self.space_sections().into_iter().chain(self.hub_section()) {
            let accent = spaces::palette_for(Some(self.space_swatch(sec))).accent;
            spaces::visit_sessions(&sec.nodes, &mut |s| {
                owners.insert(s.id.as_str(), (sec.name.as_str(), accent));
            });
        }

        let mut out = Vec::new();
        if waiting.is_empty() && recent.is_empty() {
            out.push(
                div().px(px(8.)).py(px(10.)).text_size(px(12.)).text_color(theme::zinc_500()).child("No open sessions").into_any_element(),
            );
            return out;
        }
        if !waiting.is_empty() {
            out.push(heading("NEEDS YOU", pal));
            for s in waiting {
                out.push(self.render_inbox_row(s, Kind::Need, owners.get(s.id.as_str()).copied(), now, pal, cx));
            }
        }
        if !recent.is_empty() {
            out.push(heading("CONTINUE", pal));
            for (i, s) in recent.into_iter().enumerate() {
                let kind = if i == 0 { Kind::Latest } else { Kind::Recent };
                out.push(self.render_inbox_row(s, kind, owners.get(s.id.as_str()).copied(), now, pal, cx));
            }
        }
        out
    }

    fn render_inbox_row(
        &self,
        s: &SessionInfo,
        kind: Kind,
        owner: Option<(&str, Rgba)>,
        now: f64,
        pal: &SpacePalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // Renaming happens in the plain row: it already holds the input.
        if self.spaces.renaming.as_ref().is_some_and(|r| r.session_id == s.id) {
            return self.render_session_row(s, false, now, pal, cx).into_any_element();
        }
        let pal = *pal;
        let active = self.nav == NavView::Sessions && self.active.as_deref() == Some(s.id.as_str());
        let menu_open = self.spaces.session_menu.as_ref().is_some_and(|m| m.session_id == s.id);
        let unread = !active && self.activity.awaiting.contains(&s.id);
        let has_draft = !active && self.session_has_draft(&s.id, cx);
        let latest = kind == Kind::Latest;
        let dot = self.dot_state(s);
        let (dot_color, dot_filled) = match dot {
            Dot::Waiting => (theme::dot_wait(), true),
            Dot::Error => (theme::dot_err(), true),
            Dot::Working => (theme::dot_run(), true),
            Dot::Starting => (theme::dot_wait(), false),
            Dot::Done => (theme::dot_run(), unread),
            Dot::Idle | Dot::Off if unread => (theme::dot_run(), true),
            Dot::Idle | Dot::Off => (theme::dot_idle(), false),
        };
        let reason = match dot {
            Dot::Waiting => Some(("Needs your approval", theme::amber_300())),
            Dot::Error => Some(("Interrupted", theme::dot_err())),
            _ => None,
        };
        // Until the bridge knows your words (older sessions), the folder.
        let said = s
            .last_sent_text
            .as_deref()
            .and_then(own_text)
            .map(|t| format!("You: {t}"))
            .or_else(|| Some(crate::format::short_cwd(&s.cwd)).filter(|c| !c.is_empty()));
        let (second, second_color) = match (kind, reason) {
            (Kind::Need, Some((text, color))) => (Some(text.to_owned()), color),
            _ => (said, if latest { theme::zinc_300() } else { theme::zinc_500() }),
        };
        // The card also says where it stands: its checklist, or that it works.
        let state = latest
            .then(|| {
                s.checklist.as_ref().and_then(|c| CodibyApp::checklist_row_line(c, dot == Dot::Working)).map(|d| d.pl(px(0.))).or_else(|| {
                    (dot == Dot::Working).then(|| div().text_size(px(11.)).text_color(theme::zinc_500()).child("Working…"))
                })
            })
            .flatten();

        let id = s.id.clone();
        let ctx_id = s.id.clone();
        let close_id = s.id.clone();
        let drag = DraggedSession { id: s.id.clone(), name: s.name.clone() };
        let age = tree::format_age(if kind == Kind::Need { s.updated_at } else { sent_at(s) }, now);
        let close = div()
            .id(SharedString::from(format!("inbox-close-{}", s.id)))
            .size(px(16.))
            .flex_none()
            .rounded(px(5.))
            .flex()
            .items_center()
            .justify_center()
            .opacity(0.)
            .group_hover("inbox-row", |st| st.opacity(1.))
            .hover(move |st| st.bg(pal.tile_hover))
            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                cx.stop_propagation();
                if ev.modifiers().platform || ev.modifiers().control {
                    this.open_delete_session_modal(close_id.clone(), cx);
                } else {
                    this.close_session_with_undo(&close_id, cx);
                }
            }))
            .child(icon(IconName::Close, 10., theme::zinc_400()));

        let title = div()
            .w_full()
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(if latest { 13. } else { 12.5 }))
                    .when(unread || latest || active, |d| d.font_weight(FontWeight::MEDIUM))
                    .text_color(if unread || latest || active || menu_open || kind == Kind::Need { theme::zinc_100() } else { theme::zinc_300() })
                    .child(s.name.clone()),
            )
            .when(has_draft, |d| d.child(icon(IconName::Pencil, 10., theme::amber_300())))
            .children(self.session_remote_badge(s))
            .child(close)
            .child(div().flex_none().text_size(px(10.5)).text_color(theme::zinc_500()).child(age));
        let detail = (second.is_some() || owner.is_some()).then(|| {
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(11.))
                .child(div().flex_1().min_w_0().truncate().text_color(second_color).children(second))
                .children(owner.map(|(name, color)| div().flex_none().max_w(px(96.)).truncate().text_color(color).child(name.to_owned())))
        });

        div()
            .id(SharedString::from(format!("inbox-{}", s.id)))
            .group("inbox-row")
            .w_full()
            .flex_none()
            .flex()
            .items_start()
            .gap(px(8.))
            .px(px(8.))
            .py(px(if latest { 8. } else { 4. }))
            .rounded(px(if latest { 10. } else { 7. }))
            .border_1()
            .border_color(if latest {
                owner.map(|(_, c)| theme::alpha(c, 0.34)).unwrap_or(pal.shell_border)
            } else if active || menu_open {
                pal.shell_border
            } else {
                gpui_kit::rgba(0x00000000)
            })
            .when(latest, |d| d.bg(pal.tile_bg))
            .when(active || menu_open, |d| d.bg(pal.row_active))
            .hover(move |st| st.bg(if latest { pal.tile_hover } else { pal.row_hover }))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.select_session(id.clone(), cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.open_session_menu(ctx_id.clone(), ev.position, cx);
                }),
            )
            .on_drag(drag, |drag, _, _, cx| {
                let name = drag.name.clone();
                cx.new(|_| DraggedSessionView { name })
            })
            .child(
                div()
                    .mt(px(6.))
                    .size(px(7.))
                    .flex_none()
                    .rounded_full()
                    .border_1()
                    .border_color(dot_color)
                    .when(dot_filled, |d| d.bg(dot_color)),
            )
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(1.)).child(title).children(detail).children(state))
            .into_any_element()
    }
}

fn heading(title: &'static str, pal: &SpacePalette) -> AnyElement {
    div()
        .mt(px(6.))
        .mb(px(2.))
        .px(px(6.))
        .flex()
        .items_center()
        .gap(px(7.))
        .child(div().text_size(px(10.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::zinc_500()).child(title))
        .child(div().flex_1().h(px(1.)).bg(pal.divider))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{own_text, split_inbox};
    use crate::api::SessionInfo;
    use std::prelude::v1::test;

    fn session(id: &str, sent: f64, updated: f64) -> SessionInfo {
        serde_json::from_value(serde_json::json!({ "id": id, "name": id, "last_sent_at": sent, "updated_at": updated })).unwrap()
    }

    #[test]
    fn waiting_goes_first_and_the_rest_by_what_you_wrote() {
        // `busy` just heard from its agent, but you wrote in `mine` later;
        // `talk` is a temporary chat, and so is `blocked`, which waits on you.
        let all = [session("busy", 10., 99.), session("mine", 50., 50.), session("talk", 60., 60.), session("blocked", 70., 70.)];
        let (needs, recent) = split_inbox(all.iter(), |s| s.id == "blocked", |s| s.id == "talk" || s.id == "blocked");
        assert_eq!(needs.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["blocked"]);
        assert_eq!(recent.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["mine", "busy"]);
    }

    #[test]
    fn your_words_read_without_the_wrapping() {
        assert_eq!(own_text("fix\n  this").as_deref(), Some("fix this"));
        assert_eq!(own_text("go<codiby-direct-context>{}").as_deref(), Some("go"));
        assert_eq!(own_text("<codiby-reply>{\"id\":\"cut in ha"), None);
        assert_eq!(own_text("  "), None);
    }
}
