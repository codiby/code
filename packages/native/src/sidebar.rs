//! Arc Spaces sidebar (`TabBar.tsx` reimagined with spatial chrome):
//! unified ⌘K pill, global Favorites grid, active Space header with tint
//! customizer, Pinned vs. Today split (+ Clear), and bottom Space switcher
//! rail with live cross-Space activity badges.

use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::api::SessionInfo;
use crate::app::{CodibyApp, now_ms};
use crate::format::short_cwd;
use crate::model::NavView;
use crate::spaces::{self, MAX_SPLIT_CHATS, SpaceActivity, SpacePalette, partition_pinned_and_today, space_initial};
use crate::theme;
use crate::tree::{self, Node, Section};
use crate::ui::icon;
use crate::views::activity::Dot;

/// Drag payload when dragging a session row in the sidebar to group into a Dia-style split pill.
#[derive(Clone, Debug)]
pub(crate) struct DraggedSession {
    pub id: String,
    pub name: String,
}

/// Floating ghost pill shown under the cursor while dragging a sidebar session.
struct DraggedSessionView {
    name: String,
}

impl Render for DraggedSessionView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let light = theme::is_light();
        div()
            .px(px(10.))
            .py(px(5.))
            .max_w(px(190.))
            .rounded(px(8.))
            .bg(if light { rgba(0xffffffec) } else { rgba(0x1f2128ee) })
            .border_1()
            .border_color(if light { rgba(0x0000001f) } else { rgba(0xffffff26) })
            .shadow(vec![BoxShadow {
                color: hsla(0., 0., 0., if light { 0.16 } else { 0.45 }),
                offset: point(px(0.), px(6.)),
                blur_radius: px(14.),
                spread_radius: px(-2.),
                inset: false,
            }])
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(px(11.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme::zinc_100())
            .child(div().size(px(6.)).flex_none().rounded_full().bg(theme::indigo_400()))
            .child(div().min_w_0().truncate().child(self.name.clone()))
    }
}

impl CodibyApp {
    // ── Sidebar ────────────────────────────────────────────────────────────

    pub(crate) fn render_sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let pal = self.active_space_palette();
        let openness = self.layout.sidebar_anim;
        if openness <= 0.005 {
            return div().into_any_element();
        }
        let now = now_ms();
        let inbox_count = self.inbox_count();
        let agent_online = self.agent.is_online();

        // 0. Arc Sidebar Top Chrome Row (clears macOS traffic lights on the left,
        //    draggable window handle, Theme toggle + Collapse Sidebar on the right).
        let chrome_btn = |id: &'static str, glyph: IconName| {
            div()
                .id(id)
                .size(px(26.))
                .rounded(px(7.))
                .flex()
                .items_center()
                .justify_center()
                .hover(move |s| s.bg(pal.row_hover))
                .cursor_pointer()
                .child(icon(glyph, 14., theme::zinc_400()))
        };
        let sidebar_top = div()
            .id("sidebar-top")
            .h(px(28.))
            .pl(px(74.))
            .pr(px(10.))
            .flex()
            .items_center()
            .justify_end()
            .gap(px(2.))
            .on_mouse_down(MouseButton::Left, |ev, window, _| {
                if ev.click_count == 2 {
                    window.titlebar_double_click();
                } else {
                    window.start_window_move();
                }
            })
            .child(
                chrome_btn("sidebar-theme", if theme::is_light() { IconName::Moon } else { IconName::Sun })
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_theme(cx))),
            )
            .child(
                chrome_btn("sidebar-collapse", IconName::PanelLeft)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx))),
            );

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
            .child(fav_tile("fav-agent", IconName::Bot, "Agent", NavView::Agent, agent_dot));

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

        // Compact group management bar (+ Group, Auto-group, Folder/Status mode toggle).
        let by_status = self.groups_ui.group_by_status;
        let grp_bar = div()
            .id("sidebar-group-toolbar")
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(4.))
            .drag_over::<crate::groups_ui::GroupDrag>(|s, _, _, _| s.bg(theme::rgba(0x7c5cff22)).rounded(px(6.)))
            .on_drop(cx.listener(|this, drag: &crate::groups_ui::GroupDrag, _, cx| {
                this.nest_group(&drag.id, None, cx);
            }))
            .child(
                div()
                    .id("sb-new-group")
                    .h(px(22.))
                    .px(px(6.))
                    .rounded(px(5.))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .text_size(px(11.))
                    .text_color(theme::zinc_400())
                    .hover(move |s| s.bg(pal.row_hover).text_color(theme::zinc_100()))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.create_tab_group(None, None, window, cx);
                    }))
                    .child(icon(IconName::FolderPlus, 11.5, theme::zinc_400()))
                    .child("Group"),
            )
            .child(
                div()
                    .id("sb-auto-group")
                    .h(px(22.))
                    .px(px(6.))
                    .rounded(px(5.))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .text_size(px(11.))
                    .text_color(theme::zinc_400())
                    .hover(move |s| s.bg(pal.row_hover).text_color(theme::zinc_100()))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_auto_group_modal(cx);
                    }))
                    .child(icon(IconName::Sparkles, 11.5, theme::zinc_400()))
                    .child("Auto"),
            )
            .child(div().flex_1())
            .child(
                div()
                    .id("sb-group-mode")
                    .h(px(22.))
                    .px(px(6.))
                    .rounded(px(5.))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .text_size(px(10.5))
                    .text_color(if by_status { pal.accent } else { theme::zinc_500() })
                    .when(by_status, |d| d.bg(pal.accent_soft))
                    .hover(move |s| s.bg(pal.row_hover).text_color(theme::zinc_200()))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.groups_ui.group_by_status = !this.groups_ui.group_by_status;
                        cx.notify();
                    }))
                    .child(if by_status { "By Status" } else { "By Folder" }),
            );

        if by_status {
            tree_scroll = tree_scroll.child(self.render_new_session_button(&pal, cx));
            let mut attention: Vec<&SessionInfo> = Vec::new();
            let mut working: Vec<&SessionInfo> = Vec::new();
            let mut idle: Vec<&SessionInfo> = Vec::new();
            let active_sec = self.active_space_section();
            let scope_ids: Option<std::collections::HashSet<String>> = active_sec.map(|sec| {
                let mut set = std::collections::HashSet::new();
                crate::spaces::visit_sessions(&sec.nodes, &mut |s| {
                    set.insert(s.id.clone());
                });
                set
            });
            for s in self.sessions.iter().filter(|s| s.status != "archived") {
                if let Some(ref allow) = scope_ids {
                    if !allow.contains(&s.id) {
                        continue;
                    }
                }
                match self.dot_state(s) {
                    Dot::Waiting | Dot::Error => attention.push(s),
                    Dot::Working | Dot::Starting => working.push(s),
                    Dot::Done | Dot::Idle | Dot::Off => idle.push(s),
                }
            }
            for (heading, mut bucket) in [("NEEDS ATTENTION", attention), ("WORKING", working), ("IDLE", idle)] {
                if bucket.is_empty() {
                    continue;
                }
                crate::tree::sort_by_recent(&mut bucket);
                tree_scroll = tree_scroll.child(
                    div()
                        .px(px(6.))
                        .pt(px(6.))
                        .pb(px(2.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(div().text_size(px(10.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::zinc_500()).child(heading))
                        .child(div().font_family(theme::FONT_MONO).text_size(px(10.)).text_color(theme::zinc_600()).child(bucket.len().to_string())),
                );
                for s in bucket {
                    if let Some(el) = self.render_session_or_split(s, false, now, &pal, cx) {
                        tree_scroll = tree_scroll.child(el);
                    }
                }
            }
        } else if let Some(sec) = self.active_space_section() {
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
                    if let Some(el) = self.render_node(node, now, &pal, cx) {
                        tree_scroll = tree_scroll.child(el);
                    }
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
                    if let Some(el) = self.render_session_or_split(s, false, now, &pal, cx) {
                        tree_scroll = tree_scroll.child(el);
                    }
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

        let inner = div()
            .relative()
            .w(px(self.layout.sidebar_w))
            .ml(px(-self.layout.sidebar_w * (1. - openness)))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(9.))
            .child(sidebar_top)
            .child(cmd_pill)
            .child(favorites)
            .child(space_header)
            .child(grp_bar)
            .child(tree_scroll)
            .child(footer)
            // Last, so it sits over the tree's scrollbar.
            .child(self.sidebar_handle(cx));

        // Slide inner off-left while clipping outer width smoothly (no per-descendant opacity pass).
        div()
            .w(px(self.layout.sidebar_w * openness))
            .h_full()
            .flex_none()
            .overflow_hidden()
            .child(inner)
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
            .flex_none()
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
            .on_click(cx.listener(|this, _, window, cx| {
                this.create_instant_session(cx);
                this.composer.update(cx, |s, cx| s.focus(window, cx));
            }))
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
            .mb(px(2.))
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
                            // Archived sessions: a quiet entry here; the view itself is full size.
                            .child(
                                util_btn("archived", IconName::Archive)
                                    .when(self.nav == NavView::Archived, |d| d.bg(pal.row_active))
                                    .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new("Archived sessions").build(window, cx))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.nav = if this.nav == NavView::Archived { NavView::Sessions } else { NavView::Archived };
                                        this.views_on_nav(this.nav, cx);
                                        cx.notify();
                                    })),
                            )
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
                if let Some(el) = self.render_node(node, now, pal, cx) {
                    r = r.child(el);
                }
            }
            body = body.child(r);
        }
        body
    }

    pub(crate) fn render_node(&self, node: &Node, now: f64, pal: &SpacePalette, cx: &mut Context<Self>) -> Option<AnyElement> {
        match node {
            Node::Session { session, pinned, .. } => self.render_session_or_split(session, *pinned, now, pal, cx),
            Node::Group { group, depth, children, count } => {
                let expanded = self.expanded_groups.contains(&group.id);
                let gid = group.id.clone();
                let gid_ctx = group.id.clone();
                let gid_dots = group.id.clone();
                let gid_drop_s = group.id.clone();
                let gid_drop_g = group.id.clone();
                let gid_can_g = group.id.clone();
                let gid_over_g = group.id.clone();
                let gid_missing = group.id.clone();
                let folder_color = crate::groups_ui::group_color_rgba(group.color.as_deref())
                    .unwrap_or_else(|| if pal.is_tinted { pal.accent } else { theme::zinc_400() });
                let is_remote = self.group_remote_badge(group, children).is_some();
                let missing_dir = crate::groups_ui::is_missing_local_dir(group.cwd.as_deref(), is_remote);

                if let Some(ren) = self.groups_ui.renaming_group.as_ref().filter(|r| r.group_id == group.id) {
                    let row = div()
                        .id(SharedString::from(format!("grp-ren-{}", group.id)))
                        .w_full()
                        .h(px(30.))
                        .px(px(6.))
                        .rounded(px(7.))
                        .bg(pal.row_active)
                        .border_1()
                        .border_color(pal.accent_border)
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| {
                            if ev.keystroke.key == "escape" {
                                this.cancel_rename_group(cx);
                                cx.stop_propagation();
                            }
                        }))
                        .child(crate::groups_ui::render_group_glyph(group.icon.as_deref(), expanded, folder_color))
                        .child(div().flex_1().min_w_0().child(Input::new(&ren.input).appearance(false).text_size(px(12.5))));
                    return Some(row.into_any_element());
                }

                let drag_payload = crate::groups_ui::GroupDrag { id: group.id.clone(), name: group.name.clone() };
                let accent = pal.accent;
                let accent_soft = pal.accent_soft;
                let glyph_el: AnyElement =
                    crate::groups_ui::render_group_glyph(group.icon.as_deref(), expanded, folder_color);
                let row = div()
                    .id(SharedString::from(format!("grp-{}", group.id)))
                    .group("grp")
                    .w_full()
                    .h(px(30.))
                    .px(px(8.))
                    .rounded(px(7.))
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::zinc_200())
                    .hover(move |s| s.bg(pal.row_hover))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                        if ev.modifiers().alt {
                            this.toggle_group_deep(&gid, cx);
                        } else {
                            if !this.expanded_groups.remove(&gid) {
                                this.expanded_groups.insert(gid.clone());
                            }
                            cx.notify();
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.open_group_menu(gid_ctx.clone(), ev.position, cx);
                        }),
                    )
                    .on_drag(drag_payload, |d, _, _, cx| {
                        let name = d.name.clone();
                        cx.new(move |_| crate::groups_ui::GroupDragGhost(name))
                    })
                    .can_drop(move |val, _, _| {
                        val.downcast_ref::<DraggedSession>().is_some()
                            || val.downcast_ref::<crate::groups_ui::GroupDrag>().is_some_and(|g| g.id != gid_can_g)
                    })
                    .drag_over::<DraggedSession>(move |s, _, _, _| s.bg(accent_soft).border_1().border_color(accent))
                    .drag_over::<crate::groups_ui::GroupDrag>(move |s, d, _, _| {
                        if d.id != gid_over_g { s.bg(accent_soft).border_1().border_color(accent) } else { s }
                    })
                    .on_drop(cx.listener(move |this, drag: &DraggedSession, _, cx| {
                        this.move_session_to_group(&drag.id, Some(&gid_drop_s), cx);
                    }))
                    .on_drop(cx.listener(move |this, drag: &crate::groups_ui::GroupDrag, _, cx| {
                        this.nest_group(&drag.id, Some(&gid_drop_g), cx);
                    }))
                    .child(chevron(expanded))
                    .child(glyph_el)
                    .child(div().flex_1().min_w_0().truncate().child(group.name.clone()))
                    .when(missing_dir, |d| {
                        d.child(
                            div()
                                .id(SharedString::from(format!("grp-miss-{}", group.id)))
                                .size(px(18.))
                                .rounded(px(4.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .hover(|s| s.bg(theme::rgba(0xf59e0b22)))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.open_group_folder_dialog(gid_missing.clone(), window, cx);
                                }))
                                .child(icon(IconName::TriangleAlert, 11.5, theme::amber_400())),
                        )
                    })
                    .children(self.group_remote_badge(group, children))
                    .child(
                        div()
                            .id(SharedString::from(format!("grp-more-{}", group.id)))
                            .size(px(18.))
                            .rounded(px(4.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .opacity(0.)
                            .group_hover("grp", |s| s.opacity(1.))
                            .hover(move |s| s.bg(pal.tile_hover))
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                    cx.stop_propagation();
                                    this.open_group_menu(gid_dots.clone(), ev.position, cx);
                                }),
                            )
                            .child(icon(IconName::Ellipsis, 12., theme::zinc_400())),
                    )
                    .child(div().font_family(theme::FONT_MONO).text_size(px(10.5)).text_color(theme::zinc_500()).child(count.to_string()));
                let mut col = div().flex().flex_col().gap(px(1.)).child(row);
                if expanded {
                    let mut r = rail(depth + 1, pal.divider);
                    for child in children {
                        if let Some(el) = self.render_node(child, now, pal, cx) {
                            r = r.child(el);
                        }
                    }
                    col = col.child(r);
                }
                Some(col.into_any_element())
            }
        }
    }

    /// Renders a session either as a standalone row, as a Dia-style grouped split
    /// capsule (if it is the anchor of a 2–3 session split), or skips it (`None`)
    /// if it is a secondary member already rendered inside its anchor's capsule.
    fn render_session_or_split(&self, s: &SessionInfo, pinned: bool, now: f64, pal: &SpacePalette, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.is_split_secondary(&s.id) {
            return None;
        }
        if let Some(group) = self.split_group_of(&s.id) {
            let members: Vec<&SessionInfo> = group
                .iter()
                .filter_map(|id| self.sessions.iter().find(|x| x.id == *id && x.status != "archived"))
                .collect();
            if members.len() >= 2 {
                return Some(self.render_split_pill(&members, pal, cx));
            }
        }
        Some(self.render_session_row(s, pinned, now, pal, cx).into_any_element())
    }

    /// Dia-style grouped split pill containing 2 or 3 session tabs side by side.
    fn render_split_pill(&self, members: &[&SessionInfo], pal: &SpacePalette, cx: &mut Context<Self>) -> AnyElement {
        let light = theme::is_light();
        let anchor_id = members[0].id.clone();
        let member_ids: Vec<String> = members.iter().map(|m| m.id.clone()).collect();
        let can_accept_more = members.len() < MAX_SPLIT_CHATS;
        let any_active = self.nav == NavView::Sessions
            && self.active.as_deref().is_some_and(|a| members.iter().any(|m| m.id == a));

        let outer_bg = if light {
            rgba(0xffffffd8)
        } else if pal.is_tinted {
            theme::alpha(pal.accent, 0.10)
        } else {
            rgba(0xffffff0f)
        };
        let outer_border = if any_active {
            if light { rgba(0x00000024) } else if pal.is_tinted { pal.accent_border } else { rgba(0xffffff2c) }
        } else if light {
            rgba(0x00000016)
        } else {
            rgba(0xffffff1a)
        };

        let drop_target = anchor_id.clone();
        let check_members = member_ids.clone();
        let over_members = member_ids.clone();
        let accent = pal.accent;
        let accent_soft = pal.accent_soft;
        let mut capsule = div()
            .id(SharedString::from(format!("split-pill-{anchor_id}")))
            .w_full()
            .min_w_0()
            .h(px(34.))
            .flex_none()
            .p(px(2.5))
            .rounded(px(10.))
            .bg(outer_bg)
            .border_1()
            .border_color(outer_border)
            .when(light, |d| {
                d.shadow(vec![BoxShadow {
                    color: hsla(0., 0., 0., 0.08),
                    offset: point(px(0.), px(1.)),
                    blur_radius: px(4.),
                    spread_radius: px(0.),
                    inset: false,
                }])
            })
            .flex()
            .flex_row()
            .items_center()
            .gap(px(3.))
            .can_drop(move |val, _, _| {
                can_accept_more
                    && val
                        .downcast_ref::<DraggedSession>()
                        .is_some_and(|d| !check_members.iter().any(|m| m == &d.id))
            })
            .drag_over::<DraggedSession>(move |style, drag, _, _| {
                if can_accept_more && !over_members.iter().any(|m| m == &drag.id) {
                    style.bg(accent_soft).border_1().border_color(accent)
                } else {
                    style
                }
            })
            .on_drop(cx.listener(move |this, drag: &DraggedSession, _, cx| {
                this.group_session_into(&drag.id, &drop_target, cx);
            }));

        for s in members {
            let active = self.nav == NavView::Sessions && self.active.as_deref() == Some(s.id.as_str());
            let menu_open = self.spaces.session_menu.as_ref().is_some_and(|m| m.session_id == s.id);
            let dot = self.dot_state(s);
            let (dot_color, dot_filled) = match dot {
                Dot::Working => (theme::dot_run(), true),
                Dot::Waiting => (theme::dot_wait(), true),
                Dot::Error => (theme::dot_err(), true),
                Dot::Starting => (theme::dot_wait(), false),
                Dot::Done => (theme::dot_run(), false),
                Dot::Idle | Dot::Off => (theme::dot_idle(), false),
            };

            let sid = s.id.clone();
            let ctx_id = s.id.clone();
            let drag_payload = DraggedSession { id: s.id.clone(), name: s.name.clone() };

            // Inline rename inside the split pill if this member is being renamed.
            if let Some(renaming) = self.spaces.renaming.as_ref().filter(|r| r.session_id == s.id) {
                capsule = capsule.child(
                    div()
                        .id(SharedString::from(format!("split-rename-{}", s.id)))
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .px(px(6.))
                        .rounded(px(7.5))
                        .bg(if light { rgb(0xffffff) } else { pal.row_active })
                        .border_1()
                        .border_color(pal.accent_border)
                        .flex()
                        .items_center()
                        .gap(px(5.))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, _window, cx| {
                            if ev.keystroke.key == "escape" {
                                this.spaces.renaming = None;
                                cx.stop_propagation();
                                cx.notify();
                            }
                        }))
                        .child(div().flex_1().min_w_0().child(Input::new(&renaming.input).appearance(false).text_size(px(11.)))),
                );
                continue;
            }

            let tab_bg = if active || menu_open {
                if light { rgb(0xffffff).into() } else { rgba(0xffffff22) }
            } else if light {
                hsla(214. / 360., 0.85, 0.56, 0.13).into()
            } else if pal.is_tinted {
                theme::alpha(pal.accent, 0.14)
            } else {
                rgba(0xffffff0b)
            };
            let tab_hover = if active {
                tab_bg
            } else if light {
                hsla(214. / 360., 0.85, 0.56, 0.20).into()
            } else {
                rgba(0xffffff18)
            };
            let tab_fg = if active || menu_open {
                theme::zinc_100()
            } else if light {
                theme::zinc_400()
            } else {
                theme::zinc_300()
            };

            let has_draft = !active && self.session_has_draft(&s.id, cx);
            capsule = capsule.child(
                div()
                    .id(SharedString::from(format!("split-tab-{}", s.id)))
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .px(px(6.))
                    .rounded(px(7.5))
                    .bg(tab_bg)
                    .when(active && !light, |d| {
                        d.border_1()
                            .border_color(if pal.is_tinted { pal.accent_border } else { rgba(0xffffff24) })
                    })
                    .when(active && light, |d| {
                        d.shadow(vec![BoxShadow {
                            color: hsla(0., 0., 0., 0.08),
                            offset: point(px(0.), px(1.)),
                            blur_radius: px(2.),
                            spread_radius: px(0.),
                            inset: false,
                        }])
                    })
                    .hover(move |st| st.bg(tab_hover))
                    .cursor_pointer()
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .text_size(px(11.))
                    .font_weight(if active { FontWeight::MEDIUM } else { FontWeight::NORMAL })
                    .text_color(tab_fg)
                    .on_click(cx.listener(move |this, _, _, cx| this.select_session(sid.clone(), cx)))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            this.open_session_menu(ctx_id.clone(), ev.position, cx);
                        }),
                    )
                    .on_drag(drag_payload, |drag, _, _, cx| {
                        let name = drag.name.clone();
                        cx.new(|_| DraggedSessionView { name })
                    })
                    .child(
                        div()
                            .size(px(6.))
                            .flex_none()
                            .rounded_full()
                            .border_1()
                            .border_color(dot_color)
                            .when(dot_filled, |d| d.bg(dot_color)),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(s.name.clone()))
                    .when(has_draft, |d| d.child(icon(IconName::Pencil, 10., theme::amber_300()))),
            );
        }

        capsule.into_any_element()
    }

    pub(crate) fn render_session_row(&self, s: &SessionInfo, pinned: bool, now: f64, pal: &SpacePalette, cx: &mut Context<Self>) -> impl IntoElement {
        let active = self.nav == NavView::Sessions && self.active.as_deref() == Some(s.id.as_str());
        let menu_open = self.spaces.session_menu.as_ref().is_some_and(|m| m.session_id == s.id);
        let dot = self.dot_state(s);
        let id = s.id.clone();
        let ctx_id = s.id.clone();
        let pin_id = s.id.clone();
        let drop_id = s.id.clone();
        let can_drop_id = s.id.clone();
        let over_id = s.id.clone();
        let accent = pal.accent;
        let accent_soft = pal.accent_soft;
        let drag_payload = DraggedSession { id: s.id.clone(), name: s.name.clone() };
        let age = tree::format_age(if s.last_sent_at > 0.0 { s.last_sent_at } else { s.updated_at }, now);

        let (dot_color, dot_filled) = match dot {
            Dot::Working => (theme::dot_run(), true),
            Dot::Waiting => (theme::dot_wait(), true),
            Dot::Error => (theme::dot_err(), true),
            Dot::Starting => (theme::dot_wait(), false),
            Dot::Done => (theme::dot_run(), false),
            Dot::Idle | Dot::Off => (theme::dot_idle(), false),
        };

        // Inline rename input when this row is being renamed.
        if let Some(renaming) = self.spaces.renaming.as_ref().filter(|r| r.session_id == s.id) {
            return div()
                .id(SharedString::from(format!("tab-rename-{}", s.id)))
                .w_full()
                .h(px(30.))
                .px(px(6.))
                .rounded(px(7.))
                .bg(pal.row_active)
                .border_1()
                .border_color(pal.accent_border)
                .flex()
                .items_center()
                .gap(px(6.))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, _window, cx| {
                    if ev.keystroke.key == "escape" {
                        this.spaces.renaming = None;
                        cx.stop_propagation();
                        cx.notify();
                    }
                }))
                .child(
                    div()
                        .size(px(7.))
                        .flex_none()
                        .rounded_full()
                        .border_1()
                        .border_color(dot_color)
                        .when(dot_filled, |d| d.bg(dot_color)),
                )
                .child(div().flex_1().min_w_0().child(Input::new(&renaming.input).appearance(false).text_size(px(12.5))));
        }

        let has_draft = !active && self.session_has_draft(&s.id, cx);
        let draft_badge = has_draft.then(|| {
            div()
                .flex_none()
                .h(px(17.))
                .px(px(5.))
                .rounded(px(4.))
                .bg(theme::amber_300_10())
                .flex()
                .items_center()
                .gap(px(3.))
                .text_size(px(9.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::amber_300())
                .child(icon(IconName::Pencil, 9., theme::amber_300()))
                .child("Draft")
        });

        let close_id = s.id.clone();
        let close_btn = div()
            .id(SharedString::from(format!("close-{}", s.id)))
            .size(px(18.))
            .rounded(px(5.))
            .flex()
            .items_center()
            .justify_center()
            .opacity(0.)
            .group_hover("tab", |st| st.opacity(1.))
            .hover(move |st| st.bg(pal.tile_hover))
            .cursor_pointer()
            .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                cx.stop_propagation();
                if ev.modifiers().platform || ev.modifiers().control {
                    this.open_delete_session_modal(close_id.clone(), cx);
                } else {
                    this.close_session_with_undo(&close_id, cx);
                }
            }))
            .child(icon(IconName::Close, 10., theme::zinc_400()));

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

        // A session with a checklist gets its progress pips in place of the
        // age and a second line saying where it stands.
        let checklist = s.checklist.as_ref();
        let pips = checklist.and_then(CodibyApp::checklist_pips);
        let status_line = checklist.and_then(|c| CodibyApp::checklist_row_line(c, dot == Dot::Working));
        let two_lines = status_line.is_some();

        let line1 = div()
            .w_full()
            .h(px(if two_lines { 20. } else { 30. }))
            .flex()
            .items_center()
            .gap(px(8.))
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
            .children(draft_badge)
            .children(self.session_remote_badge(s))
            .child(close_btn)
            .children(pips)
            .when(pinned || active, |d| d.child(pin_btn))
            .when(!active && !pinned && checklist.is_none(), |d| {
                d.child(div().text_size(px(10.5)).text_color(theme::zinc_500()).child(age))
            });

        div()
            .id(SharedString::from(format!("tab-{}", s.id)))
            .group("tab")
            .w_full()
            .map(|d| if two_lines { d.min_h(px(30.)).py(px(5.)).gap(px(1.)) } else { d.h(px(30.)) })
            .flex_none()
            .px(px(8.))
            .rounded(px(7.))
            .flex()
            .flex_col()
            .justify_center()
            .text_size(px(12.5))
            .text_color(if active || menu_open { theme::zinc_100() } else { theme::zinc_400() })
            .when(active || menu_open, |d| {
                d.bg(pal.row_active)
                    .border_1()
                    .border_color(if pal.is_tinted { pal.accent_border } else { pal.shell_border })
                    .font_weight(FontWeight::MEDIUM)
            })
            .hover(move |st| st.bg(pal.row_hover).text_color(theme::zinc_200()))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| this.select_session(id.clone(), cx)))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.open_session_menu(ctx_id.clone(), ev.position, cx);
                }),
            )
            .on_drag(drag_payload, |drag, _, _, cx| {
                let name = drag.name.clone();
                cx.new(|_| DraggedSessionView { name })
            })
            .can_drop(move |val, _, _| {
                val.downcast_ref::<DraggedSession>().is_some_and(|d| d.id != can_drop_id)
            })
            .drag_over::<DraggedSession>(move |style, drag, _, _| {
                if drag.id != over_id {
                    style.bg(accent_soft).border_1().border_color(accent)
                } else {
                    style
                }
            })
            .on_drop(cx.listener(move |this, drag: &DraggedSession, _, cx| {
                this.group_session_into(&drag.id, &drop_id, cx);
            }))
            .child(line1)
            .children(status_line)
    }
}

pub(crate) fn chevron(open: bool) -> impl IntoElement {
    icon(if open { IconName::ChevronDown } else { IconName::ChevronRight }, 12., theme::zinc_500())
}

/// `.tree-rail`: indent plus a hairline on the left, tighter past depth 3.
pub(crate) fn rail(depth: usize, border_color: Rgba) -> Div {
    let d = div().flex().flex_col().gap(px(1.)).border_l_1().border_color(border_color);
    if depth >= 3 { d.pl(px(6.)).ml(px(6.)) } else { d.pl(px(10.)).ml(px(13.)) }
}
