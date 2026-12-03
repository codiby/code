//! Arc Spaces sidebar (`TabBar.tsx` reimagined with spatial chrome):
//! unified ⌘K pill, global Favorites grid, active Space header with tint
//! customizer, Pinned vs. Today split (+ Clear), and bottom Space switcher
//! rail with live cross-Space activity badges.

use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::api::SessionInfo;
use crate::app::{CodibyApp, now_ms};
use crate::format::short_cwd;
use crate::model::NavView;
use crate::spaces::{self, SpaceActivity, SpacePalette, partition_pinned_and_today, space_initial};
use crate::theme;
use crate::tree::{self, Node, Section};
use crate::ui::{icon, pill_badge};
use crate::views::activity::Dot;

impl CodibyApp {
    // ── Sidebar ────────────────────────────────────────────────────────────

    pub(crate) fn render_sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let pal = self.active_space_palette();
        if self.layout.sidebar_collapsed {
            return self.render_sidebar_rail(&pal, cx).into_any_element();
        }
        let now = now_ms();
        let inbox_count = self.inbox_count();
        let agent_online = self.agent.is_online();

        // 1. Unified ⌘K Command Pill (Arc URL-bar style).
        let cmd_pill = div()
            .id("sidebar-cmd-pill")
            .h(px(30.))
            .mx(px(8.))
            .px(px(9.))
            .rounded(px(8.))
            .bg(pal.tile_bg)
            .border_1()
            .border_color(pal.shell_border)
            .hover(move |s| s.bg(pal.tile_hover))
            .cursor_pointer()
            .flex()
            .items_center()
            .gap(px(7.))
            .on_click(cx.listener(|this, _, window, cx| {
                this.toggle_palette(window, cx);
                cx.notify();
            }))
            .child(icon(IconName::Search, 13., theme::zinc_400()))
            .child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(theme::zinc_400()).child("Jump or run…"))
            .child(crate::ui::kbd("⌘K"));

        // 2. Global Favorites Grid (always visible across every Space).
        let fav_tile = |id: &'static str, glyph: IconName, label: &'static str, view: NavView, badge: Option<AnyElement>| {
            let active = self.nav == view;
            div()
                .id(id)
                .relative()
                .flex_1()
                .min_w_0()
                .h(px(42.))
                .rounded(px(9.))
                .bg(if active { pal.row_active } else { pal.tile_bg })
                .border_1()
                .border_color(if active { pal.accent_border } else { pal.shell_border })
                .hover(move |s| s.bg(pal.tile_hover))
                .cursor_pointer()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(2.))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.nav = if this.nav == view && view != NavView::Sessions {
                        NavView::Sessions
                    } else {
                        view
                    };
                    this.views_on_nav(this.nav, cx);
                    cx.notify();
                }))
                .child(icon(glyph, 14., if active { pal.accent } else { theme::zinc_300() }))
                .child(
                    div()
                        .max_w_full()
                        .px(px(2.))
                        .truncate()
                        .text_size(px(9.5))
                        .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                        .text_color(if active { theme::zinc_100() } else { theme::zinc_400() })
                        .child(label),
                )
                .children(badge)
        };

        let inbox_badge = (inbox_count > 0).then(|| {
            let txt = if inbox_count > 99 { "99+".to_string() } else { inbox_count.to_string() };
            div()
                .absolute()
                .top(px(-4.))
                .right(px(-3.))
                .min_w(px(14.))
                .h(px(14.))
                .px(px(3.5))
                .rounded_full()
                .bg(pal.accent)
                .border_1()
                .border_color(pal.shell_bg)
                .text_size(px(8.5))
                .font_weight(FontWeight::BOLD)
                .text_color(gpui_kit::white())
                .flex()
                .items_center()
                .justify_center()
                .child(txt)
                .into_any_element()
        });

        let agent_dot = agent_online.then(|| {
            div()
                .absolute()
                .top(px(5.))
                .right(px(5.))
                .size(px(5.5))
                .rounded_full()
                .bg(theme::dot_run())
                .into_any_element()
        });

        let favorites = div()
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(5.))
            .child(fav_tile("fav-inbox", IconName::Inbox, "Inbox", NavView::Inbox, inbox_badge))
            .child(fav_tile("fav-board", IconName::SquareKanban, "Board", NavView::Board, None))
            .child(fav_tile("fav-agent", IconName::Bot, "Agent", NavView::Agent, agent_dot))
            .child(fav_tile("fav-auto", IconName::Repeat, "Auto", NavView::Automations, None))
            .child(fav_tile("fav-overview", IconName::LayoutGrid, "Home", NavView::Overview, None));

        // 3. Active Space Header + Scrollable Content (Pinned vs. Today, or All Spaces).
        let space_header = self.render_space_header(&pal, cx);
        let mut tree_scroll = div()
            .id("sidebar-tree")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(8.))
            .pb(px(8.))
            .flex()
            .flex_col()
            .gap(px(2.));

        if let Some(sec) = self.active_space_section() {
            let (pinned_nodes, today_sessions) = partition_pinned_and_today(&sec.nodes);
            if !pinned_nodes.is_empty() {
                tree_scroll = tree_scroll.child(
                    div()
                        .px(px(6.))
                        .pt(px(2.))
                        .pb(px(3.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(div().text_size(px(10.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::zinc_500()).child("PINNED"))
                        .child(div().font_family(theme::FONT_MONO).text_size(px(10.)).text_color(theme::zinc_600()).child(pinned_nodes.len().to_string())),
                );
                for node in pinned_nodes {
                    tree_scroll = tree_scroll.child(self.render_node(node, now, &pal, cx));
                }
            }

            // Arc Today Divider + Clear button.
            let clearable = self.clearable_today_sessions().len();
            tree_scroll = tree_scroll.child(
                div()
                    .mt(px(8.))
                    .mb(px(3.))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .child(div().text_size(px(10.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::zinc_500()).child("TODAY"))
                    .child(div().flex_1().h(px(1.)).bg(pal.divider))
                    .when(clearable > 0, |d| {
                        d.child(
                            div()
                                .id("space-clear-today")
                                .px(px(5.))
                                .py(px(1.))
                                .rounded(px(4.))
                                .text_size(px(10.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::zinc_500())
                                .hover(move |s| s.bg(pal.row_hover).text_color(theme::zinc_100()))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| this.clear_today_in_active_space(cx)))
                                .child("Clear"),
                        )
                    }),
            );

            tree_scroll = tree_scroll.child(self.render_new_session_button(&pal, cx));

            if today_sessions.is_empty() && sec.nodes.is_empty() {
                tree_scroll = tree_scroll.child(
                    div()
                        .px(px(8.))
                        .py(px(10.))
                        .text_size(px(12.))
                        .text_color(theme::zinc_500())
                        .child("No open sessions in this Space"),
                );
            } else {
                for s in today_sessions {
                    tree_scroll = tree_scroll.child(self.render_session_row(s, false, now, &pal, cx));
                }
            }
        } else {
            // All Spaces mode: full multi-project tree with Space color badges.
            tree_scroll = tree_scroll.child(self.render_new_session_button(&pal, cx));
            for (i, sec) in self.sections.iter().enumerate() {
                tree_scroll = tree_scroll.child(self.render_section(sec, i == 0, now, &pal, cx));
            }
        }

        // 4. Bottom Arc Space Switcher Rail + Compact Footer.
        let footer = self.render_space_footer(&pal, cx);

        div()
            .relative()
            .w(px(self.layout.sidebar_w))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(8.))
            .pt(px(4.))
            .bg(pal.shell_bg)
            .child(cmd_pill)
            .child(favorites)
            .child(space_header)
            .child(tree_scroll)
            .child(footer)
            // Last, so it sits over the tree's scrollbar.
            .child(self.sidebar_handle(cx))
            .into_any_element()
    }

    fn render_space_header(&self, pal: &SpacePalette, cx: &mut Context<Self>) -> AnyElement {
        if let Some(sec) = self.active_space_section() {
            let subtitle = self
                .project_for_space(&sec.key)
                .and_then(|p| p.folders.first())
                .map(|f| short_cwd(f))
                .unwrap_or_else(|| format!("{} open", sec.count));
            div()
                .px(px(10.))
                .pt(px(2.))
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .size(px(24.))
                        .flex_none()
                        .rounded(px(7.))
                        .bg(pal.accent_soft)
                        .border_1()
                        .border_color(pal.accent_border)
                        .flex()
                        .items_center()
                        .justify_center()
                        .font_family(theme::FONT_MONO)
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.accent)
                        .child(space_initial(&sec.name)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .truncate()
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::zinc_100())
                                .child(sec.name.clone()),
                        )
                        .child(
                            div()
                                .truncate()
                                .font_family(theme::FONT_MONO)
                                .text_size(px(10.))
                                .text_color(theme::zinc_500())
                                .child(subtitle),
                        ),
                )
                .child(
                    div()
                        .id("space-tint-btn")
                        .size(px(24.))
                        .flex_none()
                        .rounded(px(6.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(self.spaces.tint_popover, |d| d.bg(pal.row_active))
                        .hover(move |s| s.bg(pal.row_hover))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.spaces.tint_popover = !this.spaces.tint_popover;
                            this.spaces.switcher_open = false;
                            cx.notify();
                        }))
                        .child(icon(IconName::Palette, 13., if self.spaces.tint_popover { pal.accent } else { theme::zinc_400() })),
                )
                .into_any_element()
        } else {
            let total: usize = self.space_sections().iter().map(|s| s.count).sum();
            let space_count = self.space_sections().len();
            div()
                .px(px(10.))
                .pt(px(2.))
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .size(px(24.))
                        .flex_none()
                        .rounded(px(7.))
                        .bg(pal.tile_bg)
                        .border_1()
                        .border_color(pal.shell_border)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon(IconName::Layers, 13., theme::zinc_300())),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::zinc_100()).child("All Spaces"))
                        .child(
                            div()
                                .font_family(theme::FONT_MONO)
                                .text_size(px(10.))
                                .text_color(theme::zinc_500())
                                .child(format!("{space_count} spaces · {total} open")),
                        ),
                )
                .into_any_element()
        }
    }

    fn render_new_session_button(&self, pal: &SpacePalette, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.active.is_none() && self.nav == NavView::Sessions;
        div()
            .id("new-session")
            .w_full()
            .h(px(30.))
            .px(px(8.))
            .rounded(px(7.))
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(px(12.5))
            .text_color(if active { theme::zinc_100() } else { theme::zinc_400() })
            .when(active, |d| d.bg(pal.row_active))
            .hover(move |s| s.bg(pal.row_hover).text_color(theme::zinc_100()))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| this.new_session_in_active_space(cx)))
            .child(icon(IconName::Plus, 14., if active { pal.accent } else { theme::zinc_500() }))
            .child("New Session")
    }

    fn render_space_footer(&self, pal: &SpacePalette, cx: &mut Context<Self>) -> Div {
        let mut pills = div()
            .id("space-rail-pills")
            .flex_1()
            .min_w_0()
            .overflow_x_scroll()
            .flex()
            .items_center()
            .gap(px(3.));

        // "All Spaces" pill (⌃`).
        let all_active = self.spaces.active.is_none();
        pills = pills.child(
            div()
                .id("space-pill-all")
                .relative()
                .size(px(28.))
                .flex_none()
                .rounded(px(7.))
                .bg(if all_active { pal.row_active } else { gpui_kit::rgba(0x00000000) })
                .border_1()
                .border_color(if all_active { pal.accent_border } else { gpui_kit::rgba(0x00000000) })
                .hover(move |s| s.bg(pal.row_hover))
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .on_click(cx.listener(|this, _, _, cx| this.select_space(None, cx)))
                .child(icon(IconName::Layers, 13., if all_active { theme::zinc_100() } else { theme::zinc_400() }))
                .when(all_active, |d| {
                    d.child(div().absolute().bottom(px(2.)).w(px(10.)).h(px(2.)).rounded_full().bg(pal.accent))
                }),
        );

        // Per-Space pills with cross-Space activity badges!
        for sec in self.space_sections() {
            let active = self.spaces.active.as_deref() == Some(sec.key.as_str());
            let sp_pal = spaces::palette_for(Some(self.space_swatch(sec)));
            let act = self.space_activity(sec);
            let key = sec.key.clone();
            pills = pills.child(
                div()
                    .id(SharedString::from(format!("space-pill-{}", sec.key)))
                    .relative()
                    .size(px(28.))
                    .flex_none()
                    .rounded(px(7.))
                    .bg(if active { sp_pal.accent_soft } else { gpui_kit::rgba(0x00000000) })
                    .border_1()
                    .border_color(if active { sp_pal.accent_border } else { gpui_kit::rgba(0x00000000) })
                    .hover(move |s| s.bg(pal.row_hover))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_click(cx.listener(move |this, _, _, cx| this.select_space(Some(key.clone()), cx)))
                    .child(
                        div()
                            .font_family(theme::FONT_MONO)
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if active { sp_pal.accent } else { theme::zinc_400() })
                            .child(space_initial(&sec.name)),
                    )
                    .when(act != SpaceActivity::None, |d| {
                        let dot_c = if act == SpaceActivity::Attention { theme::dot_wait() } else { theme::dot_run() };
                        d.child(
                            div()
                                .absolute()
                                .top(px(3.))
                                .right(px(3.))
                                .size(px(5.5))
                                .rounded_full()
                                .bg(dot_c),
                        )
                    })
                    .when(active, |d| {
                        d.child(div().absolute().bottom(px(2.)).w(px(10.)).h(px(2.)).rounded_full().bg(sp_pal.accent))
                    }),
            );
        }

        let util_btn = |id: &'static str, glyph: IconName| {
            div()
                .id(id)
                .size(px(26.))
                .flex_none()
                .rounded(px(6.))
                .flex()
                .items_center()
                .justify_center()
                .hover(move |s| s.bg(pal.row_hover))
                .cursor_pointer()
                .child(icon(glyph, 14., theme::zinc_400()))
        };

        div()
            .mx(px(8.))
            .mb(px(8.))
            .pt(px(6.))
            .border_t_1()
            .border_color(pal.divider)
            .flex()
            .flex_col()
            .gap(px(5.))
            .child(self.render_usage_chip(cx))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(pills)
                    .child(div().w(px(1.)).h(px(16.)).bg(pal.divider))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(1.))
                            .child(util_btn("memory", IconName::Brain).on_click(cx.listener(|this, _, window, cx| {
                                this.open_modal(crate::overlays::Modal::Memory, window, cx)
                            })))
                            .child(util_btn("skills", IconName::Sparkles).on_click(cx.listener(|this, _, window, cx| {
                                this.open_modal(crate::overlays::Modal::Skills, window, cx)
                            })))
                            .child(util_btn("settings", IconName::Settings).on_click(cx.listener(|this, _, window, cx| {
                                this.open_modal(crate::overlays::Modal::Settings, window, cx)
                            }))),
                    ),
            )
    }

    /// The collapsed sidebar (`TabBar.tsx` `collapsed`): a 72px icon rail with
    /// global nav views, Space switcher pills with live badges, and overlays.
    fn render_sidebar_rail(&self, pal: &SpacePalette, cx: &mut Context<Self>) -> impl IntoElement {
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
                .when(active, |d| d.bg(pal.row_active))
                .hover(move |s| s.bg(pal.row_hover))
                .cursor_pointer()
                .child(icon(glyph, 16., if active { pal.accent } else { theme::zinc_400() }))
        };
        let nav = |id: &'static str, glyph, view: NavView, toggles: bool| {
            let active = self.nav == view;
            btn(id, glyph, active).on_click(cx.listener(move |this, _, _, cx| {
                let v = if toggles && this.nav == view { NavView::Sessions } else { view };
                this.nav = v;
                this.views_on_nav(v, cx);
                cx.notify();
            }))
        };

        let mut rail_spaces = div().flex().flex_col().items_center().gap(px(4.));
        let all_active = self.spaces.active.is_none();
        rail_spaces = rail_spaces.child(
            div()
                .id("rail-space-all")
                .size(px(30.))
                .rounded(px(7.))
                .when(all_active, |d| d.bg(pal.row_active).border_1().border_color(pal.accent_border))
                .hover(move |s| s.bg(pal.row_hover))
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .on_click(cx.listener(|this, _, _, cx| this.select_space(None, cx)))
                .child(icon(IconName::Layers, 13., if all_active { theme::zinc_100() } else { theme::zinc_400() })),
        );
        for sec in self.space_sections().into_iter().take(6) {
            let active = self.spaces.active.as_deref() == Some(sec.key.as_str());
            let sp_pal = spaces::palette_for(Some(self.space_swatch(sec)));
            let act = self.space_activity(sec);
            let key = sec.key.clone();
            rail_spaces = rail_spaces.child(
                div()
                    .id(SharedString::from(format!("rail-space-{}", sec.key)))
                    .relative()
                    .size(px(30.))
                    .rounded(px(7.))
                    .when(active, |d| d.bg(sp_pal.accent_soft).border_1().border_color(sp_pal.accent_border))
                    .hover(move |s| s.bg(pal.row_hover))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .justify_center()
                    .on_click(cx.listener(move |this, _, _, cx| this.select_space(Some(key.clone()), cx)))
                    .child(
                        div()
                            .font_family(theme::FONT_MONO)
                            .text_size(px(11.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(if active { sp_pal.accent } else { theme::zinc_400() })
                            .child(space_initial(&sec.name)),
                    )
                    .when(act != SpaceActivity::None, |d| {
                        let dot_c = if act == SpaceActivity::Attention { theme::dot_wait() } else { theme::dot_run() };
                        d.child(div().absolute().top(px(3.)).right(px(3.)).size(px(5.5)).rounded_full().bg(dot_c))
                    }),
            );
        }

        div()
            .w(px(crate::layout::SIDEBAR_RAIL))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .items_center()
            .pb(px(8.))
            .bg(pal.shell_bg)
            .child(
                div()
                    .id("rail-brand")
                    .h(px(32.))
                    .mt(px(4.))
                    .mb(px(6.))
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
                    .child(nav("rail-inbox", IconName::Inbox, NavView::Inbox, false).when(inbox_count > 0, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(-4.))
                                .right(px(-6.))
                                .child(pill_badge(if inbox_count > 99 { "99+".to_string() } else { inbox_count.to_string() })),
                        )
                    }))
                    .child(nav("rail-board", IconName::SquareKanban, NavView::Board, true))
                    .child(nav("rail-agent", IconName::Bot, NavView::Agent, true))
                    .child(nav("rail-automations", IconName::Repeat, NavView::Automations, true))
                    .child(nav("rail-overview", IconName::LayoutGrid, NavView::Overview, false))
                    .child(div().w(px(24.)).h(px(1.)).my(px(4.)).bg(pal.divider))
                    .child(rail_spaces)
                    .child(div().w(px(24.)).h(px(1.)).my(px(4.)).bg(pal.divider))
                    .child(btn("rail-new", IconName::Plus, false).on_click(cx.listener(|this, _, _, cx| {
                        this.new_session_in_active_space(cx);
                    })))
                    .child(btn("rail-show", IconName::PanelLeftOpen, false).on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx)))),
            )
            .child(div().flex_1())
            .child(
                div()
                    .w(px(40.))
                    .pt(px(8.))
                    .border_t_1()
                    .border_color(pal.divider)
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

    pub(crate) fn render_section(&self, sec: &Section, first: bool, now: f64, pal: &SpacePalette, cx: &mut Context<Self>) -> impl IntoElement {
        let open = !self.collapsed_projects.contains(&sec.key);
        let sp_pal = spaces::palette_for(Some(self.space_swatch(sec)));
        let key = sec.key.clone();
        let focus_key = sec.key.clone();
        let badge = if sec.key == "__none__" {
            div().size(px(16.)).rounded(px(4.)).border_1().border_dashed().border_color(theme::zinc_600())
        } else {
            div()
                .size(px(16.))
                .rounded(px(4.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .font_family(theme::FONT_MONO)
                .text_size(px(9.5))
                .font_weight(FontWeight::SEMIBOLD)
                .bg(sp_pal.accent_soft)
                .border_1()
                .border_color(sp_pal.accent_border)
                .text_color(sp_pal.accent)
                .child(space_initial(&sec.name))
        };
        let header = div()
            .id(SharedString::from(format!("proj-{}", sec.key)))
            .w_full()
            .h(px(27.))
            .px(px(6.))
            .rounded(px(6.))
            .flex()
            .items_center()
            .gap(px(7.))
            .text_size(px(11.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme::zinc_400())
            .hover(move |s| s.bg(pal.row_hover).text_color(theme::zinc_200()))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.collapsed_projects.remove(&key) {
                    this.collapsed_projects.insert(key.clone());
                }
                cx.notify();
            }))
            .child(badge)
            .child(div().flex_1().truncate().child(sec.name.clone()))
            .when(sec.key != "__disposables__", |d| {
                d.child(
                    div()
                        .id(SharedString::from(format!("proj-enter-{}", sec.key)))
                        .px(px(5.))
                        .py(px(1.))
                        .rounded(px(4.))
                        .text_size(px(9.5))
                        .text_color(theme::zinc_500())
                        .hover(move |s| s.bg(sp_pal.accent_soft).text_color(sp_pal.accent))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.select_space(Some(focus_key.clone()), cx);
                        }))
                        .child("Focus"),
                )
            })
            .child(div().font_family(theme::FONT_MONO).text_size(px(10.5)).text_color(theme::zinc_600()).child(sec.count.to_string()))
            .child(chevron(open));
        let mut body = div().flex().flex_col().gap(px(1.)).when(!first, |d| d.mt(px(8.))).child(header);
        if open {
            let mut r = rail(0, pal.divider);
            if sec.nodes.is_empty() {
                r = r.child(div().px(px(8.)).py(px(4.)).text_size(px(12.)).text_color(theme::zinc_600()).child("No open sessions"));
            }
            for node in &sec.nodes {
                r = r.child(self.render_node(node, now, pal, cx));
            }
            body = body.child(r);
        }
        body
    }

    pub(crate) fn render_node(&self, node: &Node, now: f64, pal: &SpacePalette, cx: &mut Context<Self>) -> AnyElement {
        match node {
            Node::Session { session, pinned, .. } => self.render_session_row(session, *pinned, now, pal, cx).into_any_element(),
            Node::Group { group, depth, children, count } => {
                let expanded = self.expanded_groups.contains(&group.id);
                let gid = group.id.clone();
                let folder_color = if pal.is_tinted { pal.accent } else { theme::zinc_400() };
                let row = div()
                    .id(SharedString::from(format!("grp-{}", group.id)))
                    .w_full()
                    .h(px(30.))
                    .px(px(8.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::zinc_200())
                    .hover(move |s| s.bg(pal.row_hover))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.expanded_groups.remove(&gid) {
                            this.expanded_groups.insert(gid.clone());
                        }
                        cx.notify();
                    }))
                    .child(chevron(expanded))
                    .child(icon(if expanded { IconName::FolderOpen } else { IconName::Folder }, 14., folder_color))
                    .child(div().flex_1().min_w_0().truncate().child(group.name.clone()))
                    .children(self.group_remote_badge(group, children))
                    .child(div().font_family(theme::FONT_MONO).text_size(px(10.5)).text_color(theme::zinc_500()).child(count.to_string()));
                let mut col = div().flex().flex_col().gap(px(1.)).child(row);
                if expanded {
                    let mut r = rail(depth + 1, pal.divider);
                    for child in children {
                        r = r.child(self.render_node(child, now, pal, cx));
                    }
                    col = col.child(r);
                }
                col.into_any_element()
            }
        }
    }

    pub(crate) fn render_session_row(&self, s: &SessionInfo, pinned: bool, now: f64, pal: &SpacePalette, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.nav == NavView::Sessions && self.active.as_deref() == Some(s.id.as_str());
        let dot = self.dot_state(s);
        let id = s.id.clone();
        let pin_id = s.id.clone();
        let age = tree::format_age(if s.last_sent_at > 0.0 { s.last_sent_at } else { s.updated_at }, now);

        let (dot_color, dot_filled) = match dot {
            Dot::Working => (theme::dot_run(), true),
            Dot::Waiting => (theme::dot_wait(), true),
            Dot::Error => (theme::dot_err(), true),
            Dot::Starting => (theme::dot_wait(), false),
            Dot::Done => (theme::dot_run(), false),
            Dot::Idle | Dot::Off => (theme::dot_idle(), false),
        };

        let pin_btn = div()
            .id(SharedString::from(format!("pin-{}", s.id)))
            .size(px(20.))
            .rounded(px(5.))
            .flex()
            .items_center()
            .justify_center()
            .hover(move |st| st.bg(pal.tile_hover))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.toggle_pin_session(&pin_id, cx);
            }))
            .child(icon(IconName::Pin, 11., if pinned { pal.accent } else { theme::zinc_500() }));

        div()
            .id(SharedString::from(format!("tab-{}", s.id)))
            .group("tab")
            .w_full()
            .h(px(30.))
            .px(px(8.))
            .rounded(px(7.))
            .flex()
            .items_center()
            .gap(px(8.))
            .text_size(px(12.5))
            .text_color(if active { theme::zinc_100() } else { theme::zinc_400() })
            .when(active, |d| {
                d.bg(pal.row_active)
                    .border_1()
                    .border_color(if pal.is_tinted { pal.accent_border } else { pal.shell_border })
                    .font_weight(FontWeight::MEDIUM)
            })
            .hover(move |st| st.bg(pal.row_hover).text_color(theme::zinc_200()))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.select_session(id.clone(), cx)))
            .child(
                div()
                    .size(px(7.))
                    .flex_none()
                    .rounded_full()
                    .border_1()
                    .border_color(dot_color)
                    .when(dot_filled, |d| d.bg(dot_color)),
            )
            .child(div().flex_1().min_w_0().truncate().child(s.name.clone()))
            .children(self.session_remote_badge(s))
            .when(pinned || active, |d| d.child(pin_btn))
            .when(!active && !pinned, |d| {
                d.child(div().text_size(px(10.5)).text_color(theme::zinc_500()).child(age))
            })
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
    icon(if open { IconName::ChevronDown } else { IconName::ChevronRight }, 12., theme::zinc_500())
}

/// `.tree-rail`: indent plus a hairline on the left, tighter past depth 3.
pub(crate) fn rail(depth: usize, border_color: Rgba) -> Div {
    let d = div().flex().flex_col().gap(px(1.)).border_l_1().border_color(border_color);
    if depth >= 3 { d.pl(px(6.)).ml(px(6.)) } else { d.pl(px(10.)).ml(px(13.)) }
}
