//! Workspace panel: routes between the new-session stage, a chat and the nav views.

use gpui_kit::assets::IconName;
use gpui_kit::*;
use crate::model::NavView;
use crate::menus::Menu;
use crate::format::short_cwd;
use gpui_kit::prelude::FluentBuilder as _;
use crate::ui::icon;

use crate::app::CodibyApp;
use crate::theme;

impl CodibyApp {
    // ── Workspace ──────────────────────────────────────────────────────────

    pub(crate) fn render_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let content = match (&self.active, self.nav) {
            (_, NavView::Inbox) => self.render_inbox(window, cx).into_any_element(),
            (_, NavView::Overview) => self.render_overview(window, cx).into_any_element(),
            (_, NavView::Board) => self.render_board(window, cx).into_any_element(),
            (_, NavView::Automations) => self.render_automations(window, cx).into_any_element(),
            (_, NavView::Agent) => self.render_agent(window, cx).into_any_element(),
            (Some(id), NavView::Sessions) => {
                let id = id.clone();
                let in_split = self.active_split_group().is_some();
                if !in_split && self.is_session_empty(&id) {
                    self.ensure_stage_git(cx);
                }
                #[cfg(target_os = "macos")]
                let browser = self.session_has_docked_browser(&id).then(|| self.render_browser_panel(&id, window, cx));
                #[cfg(not(target_os = "macos"))]
                let browser = None;
                let (side, bottom_sheet) = if in_split {
                    (browser, self.render_terminal_pane(&id, true, window, cx))
                } else {
                    (browser.or_else(|| self.render_terminal_pane(&id, false, window, cx)), None)
                };
                self.render_session_area(&id, side, bottom_sheet, window, cx).into_any_element()
            }
            (None, NavView::Sessions) => match &self.right.preview {
                Some(p) => self.render_preview(p, cx).into_any_element(),
                None => self.render_new_session_stage(cx).into_any_element(),
            },
        };
        let header = self.render_canvas_header(cx);
        let update_banner = self.render_update_banner(cx);
        self.workspace_frame(header, update_banner, content)
    }

    /// In-card Arc header (`canvas-header`): everything lives inside the floating
    /// rounded card — no separate outer titlebar or statusbar.
    fn render_canvas_header(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let pal = self.active_space_palette();
        let active_space = self.active_space_section();
        let session = self.active_session();
        let branch = session.and_then(|s| self.git_branches.get(&s.cwd).cloned().flatten());
        let space_label = active_space.map(|s| s.name.clone()).unwrap_or_else(|| "All Spaces".into());
        let title = match self.nav {
            NavView::Inbox => "Inbox".into(),
            NavView::Board => "Sessions Board".into(),
            NavView::Agent => "Codiby Agent".into(),
            NavView::Automations => "Automations".into(),
            NavView::Overview => "Overview".into(),
            NavView::Sessions => session.map(|s| s.name.clone()).unwrap_or_else(|| "New Session".into()),
        };

        let term_open = self.active.as_deref().is_some_and(|sid| self.terminals.open.contains(sid));
        #[cfg(target_os = "macos")]
        let browser_open = self.active.as_deref().is_some_and(|sid| self.session_has_docked_browser(sid));
        #[cfg(not(target_os = "macos"))]
        let browser_open = false;
        let split_open = term_open || browser_open;
        let explorer_open = !self.right.collapsed && self.nav == NavView::Sessions && self.active.is_some();

        let hdr_chip = |id: &'static str, glyph: IconName, label: &'static str, active: bool| {
            div()
                .id(id)
                .h(px(26.))
                .px(px(9.))
                .rounded(px(7.))
                .border_1()
                .border_color(if active { pal.accent_border } else { theme::border() })
                .bg(if active { pal.accent_soft } else { theme::surface_light() })
                .hover(|s| s.bg(theme::surface_lighter()))
                .cursor_pointer()
                .flex()
                .items_center()
                .gap(px(5.))
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if active { pal.accent } else { theme::zinc_300() })
                .child(icon(glyph, 13., if active { pal.accent } else { theme::zinc_400() }))
                .child(label)
        };

        div()
            .id("canvas-header")
            .h(px(40.))
            .w_full()
            .flex_none()
            .px(px(12.))
            .border_b_1()
            .border_color(theme::border())
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.))
            .on_mouse_down(MouseButton::Left, |ev, window, _| {
                if ev.click_count == 2 {
                    window.titlebar_double_click();
                } else {
                    window.start_window_move();
                }
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .when(self.layout.sidebar_collapsed, |d| {
                        d.child(
                            div()
                                .id("canvas-expand-sidebar")
                                .size(px(26.))
                                .flex_none()
                                .rounded(px(7.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .hover(|s| s.bg(theme::surface_light()))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx)))
                                .child(icon(IconName::PanelLeftOpen, 14., theme::zinc_400())),
                        )
                    })
                    .child(
                        div()
                            .id("project-switcher")
                            .h(px(24.))
                            .px(px(7.))
                            .flex_none()
                            .rounded(px(6.))
                            .bg(if active_space.is_some() { pal.accent_soft } else { theme::surface_light() })
                            .border_1()
                            .border_color(if active_space.is_some() { pal.accent_border } else { theme::border() })
                            .hover(|s| s.bg(theme::surface_lighter()))
                            .cursor_pointer()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.spaces.switcher_open = !this.spaces.switcher_open;
                                this.spaces.tint_popover = false;
                                cx.notify();
                            }))
                            .child(if let Some(sec) = active_space {
                                div()
                                    .font_family(theme::FONT_MONO)
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(pal.accent)
                                    .child(crate::spaces::space_initial(&sec.name))
                                    .into_any_element()
                            } else {
                                icon(IconName::Layers, 11.5, theme::zinc_300()).into_any_element()
                            })
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if active_space.is_some() { pal.accent } else { theme::zinc_200() })
                                    .child(space_label),
                            )
                            .child(icon(IconName::ChevronsUpDown, 11., theme::zinc_500())),
                    )
                    .child(div().text_size(px(12.)).text_color(theme::zinc_600()).child("/"))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::zinc_100())
                            .child(title),
                    )
                    .when(self.nav == NavView::Sessions, |d| {
                        let split_count = self.active_split_group().map(|g| g.len());
                        d.when_some(split_count, |d, count| {
                            d.child(
                                div()
                                    .flex_none()
                                    .h(px(20.))
                                    .px(px(6.))
                                    .rounded(px(5.))
                                    .bg(pal.accent_soft)
                                    .border_1()
                                    .border_color(pal.accent_border)
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .text_size(px(10.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.accent)
                                    .child(format!("{count} Split")),
                            )
                        })
                    })
                    .when_some(branch.filter(|_| self.nav == NavView::Sessions), |d, b| {
                        d.child(
                            div()
                                .flex_none()
                                .h(px(22.))
                                .px(px(7.))
                                .rounded(px(6.))
                                .bg(theme::surface_light())
                                .border_1()
                                .border_color(theme::border())
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .child(icon(IconName::GitBranch, 11., pal.accent))
                                .child(div().font_family(theme::FONT_MONO).text_size(px(10.5)).text_color(theme::zinc_300()).child(b)),
                        )
                    })
                    .when_some(session.filter(|s| self.nav == NavView::Sessions && s.permission_mode == "bypassPermissions"), |d, _| {
                        d.child(
                            div()
                                .flex_none()
                                .h(px(20.))
                                .px(px(6.))
                                .rounded(px(5.))
                                .bg(theme::amber_300_10())
                                .flex()
                                .items_center()
                                .text_size(px(10.))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme::amber_300())
                                .child("Bypass"),
                        )
                    }),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .children({
                        #[cfg(target_os = "macos")]
                        {
                            self.render_detached_browser_chip(cx)
                        }
                        #[cfg(not(target_os = "macos"))]
                        {
                            None::<AnyElement>
                        }
                    })
                    .children(self.render_remote_status())
                    .child(
                        div()
                            .size(px(6.5))
                            .rounded_full()
                            .bg(if self.connected { theme::dot_run() } else { theme::dot_err() }),
                    )
                    .when(self.layout.sidebar_collapsed, |d| {
                        d.child(
                            div()
                                .id("canvas-theme-btn")
                                .size(px(26.))
                                .rounded(px(7.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .hover(|s| s.bg(theme::surface_light()))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_theme(cx)))
                                .child(icon(if theme::is_light() { IconName::Moon } else { IconName::Sun }, 13.5, theme::zinc_400())),
                        )
                    })
                    .when(self.nav == NavView::Sessions && self.active.is_some(), |d| {
                        d.child(
                            hdr_chip("canvas-split-btn", IconName::Terminal, "Terminal", split_open)
                                .on_click(cx.listener(|this, _, window, cx| this.toggle_terminals(window, cx))),
                        )
                        .child(
                            hdr_chip("canvas-explorer-btn", IconName::PanelRight, "Explorer", explorer_open)
                                .on_click(cx.listener(|this, _, _, cx| this.toggle_right_panel(cx))),
                        )
                    }),
            )
    }

    fn workspace_frame(&self, header: Stateful<Div>, update_banner: Option<AnyElement>, content: AnyElement) -> Div {
        let pal = self.active_space_palette();
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .rounded(px(12.))
            .overflow_hidden()
            .bg(theme::surface())
            .border_1()
            .border_color(if pal.is_tinted { pal.shell_border } else { theme::border() })
            .shadow(vec![BoxShadow {
                color: hsla(0., 0., 0., if theme::is_light() { 0.14 } else { 0.48 }),
                offset: point(px(0.), px(6.)),
                blur_radius: px(16.),
                spread_radius: px(-4.),
                inset: false,
            }])
            .flex()
            .flex_col()
            .child(header)
            .children(update_banner)
            .child(div().flex_1().min_h_0().w_full().child(content))
    }

    pub(crate) fn render_new_session_stage(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_stage_git(cx);
        self.render_stage_body(cx)
    }

    /// Centered composer with host, folder, provider, model/effort/mode, and
    /// worktree/git controls — shown for both a draft and an active empty session.
    pub(crate) fn render_stage_body(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w_full()
                    .max_w(px(720.))
                    .px(px(16.))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(
                        div()
                            .px(px(12.))
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_x(px(8.))
                            .text_size(px(22.))
                            .font_weight(FontWeight::LIGHT)
                            .text_color(theme::zinc_400())
                            .child("New session in")
                            .when(self.has_remotes(), |d| d.child(self.render_host_chip(cx)))
                            .child(self.render_folder_select(cx))
                            .child("with")
                            .child(self.render_provider_select(cx)),
                    )
                    .children(self.render_stage_status())
                    .child(self.render_composer(false, cx))
                    .child(self.render_stage_footer(cx)),
            )
    }
}

impl CodibyApp {
    /// "New session in … folder": the folder of the draft or active empty session, with its menu.
    fn render_folder_select(&self, cx: &mut Context<Self>) -> AnyElement {
        let cwd = self.stage_cwd();
        let open = self.open_menu == Some(Menu::Folder);
        div()
            .relative()
            .child(
                div()
                    .id("new-folder")
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .px(px(4.))
                    .rounded(px(6.))
                    .text_color(if cwd.is_some() { theme::zinc_200() } else { theme::zinc_500() })
                    .hover(|s| s.bg(theme::surface_light()))
                    .when(open, |d| d.bg(theme::surface_light()))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_menu(Menu::Folder);
                        cx.notify();
                    }))
                    .child(icon(IconName::FolderClosed, 18., theme::zinc_500()))
                    .child(cwd.as_deref().map(short_cwd).unwrap_or_else(|| "folder".into()))
                    .child(icon(IconName::ChevronDown, 14., theme::zinc_500())),
            )
            .when(open, |d| d.child(self.render_menu(Menu::Folder, Anchor::TopLeft, cx)))
            .into_any_element()
    }
}

pub(crate) fn placeholder_view(view: NavView) -> impl IntoElement {
    let label = match view {
        NavView::Overview => "Overview",
        NavView::Inbox => "Inbox",
        NavView::Board => "Board",
        NavView::Automations => "Automations",
        NavView::Agent => "Agent",
        NavView::Sessions => "Sessions",
    };
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(13.))
        .text_color(theme::zinc_600())
        .child(format!("{label} — not ported yet"))
}
