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
        // A session is a set of cards (chat, panel) on the window's backdrop;
        // every other view is one card.
        if let (Some(id), NavView::Sessions) = (self.active.clone(), self.nav) {
            let header = self.render_canvas_header(cx);
            let update_banner = self.render_update_banner(cx);
            return div().flex_1().min_w_0().h_full().child(self.render_session_cards(&id, header, update_banner, window, cx));
        }
        let content = match (&self.active, self.nav) {
            (_, NavView::Overview) => self.render_overview(window, cx).into_any_element(),
            (_, NavView::Board) => self.render_board(window, cx).into_any_element(),
            (_, NavView::Automations) => self.render_automations(window, cx).into_any_element(),
            (_, NavView::Agent) => self.render_agent(window, cx).into_any_element(),
            (_, NavView::Archived) => self.render_archived(window, cx).into_any_element(),
            (Some(_), NavView::Sessions) => unreachable!("rendered as cards above"),
            (None, NavView::Sessions) => match &self.right.preview {
                Some(p) => self.render_preview(p, "", None, cx).into_any_element(),
                None => self.render_new_session_stage(cx).into_any_element(),
            },
        };
        let header = self.render_canvas_header(cx);
        let update_banner = self.render_update_banner(cx);
        self.workspace_frame(header, update_banner, content)
    }

    pub(crate) fn render_sidebar_expand_btn(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.layout.sidebar_collapsed.then(|| {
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
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx)))
                .child(icon(IconName::PanelLeftOpen, 14., theme::zinc_400()))
                .into_any_element()
        })
    }

    /// The Space a session belongs to, whichever one you are looking at. A
    /// label, not a control: Spaces are switched from the sidebar. Without a
    /// session yet, the Space it will be created in (the Inbox has none).
    pub(crate) fn render_space_tag(&self, session_id: Option<&str>) -> Option<AnyElement> {
        let sec = session_id
            .and_then(|id| self.sections.iter().find(|sec| crate::spaces::nodes_contain(&sec.nodes, id)))
            .or_else(|| self.active_space_section())?;
        let pal = crate::spaces::palette_for(Some(self.space_swatch(sec)));
        Some(
            div()
                .h(px(22.))
                .px(px(7.))
                .flex_none()
                .max_w(px(180.))
                .rounded(px(6.))
                .bg(pal.accent_soft)
                .flex()
                .items_center()
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.accent)
                .child(div().min_w_0().truncate().child(sec.name.clone()))
                .into_any_element(),
        )
    }

    /// In-card Arc header (`canvas-header`): everything lives inside the floating
    /// rounded card — no separate outer titlebar or statusbar.
    fn render_canvas_header(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let pal = self.active_space_palette();
        let session = self.active_session();
        let title = match self.nav {
            NavView::Board => "Sessions Board".into(),
            NavView::Agent => "Codiby Agent".into(),
            NavView::Automations => "Automations".into(),
            NavView::Overview => "Overview".into(),
            NavView::Archived => "Archived Sessions".into(),
            NavView::Sessions => session.map(|s| s.name.clone()).unwrap_or_else(|| "New Session".into()),
        };

        let in_session = self.nav == NavView::Sessions && self.active.is_some();

        div()
            .id("canvas-header")
            .h(px(crate::ui::CARD_BAR_H))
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
                    .children(self.render_sidebar_expand_btn(cx))
                    .when(self.nav == NavView::Sessions, |d| d.children(self.render_space_tag(self.active.as_deref())))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(13.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::ink())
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
                    .when(!self.connected, |d| d.child(div().size(px(6.5)).rounded_full().bg(theme::dot_err())))
                    .when(in_session && self.active_split_group().is_none(), |d| d.child(self.render_header_chips(cx))),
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
        let host = self.current_place().0;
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
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_folder_menu(window, cx)))
                    .child(icon(IconName::FolderClosed, 18., theme::zinc_500()))
                    .child(cwd.as_deref().map(short_cwd).unwrap_or_else(|| "folder".into()))
                    // A remote folder says where it is; this Mac's need no tag.
                    .children(host.map(|h| crate::folder_picker::header_host_tag(self.host_name(Some(&h)).to_uppercase())))
                    .child(icon(IconName::ChevronDown, 14., theme::zinc_500())),
            )
            .when(open, |d| d.child(self.render_menu(Menu::Folder, Anchor::TopLeft, cx)))
            .into_any_element()
    }
}

pub(crate) fn placeholder_view(view: NavView) -> impl IntoElement {
    let label = match view {
        NavView::Overview => "Overview",
        NavView::Board => "Board",
        NavView::Automations => "Automations",
        NavView::Agent => "Agent",
        NavView::Archived => "Archived",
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
