//! Sidebar (`TabBar.tsx`): nav chips, project sections, folder tree, footer.

use gpui_kit::assets::IconName;
use gpui_kit::*;
use gpui_kit::prelude::FluentBuilder as _;
use crate::app::now_ms;
use crate::api::SessionInfo;
use crate::model::NavView;
use crate::tree::{self, Node, Section};
use crate::ui::{icon, nav_chip, pill_badge};

use crate::app::CodibyApp;
use crate::theme;

impl CodibyApp {
    // ── Sidebar ────────────────────────────────────────────────────────────

    pub(crate) fn render_sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.layout.sidebar_collapsed {
            return self.render_sidebar_rail(cx).into_any_element();
        }
        let now = now_ms();
        let inbox_count = self.inbox_count();
        let mut tree = div().id("sidebar-tree").flex_1().min_h_0().overflow_y_scroll().px(px(8.)).pb(px(8.)).flex().flex_col();
        for (i, sec) in self.sections.iter().enumerate() {
            tree = tree.child(self.render_section(sec, i == 0, now, cx));
        }
        let nav =|id: &'static str, glyph, label: &'static str, view: NavView| {
            nav_chip(id, glyph, label, self.nav == view)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.nav = view;
                    this.views_on_nav(view, cx);
                    cx.notify();
                }))
        };
        let new_session = nav_chip("new-session", IconName::Plus, "New session", self.active.is_none() && self.nav == NavView::Sessions)
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(prev) = this.active.take() {
                    this.activity_left(&prev);
                }
                this.nav = NavView::Sessions;
                cx.notify();
            }));
        div()
            .relative()
            .w(px(self.layout.sidebar_w))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .bg(theme::base())
            .child(
                div()
                    .h(px(28.))
                    .mt(px(4.))
                    .px(px(14.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(logo_mark())
                    .child(
                        div()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::zinc_100())
                            .child("Codiby"),
                    ),
            )
            .child(
                div()
                    .px(px(8.))
                    .pt(px(8.))
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(new_session)
                    .child(nav("nav-overview", IconName::LayoutGrid, "Overview", NavView::Overview))
                    .child(nav("nav-inbox", IconName::Inbox, "Inbox", NavView::Inbox).when(inbox_count > 0, |d| {
                        d.child(pill_badge(if inbox_count > 99 { "99+".to_string() } else { inbox_count.to_string() }))
                    }))
                    .child(nav("nav-board", IconName::SquareKanban, "Board", NavView::Board))
                    .child(nav("nav-automations", IconName::Repeat, "Automations", NavView::Automations))
                    .child(nav("nav-agent", IconName::Bot, "Agent", NavView::Agent)),
            )
            .child(
                div()
                    .px(px(8.))
                    .child(
                        div()
                            .pt(px(16.))
                            .pr(px(2.))
                            .pb(px(4.))
                            .pl(px(8.))
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_size(px(11.5)).text_color(theme::zinc_600()).child("Sessions"))
                            .child(
                                div()
                                    .flex()
                                    .gap(px(8.))
                                    .child(icon(IconName::Ellipsis, 13., theme::zinc_600()))
                                    .child(icon(IconName::Plus, 13., theme::zinc_600())),
                            ),
                    ),
            )
            .child(tree)
            .child(
                div()
                    .mx(px(8.))
                    .mb(px(8.))
                    .pt(px(6.))
                    .border_t_1()
                    .border_color(theme::border())
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(nav_chip("memory", IconName::Brain, "Memory", false).on_click(cx.listener(|this, _, window, cx| {
                        this.open_modal(crate::overlays::Modal::Memory, window, cx)
                    })))
                    .child(nav_chip("skills", IconName::Sparkles, "Skills", false).on_click(cx.listener(|this, _, window, cx| {
                        this.open_modal(crate::overlays::Modal::Skills, window, cx)
                    })))
                    .child(self.render_usage_chip(cx))
                    .child(nav_chip("settings", IconName::Settings, "Settings", false).on_click(cx.listener(|this, _, window, cx| {
                        this.open_modal(crate::overlays::Modal::Settings, window, cx)
                    }))),
            )
            // Last, so it sits over the tree's scrollbar.
            .child(self.sidebar_handle(cx))
            .into_any_element()
    }

    /// The collapsed sidebar (`TabBar.tsx` `collapsed`): a 72px icon rail with
    /// the nav views, new session, the way back, and the footer overlays.
    fn render_sidebar_rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let inbox_count = self.inbox_count();
        let btn = |id: &'static str, glyph: IconName, active: bool| {
            div()
                .id(id)
                .relative()
                .size(px(36.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(8.))
                .when(active, |d| d.bg(theme::surface_light()))
                .hover(|s| s.bg(theme::surface_light()))
                .cursor_pointer()
                .child(icon(glyph, 16., if active { theme::zinc_100() } else { theme::zinc_500() }))
        };
        // Board, Automations and Agent toggle back to Sessions, as in the web.
        let nav = |id: &'static str, glyph, view: NavView, toggles: bool| {
            let active = self.nav == view;
            btn(id, glyph, active).on_click(cx.listener(move |this, _, _, cx| {
                let v = if toggles && this.nav == view { NavView::Sessions } else { view };
                this.nav = v;
                this.views_on_nav(v, cx);
                cx.notify();
            }))
        };
        div()
            .w(px(crate::layout::SIDEBAR_RAIL))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .pb(px(8.))
            .bg(theme::base())
            .child(
                div()
                    .id("rail-brand")
                    .h(px(32.))
                    .mt(px(4.))
                    .mb(px(8.))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx)))
                    .child(logo_mark()),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(4.))
                    .child(nav("rail-overview", IconName::LayoutGrid, NavView::Overview, false))
                    .child(nav("rail-inbox", IconName::Inbox, NavView::Inbox, false).when(inbox_count > 0, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(-5.))
                                .right(px(-8.))
                                .child(pill_badge(if inbox_count > 99 { "99+".to_string() } else { inbox_count.to_string() })),
                        )
                    }))
                    .child(nav("rail-board", IconName::SquareKanban, NavView::Board, true))
                    .child(nav("rail-automations", IconName::Repeat, NavView::Automations, true))
                    .child(nav("rail-agent", IconName::Bot, NavView::Agent, true))
                    .child(div().w(px(24.)).h(px(1.)).my(px(6.)).bg(theme::border()))
                    .child(btn("rail-new", IconName::Plus, false).on_click(cx.listener(|this, _, _, cx| {
                        if let Some(prev) = this.active.take() {
                            this.activity_left(&prev);
                        }
                        this.nav = NavView::Sessions;
                        cx.notify();
                    })))
                    .child(btn("rail-show", IconName::PanelLeftOpen, false).on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx)))),
            )
            .child(div().flex_1())
            .child(
                div()
                    .w(px(40.))
                    .pt(px(8.))
                    .border_t_1()
                    .border_color(theme::border())
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(4.))
                    .child(btn("rail-memory", IconName::Brain, false).on_click(cx.listener(|this, _, window, cx| {
                        this.open_modal(crate::overlays::Modal::Memory, window, cx)
                    })))
                    .child(btn("rail-skills", IconName::Sparkles, false).on_click(cx.listener(|this, _, window, cx| {
                        this.open_modal(crate::overlays::Modal::Skills, window, cx)
                    })))
                    .child(btn("rail-settings", IconName::Settings, false).on_click(cx.listener(|this, _, window, cx| {
                        this.open_modal(crate::overlays::Modal::Settings, window, cx)
                    }))),
            )
    }

    pub(crate) fn render_section(&self, sec: &Section, first: bool, now: f64, cx: &mut Context<Self>) -> impl IntoElement {
        let open = !self.collapsed_projects.contains(&sec.key);
        let hex = sec.color.as_deref().and_then(tree::group_hex);
        let key = sec.key.clone();
        let badge = if sec.key == "__none__" {
            div().size(px(14.)).rounded(px(4.)).border_1().border_dashed().border_color(theme::zinc_600())
        } else {
            div()
                .size(px(14.))
                .rounded(px(4.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .font_family(theme::FONT_MONO)
                .text_size(px(9.))
                .font_weight(FontWeight::SEMIBOLD)
                .bg(hex.map(|h| Hsla::from(rgb(h))).unwrap_or_else(|| theme::surface_lighter().into()))
                .text_color(if hex.is_some() { theme::base() } else { theme::zinc_300() })
                .child(sec.name.trim().chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default())
        };
        let header = div()
            .id(SharedString::from(format!("proj-{}", sec.key)))
            .w_full()
            .h(px(26.))
            .px(px(8.))
            .rounded(px(6.))
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(px(11.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme::zinc_500())
            .hover(|s| s.text_color(theme::zinc_300()))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.collapsed_projects.remove(&key) {
                    this.collapsed_projects.insert(key.clone());
                }
                cx.notify();
            }))
            .child(badge)
            .child(div().flex_1().truncate().child(sec.name.to_uppercase()))
            .child(div().text_color(theme::zinc_600()).font_weight(FontWeight::NORMAL).child(sec.count.to_string()))
            .child(chevron(open));
        let mut body = div().flex().flex_col().gap(px(1.)).when(!first, |d| d.mt(px(8.))).child(header);
        if open {
            let mut rail = rail(0);
            if sec.nodes.is_empty() {
                rail = rail.child(div().px(px(8.)).py(px(4.)).text_size(px(12.)).text_color(theme::zinc_600()).child("No open sessions"));
            }
            for node in &sec.nodes {
                rail = rail.child(self.render_node(node, now, cx));
            }
            body = body.child(rail);
        }
        body
    }

    pub(crate) fn render_node(&self, node: &Node, now: f64, cx: &mut Context<Self>) -> AnyElement {
        match node {
            Node::Session { session, pinned, .. } => self.render_session_row(session, *pinned, now, cx).into_any_element(),
            Node::Group { group, depth, children, count } => {
                let expanded = self.expanded_groups.contains(&group.id);
                let gid = group.id.clone();
                let row = div()
                    .id(SharedString::from(format!("grp-{}", group.id)))
                    .w_full()
                    .h(px(30.))
                    .px(px(8.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .text_size(px(13.))
                    .text_color(theme::zinc_300())
                    .hover(|s| s.bg(theme::surface_light()))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.expanded_groups.remove(&gid) {
                            this.expanded_groups.insert(gid.clone());
                        }
                        cx.notify();
                    }))
                    .child(icon(if expanded { IconName::FolderOpen } else { IconName::Folder }, 15., theme::zinc_500()))
                    .child(div().flex_1().min_w_0().truncate().child(group.name.clone()))
                    .children(self.group_remote_badge(group, children))
                    .child(div().text_size(px(11.)).text_color(theme::zinc_600()).child(count.to_string()))
                    .child(chevron(expanded));
                let mut col = div().flex().flex_col().gap(px(2.)).child(row);
                if expanded {
                    let mut r = rail(depth + 1);
                    for child in children {
                        r = r.child(self.render_node(child, now, cx));
                    }
                    col = col.child(r);
                }
                col.into_any_element()
            }
        }
    }

    pub(crate) fn render_session_row(&self, s: &SessionInfo, pinned: bool, now: f64, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.nav == NavView::Sessions && self.active.as_deref() == Some(s.id.as_str());
        let streaming = self.chats.get(&s.id).is_some_and(|c| c.streaming);
        let id = s.id.clone();
        let age = tree::format_age(if s.last_sent_at > 0.0 { s.last_sent_at } else { s.updated_at }, now);
        let dot_color = if streaming { theme::dot_run() } else { theme::dot_idle() };
        div()
            .id(SharedString::from(format!("tab-{}", s.id)))
            .group("tab")
            .w_full()
            .h(px(30.))
            .px(px(8.))
            .rounded(px(6.))
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(px(13.))
            .text_color(if active { theme::zinc_100() } else { theme::zinc_400() })
            .when(active, |d| d.bg(theme::surface_light()).border_1().border_color(theme::border()))
            .hover(|st| st.bg(theme::surface_light()).text_color(theme::zinc_200()))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.select_session(id.clone(), cx)))
            .child(
                div()
                    .size(px(7.))
                    .flex_none()
                    .rounded_full()
                    .border_1()
                    .border_color(dot_color)
                    .when(streaming, |d| d.bg(dot_color)),
            )
            .child(div().flex_1().min_w_0().truncate().child(s.name.clone()))
            .children(self.session_remote_badge(s))
            .when(pinned && !active, |d| d.child(icon(IconName::Pin, 11., theme::zinc_500())))
            .when(active, |d| d.child(icon(IconName::X, 14., theme::zinc_400())))
            .when(!active, |d| d.child(div().text_size(px(11.)).text_color(theme::zinc_600()).child(age)))
    }
}

pub(crate) fn logo_mark() -> impl IntoElement {
    div()
        .size(px(20.))
        .rounded(px(5.))
        .bg(gpui_kit::white())
        .flex()
        .items_center()
        .justify_center()
        .child(div().size(px(8.)).rounded(px(2.)).bg(theme::base()))
}

pub(crate) fn chevron(open: bool) -> impl IntoElement {
    icon(if open { IconName::ChevronDown } else { IconName::ChevronRight }, 12., theme::zinc_600())
}

/// `.tree-rail`: indent plus a hairline on the left, tighter past depth 3.
pub(crate) fn rail(depth: usize) -> Div {
    let d = div().flex().flex_col().gap(px(1.)).border_l_1().border_color(theme::border());
    if depth >= 3 { d.pl(px(6.)).ml(px(6.)) } else { d.pl(px(10.)).ml(px(15.)) }
}
