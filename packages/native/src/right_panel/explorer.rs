//! The panel container, its icon rail (`PanelRail`) and the Explorer card
//! (`FileTreeSection` / `DirNode` / `FileNode`). Sizes and colours are the
//! computed values of the web at 1440×900.

use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::CodibyApp;
use crate::layout::Handle;
use crate::theme;
use crate::ui::icon;

use super::{Card, FileEntry};

// Explorer palette (`FileExplorer.tsx`).
pub(crate) const MODIFIED: u32 = 0xd6a85f;
pub(crate) const GREEN_STATUS: u32 = 0x5cc98c;
pub(crate) const MCP_COLOR: u32 = 0x2dd4bf;
pub(crate) const NOTES_COLOR: u32 = 0xa78bfa;
pub(crate) const FILES_COLOR: u32 = 0x5aa6f0;
pub(crate) const HEADER_DIM: u32 = 0x4f525a;
pub(crate) const MUTED: u32 = 0x8a8c93;
pub(crate) const MUTED_DIM: u32 = 0x5e6068;
pub(crate) const LINE: u32 = 0x1e1f24;

/// Tailwind v4 colours the extension tints resolve to.
fn ext_color(name: &str) -> u32 {
    let ext = name.rsplit('.').next().unwrap_or("").to_lowercase();
    match ext.as_str() {
        "ts" | "tsx" => 0x50a2ff,
        "js" | "jsx" => 0xfdc700,
        "json" => 0xd08700,
        "md" => 0xc4c6cc,
        "css" => 0xc27aff,
        "html" => 0xff8904,
        "py" => 0x05df72,
        "rs" => 0xff6900,
        "go" => 0x00d3f3,
        "yaml" | "yml" | "toml" => 0xff6467,
        "svg" => 0xffb900,
        "png" | "jpg" => 0x00d492,
        "sh" | "bash" | "zsh" => 0x00c950,
        _ => MUTED_DIM,
    }
}

/// One visible row of the flattened tree.
#[derive(Clone)]
pub(crate) enum Row {
    Entry { entry: FileEntry, depth: usize, expanded: bool },
    Loading { depth: usize },
}

/// `CardDivider`: a hairline that fades out at both ends.
pub(crate) fn card_divider() -> Div {
    let c = theme::rgb(0x26272d);
    let clear = theme::rgba(0x26272d00);
    div()
        .h(px(1.))
        .mx(px(11.))
        .flex_none()
        .flex()
        .child(div().h_full().w(relative(0.12)).bg(linear_gradient(90., linear_color_stop(clear, 0.), linear_color_stop(c, 1.))))
        .child(div().h_full().flex_1().bg(c))
        .child(div().h_full().w(relative(0.12)).bg(linear_gradient(90., linear_color_stop(c, 0.), linear_color_stop(clear, 1.))))
}

/// `CardHeader`: chevron · accent glyph · uppercase title · right meta.
pub(crate) fn card_header(
    id: &'static str,
    open: bool,
    glyph: IconName,
    color: u32,
    title: impl Into<SharedString>,
) -> Stateful<Div> {
    div()
        .id(id)
        .group(id)
        .h(px(34.))
        .w_full()
        .flex_none()
        .px(px(11.))
        .flex()
        .items_center()
        .gap(px(9.))
        .hover(|s| s.bg(hsla(0., 0., 1., 0.018)))
        .cursor_pointer()
        .child(icon(if open { IconName::ChevronDown } else { IconName::ChevronRight }, 11., rgb(HEADER_DIM)))
        .child(div().size(px(15.)).flex_none().flex().items_center().justify_center().child(icon(glyph, 13., rgb(color))))
        .child(
            div()
                .text_size(px(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::explorer_header())
                .truncate()
                .child(title.into().to_uppercase()),
        )
}

impl CodibyApp {
    /// Chat (+ preview split) and the right panel, inside the workspace card.
    /// `side` is the browser preview, shown beside the chat when no file is open.
    /// `bottom_sheet` is the Terminal bottom sheet (if open), overlaid at the
    /// bottom of the active chat pane alongside Resources/Agents drawers.
    pub(crate) fn render_session_area(
        &self,
        id: &str,
        side: Option<AnyElement>,
        bottom_sheet: Option<AnyElement>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let chat = match self.active_split_group() {
            Some(group) => {
                let sheet = self.render_drawer(true, cx).or(bottom_sheet);
                self.render_split_chats(&group, sheet, window, cx).into_any_element()
            }
            None => self.render_chat(id, window, cx).into_any_element(),
        };
        // An open file takes the side over the browser / terminals, as the
        // editor tab does in the web's main panel.
        let side = match &self.right.preview {
            Some(p) => Some(self.render_preview(p, cx).into_any_element()),
            None => side,
        };
        let main = match side {
            Some(side) => div()
                .relative()
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .child(self.measure(Handle::Split))
                .child(div().w(relative(self.layout.chat_share(id))).flex_none().min_w_0().h_full().overflow_hidden().child(chat))
                .child(self.split_handle(cx))
                .child(div().flex_1().min_w_0().h_full().child(side))
                .into_any_element(),
            None => div().flex_1().min_w_0().h_full().child(chat).into_any_element(),
        };
        div()
            .size_full()
            .flex()
            .child(main)
            .when(!self.right.collapsed, |d| d.child(self.render_right_panel(cx)))
    }

    pub(crate) fn toggle_right_panel(&mut self, cx: &mut Context<Self>) {
        self.right.collapsed = !self.right.collapsed;
        cx.notify();
    }

    fn render_right_panel(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let body = if self.right.search_active {
            self.render_search_card(cx).into_any_element()
        } else {
            match self.right.tab {
                Card::Files => self.render_files_card(cx).into_any_element(),
                Card::Changes => self.render_changes_card(cx).into_any_element(),
                Card::Notes => self.render_notes_card(cx).into_any_element(),
                Card::ToolsMcp => self.render_mcp_card(cx).into_any_element(),
            }
        };
        div()
            .id("explorer-panel")
            .relative()
            .w(px(self.layout.panel_w))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .overflow_hidden()
            .border_l_1()
            .border_color(theme::border())
            .child(self.render_rail(cx))
            .child(card_divider())
            .child(div().flex_1().min_h_0().flex().flex_col().child(body))
            .child(self.panel_handle(cx))
    }

    fn render_rail(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = |card: Card, title: &'static str, glyph: IconName, size: f32, color: u32, badge: usize| {
            let active = !self.right.search_active && self.right.tab == card;
            div()
                .id(SharedString::from(format!("rail-{title}")))
                .relative()
                .h(px(28.))
                .flex_none()
                .rounded(px(8.))
                .flex()
                .items_center()
                .justify_center()
                .gap(px(6.))
                .map(|d| {
                    if active {
                        d.bg(theme::explorer_tab_active_bg()).px(px(9.))
                    } else {
                        d.w(px(32.)).opacity(0.6).hover(|s| s.opacity(1.).bg(theme::rgb(0x191a1f)))
                    }
                })
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.right.search_active = false;
                    this.right.tab = card;
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .child(icon(glyph, size, rgb(color)))
                        .when(active, |d| {
                            d.child(
                                div()
                                    .text_size(px(11.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme::explorer_tab_active_fg())
                                    .whitespace_nowrap()
                                    .child(title),
                            )
                        }),
                )
                .when(badge > 0, |d| {
                    d.child(
                        div()
                            .absolute()
                            .top_0()
                            .right(px(1.))
                            .min_w(px(13.))
                            .h(px(13.))
                            .px(px(3.))
                            .rounded(px(7.))
                            .bg(rgb(color))
                            .flex()
                            .items_center()
                            .justify_center()
                            .font_family(theme::FONT_MONO)
                            .text_size(px(8.5))
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme::rgb(0x0b0c0e))
                            .child(badge.to_string()),
                    )
                })
        };
        let search_on = self.right.search_active;
        let search = div()
            .id("rail-search")
            .h(px(28.))
            .flex_none()
            .rounded(px(8.))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(6.))
            .map(|d| {
                if search_on {
                    d.bg(theme::rgba(0x7c5cff24)).px(px(9.))
                } else {
                    d.w(px(32.)).hover(|s| s.bg(theme::rgb(0x191a1f)))
                }
            })
            .cursor_pointer()
            .on_click(cx.listener(|this, _, window, cx| {
                this.right.search_active = !this.right.search_active;
                if this.right.search_active {
                    if let Some(i) = &this.right.search_input {
                        i.update(cx, |s, cx| s.focus(window, cx));
                    }
                }
                cx.notify();
            }))
            .child(icon(IconName::Search, 15., if search_on { theme::rgb(0xe6e7ea) } else { theme::rgb(0x6b6e76) }))
            .when(search_on, |d| {
                d.child(
                    div()
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::rgb(0xe6e7ea))
                        .child("Search"),
                )
            });
        div()
            .h(px(38.))
            .flex_none()
            .p(px(5.))
            .flex()
            .items_center()
            .gap(px(3.))
            .child(tab(Card::Files, "Explorer", IconName::FolderTree, 15., FILES_COLOR, 0))
            .child(search)
            .child(div().w(px(1.)).h(px(16.)).mx(px(3.)).flex_none().bg(rgb(LINE)))
            .child(tab(Card::Notes, "Session notes", IconName::StickyNote, 15., NOTES_COLOR, 0))
            .child(tab(Card::Changes, "Changes", IconName::GitBranch, 16., MODIFIED, self.right.git.count()))
            .child(tab(Card::ToolsMcp, "Tools & MCP", IconName::Plug, 15., MCP_COLOR, 0))
    }

    /// The visible rows: folders first then files (the server sorts), with
    /// expanded folders' children inlined.
    pub(crate) fn tree_rows(&self) -> Vec<Row> {
        fn walk(app: &CodibyApp, path: &str, depth: usize, out: &mut Vec<Row>) {
            let Some(entries) = app.right.dirs.get(path) else {
                if depth > 0 && app.right.loading.contains(path) {
                    out.push(Row::Loading { depth });
                }
                return;
            };
            for e in entries {
                let expanded = e.is_dir() && app.right.expanded.contains(&e.path);
                out.push(Row::Entry { entry: e.clone(), depth, expanded });
                if expanded {
                    walk(app, &e.path, depth + 1, out);
                }
            }
        }
        let mut out = Vec::new();
        if let Some(root) = &self.right.root {
            walk(self, root, 0, &mut out);
        }
        out
    }

    fn render_files_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let open = self.right.files_open;
        let label = self
            .right
            .root
            .as_deref()
            .and_then(|r| r.split('/').filter(|s| !s.is_empty()).last())
            .unwrap_or("Files")
            .to_owned();
        let header = card_header("files-hd", open, IconName::FolderTree, FILES_COLOR, label).on_click(cx.listener(|this, _, _, cx| {
            this.right.files_open = !this.right.files_open;
            cx.notify();
        }));
        let count = self.tree_rows().len();
        // Fills the panel until the grip is dragged, then keeps that height.
        let height = self.layout.files_h;
        div()
            .flex()
            .flex_col()
            .when(open && height.is_none(), |d| d.flex_1().min_h_0())
            .child(header)
            .when(open, |d| {
                d.child(card_divider())
                    .child(
                        div()
                            .relative()
                            .map(|d| match height {
                                Some(h) => d.h(px(h)).flex_none(),
                                None => d.flex_1().min_h_0(),
                            })
                            .py(px(5.))
                            .child(self.measure(Handle::FilesCard))
                            .child(
                            uniform_list(
                                "explorer-tree",
                                count,
                                cx.processor(|this, range: std::ops::Range<usize>, _window, cx| {
                                    let rows = this.tree_rows();
                                    rows[range.start.min(rows.len())..range.end.min(rows.len())]
                                        .iter()
                                        .map(|r| this.render_tree_row(r, cx).into_any_element())
                                        .collect::<Vec<_>>()
                                }),
                            )
                            .track_scroll(&self.right.tree_scroll)
                            .size_full(),
                        ),
                    )
                    .child(self.card_grip(Handle::FilesCard, cx))
            })
    }

    fn render_tree_row(&self, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        match row {
            Row::Loading { depth } => div()
                .h(px(22.))
                .pl(px((*depth as f32) * 12. + 20.))
                .flex()
                .items_center()
                .text_size(px(11.))
                .text_color(rgb(MUTED_DIM))
                .child("...")
                .into_any_element(),
            Row::Entry { entry, depth, expanded } if entry.is_dir() => {
                let path = entry.path.clone();
                div()
                    .id(SharedString::from(entry.path.clone()))
                    .h(px(22.))
                    .w_full()
                    .pl(px((*depth as f32) * 12. + 8.))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .hover(|s| s.bg(theme::surface_light()))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| this.toggle_dir(path.clone(), cx)))
                    .child(
                        div()
                            .w(px(16.))
                            .flex_none()
                            .flex()
                            .justify_center()
                            .child(icon(if *expanded { IconName::ChevronDown } else { IconName::ChevronRight }, 12., rgb(MUTED))),
                    )
                    .child(div().min_w_0().truncate().text_size(px(12.)).text_color(theme::explorer_folder()).child(entry.name.clone()))
                    .into_any_element()
            }
            Row::Entry { entry, depth, .. } => {
                let git = &self.right.git;
                let staged = git.staged.contains(&entry.path);
                let untracked = git.untracked.contains(&entry.path);
                let unstaged = git.unstaged.contains(&entry.path);
                let modified = staged || untracked || unstaged;
                let change = if staged || untracked { GREEN_STATUS } else { MODIFIED };
                let badge = if staged { "S" } else if untracked { "U" } else if unstaged { "M" } else { "" };
                let active = self.right.preview.as_ref().is_some_and(|p| p.path == entry.path);
                let name_color = if modified { rgb(change) } else { theme::explorer_file() };
                let icon_color = if modified { change } else { ext_color(&entry.name) };
                let path = entry.path.clone();
                let rel_path = self
                    .right
                    .root
                    .as_deref()
                    .and_then(|r| path.strip_prefix(r.trim_end_matches('/')))
                    .map(|s| s.trim_start_matches('/').to_owned())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| entry.name.clone());
                let drag_ref = crate::composer_extras::FileDragRef { rel_path, name: entry.name.clone() };
                div()
                    .id(SharedString::from(entry.path.clone()))
                    .relative()
                    .h(px(22.))
                    .w_full()
                    .pl(px((*depth as f32) * 12. + 8.))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .map(|d| {
                        if active {
                            d.bg(theme::rgba(0x7c5cff24)).hover(|s| s.bg(theme::rgba(0x7c5cff33)))
                        } else {
                            d.hover(|s| s.bg(theme::surface_light()))
                        }
                    })
                    .cursor_pointer()
                    .on_drag(drag_ref, |d, _, _, cx| {
                        let label = d.name.clone();
                        cx.new(move |_| FileDragGhost(label))
                    })
                    .on_click(cx.listener(move |this, _, _, cx| this.open_file(path.clone(), cx)))
                    .when(active, |d| {
                        d.child(div().absolute().left_0().top(px(2.)).bottom(px(2.)).w(px(2.5)).rounded_r(px(2.)).bg(theme::rgb(0x7c5cff)))
                    })
                    .child(div().w(px(12.)).flex_none().flex().justify_center().child(icon(IconName::File, 11., rgb(icon_color))))
                    .child(div().min_w_0().truncate().text_size(px(12.)).text_color(name_color).child(entry.name.clone()))
                    .when(!badge.is_empty(), |d| {
                        d.child(
                            div()
                                .ml_auto()
                                .mr(px(8.))
                                .flex_none()
                                .font_family(theme::FONT_MONO)
                                .text_size(px(9.5))
                                .font_weight(FontWeight::EXTRA_BOLD)
                                .text_color(rgb(change))
                                .child(badge),
                        )
                    })
                    .into_any_element()
            }
        }
    }
}

struct FileDragGhost(String);

impl Render for FileDragGhost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(8.))
            .py(px(4.))
            .rounded(px(6.))
            .bg(theme::surface())
            .border_1()
            .border_color(theme::amber_400())
            .shadow_md()
            .font_family(theme::FONT_MONO)
            .text_size(px(11.))
            .text_color(theme::amber_300())
            .child(format!("@{}", self.0))
    }
}
