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
                let chat = self.render_chat(&id, window, cx).into_any_element();
                #[cfg(target_os = "macos")]
                if self.session_has_browser(&id) {
                    let browser = self.render_browser_panel(&id, window, cx);
                    return self.workspace_frame(
                        div()
                            .size_full()
                            .flex()
                            .child(div().flex_1().min_w_0().h_full().child(chat))
                            .child(div().w(px(1.)).h_full().bg(theme::border()))
                            .child(div().flex_1().min_w_0().h_full().child(browser))
                            .into_any_element(),
                    );
                }
                chat
            }
            (None, NavView::Sessions) => self.render_new_session_stage(cx).into_any_element(),
            (_, view) => placeholder_view(view).into_any_element(),
        };
        self.workspace_frame(content)
    }

    fn workspace_frame(&self, content: AnyElement) -> Div {
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .pr(px(8.))
            .child(
                div()
                    .size_full()
                    .rounded(px(8.))
                    .overflow_hidden()
                    .bg(theme::surface())
                    .border_1()
                    .border_color(theme::border())
                    .child(content),
            )
    }

    pub(crate) fn render_new_session_stage(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let chip = |label: &'static str| {
            div()
                .h(px(22.))
                .px(px(8.))
                .rounded(px(6.))
                .border_1()
                .border_color(theme::border_light())
                .flex()
                .items_center()
                .gap(px(4.))
                .text_size(px(10.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::zinc_400())
                .child(div().size(px(6.)).rounded_full().border_1().border_color(theme::zinc_500()))
                .child(label)
                .child(icon(IconName::ChevronDown, 11., theme::zinc_500()))
        };
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .child(
                div()
                    .w(px(720.))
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
                            .child(chip("HOST"))
                            .child(self.render_folder_select(cx))
                            .child("with")
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .text_size(px(14.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::zinc_200())
                                    .child(icon(IconName::Bot, 16., theme::zinc_400()))
                                    .child("Claude")
                                    .child(icon(IconName::ChevronDown, 14., theme::zinc_500())),
                            ),
                    )
                    .child(self.render_composer(false, cx))
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .pr(px(12.))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .px(px(8.))
                                    .py(px(4.))
                                    .text_size(px(12.))
                                    .text_color(theme::zinc_500())
                                    .child(icon(IconName::GitFork, 12., theme::zinc_500()))
                                    .child("Worktree")
                                    .child(icon(IconName::ChevronDown, 12., theme::zinc_500())),
                            ),
                    ),
            )
    }
}

impl CodibyApp {
    /// "New session in … folder": the folder of the draft, with its menu.
    fn render_folder_select(&self, cx: &mut Context<Self>) -> AnyElement {
        let cwd = self.draft_cwd();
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
