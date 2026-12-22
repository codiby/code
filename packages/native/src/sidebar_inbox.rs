//! The first Space: the Inbox. What you pinned here, what waits on you, then the sessions you last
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

/// Threshold after which untouched Inbox sessions fold away (matches mobile's `DAY_MS`).
const DAY_MS: f64 = 24.0 * 60.0 * 60.0 * 1000.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Waits on you: says for what.
    Need,
    /// The last one you wrote in: says its state too.
    Latest,
    Recent,
}

pub(crate) struct Inbox<'a> {
    pub pinned: Vec<&'a SessionInfo>,
    pub waiting: Vec<&'a SessionInfo>,
    pub fresh: Vec<&'a SessionInfo>,
    pub older: Vec<&'a SessionInfo>,
}

/// Each session once: pinned here (in pin order, so it stays put) beats waiting
/// on you, which beats being recent. `Continue` goes by
/// when *you* last wrote, so agents working on their own never push down the
/// session you were in. Sessions untouched for a day or more fold into `older`
/// unless active (working, unread, draft) — the latest one always stays visible.
pub(crate) fn split_inbox<'a>(
    sessions: impl Iterator<Item = &'a SessionInfo>,
    pins: &[String],
    needs: impl Fn(&SessionInfo) -> bool,
    temporary: impl Fn(&SessionInfo) -> bool,
    is_active: impl Fn(&SessionInfo) -> bool,
    now: f64,
) -> Inbox<'a> {
    let rank = |s: &SessionInfo| pins.iter().position(|id| *id == s.id);
    let (mut pinned, rest): (Vec<_>, Vec<_>) = sessions.partition(|s| rank(s).is_some());
    pinned.sort_by_key(|s| rank(s));
    let (mut waiting, mut recent): (Vec<_>, Vec<_>) = rest.into_iter().partition(|s| needs(s));
    waiting.sort_by(|a, b| b.updated_at.total_cmp(&a.updated_at));
    // A direct chat lives in the Hub; here only while it waits on you.
    recent.retain(|s| !temporary(s));
    recent.sort_by(|a, b| sent_at(b).total_cmp(&sent_at(a)));
    let cutoff = now - DAY_MS;
    let mut fresh = Vec::new();
    let mut older = Vec::new();
    for (i, s) in recent.into_iter().enumerate() {
        if i > 0 && sent_at(s) < cutoff && !is_active(s) {
            older.push(s);
        } else {
            fresh.push(s);
        }
    }
    Inbox { pinned, waiting, fresh, older }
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

    fn inbox_is_active(&self, s: &SessionInfo, cx: &Context<Self>) -> bool {
        let dot = self.dot_state(s);
        let active = self.nav == NavView::Sessions && self.active.as_deref() == Some(s.id.as_str());
        let unread = !active && self.activity.awaiting.contains(&s.id);
        let has_draft = !active && self.session_has_draft(&s.id, cx);
        matches!(dot, Dot::Waiting | Dot::Error | Dot::Working | Dot::Starting) || unread || has_draft
    }

    pub(crate) fn render_inbox_rows(&self, now: f64, pal: &SpacePalette, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Inbox { pinned, waiting, fresh, older } = split_inbox(
            self.open_sessions(),
            self.prefs.as_ref().map(|p| p.inbox_pinned.as_slice()).unwrap_or_default(),
            |s| self.needs_you(s),
            |s| self.hub_section().is_some_and(|hub| spaces::nodes_contain(&hub.nodes, &s.id)),
            |s| self.inbox_is_active(s, cx),
            now,
        );
        let mut owners: HashMap<&str, (&str, Rgba)> = HashMap::new();
        for sec in self.space_sections().into_iter().chain(self.hub_section()) {
            let accent = spaces::palette_for(Some(self.space_swatch(sec))).accent;
            spaces::visit_sessions(&sec.nodes, &mut |s| {
                owners.insert(s.id.as_str(), (sec.name.as_str(), accent));
            });
        }

        let mut out = Vec::new();
        if pinned.is_empty() && waiting.is_empty() && fresh.is_empty() && older.is_empty() {
            out.push(
                div().px(px(8.)).py(px(10.)).text_size(px(12.)).text_color(theme::zinc_500()).child("No open sessions").into_any_element(),
            );
            return out;
        }
        if !pinned.is_empty() {
            out.push(heading("PINNED", pal));
            for s in pinned {
                // Pinned, it no longer moves up to "Needs you": say so in place.
                let kind = if self.needs_you(s) { Kind::Need } else { Kind::Recent };
                out.push(self.render_inbox_row(s, kind, owners.get(s.id.as_str()).copied(), now, pal, cx));
            }
        }
        if !waiting.is_empty() {
            out.push(heading("NEEDS YOU", pal));
            for s in waiting {
                out.push(self.render_inbox_row(s, Kind::Need, owners.get(s.id.as_str()).copied(), now, pal, cx));
            }
        }
        if !fresh.is_empty() {
            out.push(heading("CONTINUE", pal));
            for (i, s) in fresh.into_iter().enumerate() {
                let kind = if i == 0 { Kind::Latest } else { Kind::Recent };
                out.push(self.render_inbox_row(s, kind, owners.get(s.id.as_str()).copied(), now, pal, cx));
            }
        }
        if !older.is_empty() {
            let is_open = self.spaces.inbox_older_open;
            let label = format!("{} older, untouched for a day or more", older.len());
            let row_hover = pal.row_hover;
            out.push(
                div()
                    .id("inbox-older-fold")
                    .mt(px(4.))
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .cursor_pointer()
                    .hover(move |st| st.bg(row_hover))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.spaces.inbox_older_open = !this.spaces.inbox_older_open;
                        cx.notify();
                    }))
                    .child(icon(IconName::Clock, 12., theme::zinc_500()))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(11.)).text_color(theme::zinc_500()).child(label))
                    .child(icon(
                        if is_open { IconName::ChevronDown } else { IconName::ChevronRight },
                        12.,
                        theme::zinc_500(),
                    ))
                    .into_any_element(),
            );
            if is_open {
                for s in older {
                    out.push(self.render_inbox_row(s, Kind::Recent, owners.get(s.id.as_str()).copied(), now, pal, cx));
                }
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
            _ => (said, theme::zinc_500()),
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
        let pinned = self.is_inbox_pinned(&s.id);
        let pin_id = s.id.clone();
        let pin = div()
            .id(SharedString::from(format!("inbox-pin-{}", s.id)))
            .size(px(16.))
            .flex_none()
            .rounded(px(5.))
            .flex()
            .items_center()
            .justify_center()
            .opacity(0.)
            .group_hover("inbox-row", |st| st.opacity(1.))
            .hover(move |st| st.bg(pal.tile_hover))
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(if pinned { "Unpin from Inbox" } else { "Pin in Inbox" }).build(window, cx)
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.toggle_inbox_pin(&pin_id, cx);
            }))
            .child(icon(IconName::Pin, 10., if pinned { pal.accent } else { theme::zinc_400() }));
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
                    .text_size(px(12.5))
                    .when(unread || active, |d| d.font_weight(FontWeight::MEDIUM))
                    .text_color(if unread || active || menu_open || kind == Kind::Need { theme::zinc_100() } else { theme::zinc_300() })
                    .child(s.name.clone()),
            )
            .when(has_draft, |d| d.child(icon(IconName::Pencil, 10., theme::amber_300())))
            .children(self.session_remote_badge(s))
            .child(pin)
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
            .py(px(4.))
            .rounded(px(7.))
            .border_1()
            // Only the open session gets a background: a card on the latest one read as selected.
            .border_color(if active || menu_open { pal.shell_border } else { gpui_kit::rgba(0x00000000) })
            .when(active || menu_open, |d| d.bg(pal.row_active))
            .hover(move |st| st.bg(pal.row_hover))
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
    use super::{Inbox, own_text, split_inbox};
    use crate::api::SessionInfo;
    use std::prelude::v1::test;

    fn session(id: &str, sent: f64, updated: f64) -> SessionInfo {
        serde_json::from_value(serde_json::json!({ "id": id, "name": id, "last_sent_at": sent, "updated_at": updated })).unwrap()
    }

    #[test]
    fn waiting_goes_first_and_the_rest_by_what_you_wrote() {
        let now = 10.0 * super::DAY_MS;
        let fresh_ts = now - 1000.0;
        // `busy` just heard from its agent, but you wrote in `mine` later;
        // `talk` is a temporary chat, and so is `blocked`, which waits on you.
        let all = [
            session("busy", fresh_ts - 40.0, now),
            session("mine", fresh_ts, fresh_ts),
            session("talk", fresh_ts + 10.0, fresh_ts + 10.0),
            session("blocked", fresh_ts + 20.0, fresh_ts + 20.0),
        ];
        let Inbox { waiting: needs, fresh, older, .. } = split_inbox(
            all.iter(),
            &[],
            |s| s.id == "blocked",
            |s| s.id == "talk" || s.id == "blocked",
            |_| false,
            now,
        );
        assert_eq!(needs.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["blocked"]);
        assert_eq!(fresh.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["mine", "busy"]);
        assert!(older.is_empty());
    }

    #[test]
    fn untouched_sessions_fold_into_older_except_latest_and_active() {
        let now = 10.0 * super::DAY_MS;
        let old_ts = now - 2.0 * super::DAY_MS;
        let all = [
            session("latest-old", old_ts + 500.0, old_ts + 500.0),
            session("active-old", old_ts + 200.0, old_ts + 200.0),
            session("quiet-old", old_ts, old_ts),
        ];
        let Inbox { waiting: needs, fresh, older, .. } = split_inbox(
            all.iter(),
            &[],
            |_| false,
            |_| false,
            |s| s.id == "active-old",
            now,
        );
        assert!(needs.is_empty());
        assert_eq!(fresh.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["latest-old", "active-old"]);
        assert_eq!(older.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["quiet-old"]);
    }

    #[test]
    fn pinned_stay_on_top_in_pin_order_whatever_they_do() {
        let now = 10.0 * super::DAY_MS;
        let all = [session("new", now, now), session("old", 0.0, 0.0), session("waits", now, now), session("talk", now, now)];
        let pins = ["waits", "gone", "old"].map(str::to_owned);
        let inbox = split_inbox(all.iter(), &pins, |s| s.id == "waits", |s| s.id == "talk", |_| false, now);
        let ids = |v: &[&SessionInfo]| v.iter().map(|s| s.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(&inbox.pinned), ["waits", "old"]);
        assert_eq!(ids(&inbox.fresh), ["new"]);
        assert!(inbox.waiting.is_empty() && inbox.older.is_empty());
    }

    #[test]
    fn your_words_read_without_the_wrapping() {
        assert_eq!(own_text("fix\n  this").as_deref(), Some("fix this"));
        assert_eq!(own_text("go<codiby-direct-context>{}").as_deref(), Some("go"));
        assert_eq!(own_text("<codiby-reply>{\"id\":\"cut in ha"), None);
        assert_eq!(own_text("  "), None);
    }
}
