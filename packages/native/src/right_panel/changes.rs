//! The Changes card (`ChangesSection`): Uncommitted / Branch toggle, the
//! file list with status chips and line counts, and the footer totals.
//! Read-only: staging, the diff view and Review are not ported.

use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::CodibyApp;
use crate::theme;

use super::explorer::{GREEN_STATUS, HEADER_DIM, LINE, MODIFIED, MUTED_DIM, card_divider, card_header};
use super::Compare;

const ADD: u32 = 0x5cc98c;
const DEL: u32 = 0xe0808a;

impl CodibyApp {
    pub(crate) fn render_changes_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let git = &self.right.git;
        let open = self.right.changes_open;
        let vs_main = self.right.compare == Compare::Branch;
        let mut staged: Vec<&String> = git.staged.iter().collect();
        staged.sort();
        let mut unstaged: Vec<&String> = git.unstaged.iter().collect();
        unstaged.sort();
        let total = git.count();
        let (mut add, mut del) = (0, 0);
        for f in git.staged.union(&git.unstaged) {
            if let Some((a, d)) = git.stats.get(f) {
                add += a;
                del += d;
            }
        }
        let header = card_header("changes-hd", open, IconName::GitBranch, MODIFIED, "Changes")
            .on_click(cx.listener(|this, _, _, cx| {
                this.right.changes_open = !this.right.changes_open;
                cx.notify();
            }))
            .child(
                div()
                    .ml_auto()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .when(total > 0, |d| {
                        d.child(
                            div()
                                .font_family(theme::FONT_MONO)
                                .text_size(px(11.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(MODIFIED))
                                .child(total.to_string()),
                        )
                    })
                    .child(
                        div()
                            .id("changes-refresh")
                            .size(px(22.))
                            .rounded(px(6.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .opacity(0.)
                            .group_hover("changes-hd", |s| s.opacity(1.))
                            .hover(|s| s.bg(theme::rgb(0x191a1f)))
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.refresh_git(cx);
                            }))
                            .child(crate::ui::icon(IconName::RefreshCw, 13., rgb(HEADER_DIM))),
                    )
                    .child(div().size(px(22.)).flex().items_center().justify_center().child(crate::ui::icon(IconName::Play, 13., rgb(HEADER_DIM)))),
            );
        let toggle = div()
            .mx(px(11.))
            .mt(px(9.))
            .mb(px(5.))
            .flex()
            .bg(theme::rgb(0x101116))
            .border_1()
            .border_color(rgb(LINE))
            .rounded(px(9.))
            .p(px(3.))
            .children([(Compare::Uncommitted, "Uncommitted"), (Compare::Branch, "Branch")].map(|(m, label)| {
                let active = self.right.compare == m;
                div()
                    .id(label)
                    .flex_1()
                    .py(px(5.))
                    .rounded(px(6.))
                    .flex()
                    .justify_center()
                    .text_size(px(11.))
                    .line_height(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .map(|d| if active { d.bg(rgb(LINE)).text_color(theme::rgb(0xe6e7ea)) } else { d.text_color(theme::rgb(0x6b6e76)) })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.right.compare != m {
                            this.right.compare = m;
                            this.refresh_git(cx);
                        }
                        cx.notify();
                    }))
                    .child(label)
            }));
        let root = self.right.root.clone().unwrap_or_default();
        let file_row = |path: &String, is_staged: bool| {
            let rel = path.strip_prefix(&root).map(|s| s.trim_start_matches('/')).unwrap_or(path).to_owned();
            let name = path.rsplit('/').next().unwrap_or(path).to_owned();
            let dir = rel.rfind('/').map(|i| rel[..i].to_owned()).unwrap_or_default();
            let untracked = git.untracked.contains(path);
            let accent = if is_staged || untracked { GREEN_STATUS } else { MODIFIED };
            let badge = if is_staged { "S" } else if untracked { "U" } else { "M" };
            let stats = git.stats.get(path).copied().filter(|(a, d)| *a > 0 || *d > 0);
            let p = path.clone();
            div()
                .id(SharedString::from(format!("chg-{path}-{is_staged}")))
                .flex()
                .items_center()
                .gap(px(8.))
                .pr(px(11.))
                .py(px(5.))
                .hover(|s| s.bg(hsla(0., 0., 1., 0.022)))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| this.open_file(p.clone(), cx)))
                .child(
                    div()
                        .ml(px(11.))
                        .size(px(17.))
                        .flex_none()
                        .rounded(px(5.))
                        .bg(rgba((accent << 8) | 0x21))
                        .flex()
                        .items_center()
                        .justify_center()
                        .font_family(theme::FONT_MONO)
                        .text_size(px(9.5))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(accent))
                        .child(badge),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(1.))
                        .child(div().truncate().text_size(px(12.5)).line_height(px(15.6)).text_color(theme::rgb(0xe6e7ea)).child(name))
                        .when(!dir.is_empty(), |d| {
                            d.child(
                                div()
                                    .truncate()
                                    .font_family(theme::FONT_MONO)
                                    .text_size(px(10.))
                                    .line_height(px(12.5))
                                    .text_color(rgb(HEADER_DIM))
                                    .child(dir),
                            )
                        }),
                )
                .when_some(stats, |d, (a, del)| {
                    d.child(
                        div()
                            .flex_none()
                            .flex()
                            .gap(px(6.))
                            .font_family(theme::FONT_MONO)
                            .text_size(px(10.))
                            .when(a > 0, |d| d.child(div().text_color(rgb(ADD)).child(format!("+{a}"))))
                            .when(del > 0, |d| d.child(div().text_color(rgb(DEL)).child(format!("−{del}")))),
                    )
                })
        };
        let group = |label: &'static str, n: usize, color: u32, action: &'static str| {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(11.))
                .pt(px(8.))
                .pb(px(4.))
                .child(div().text_size(px(10.)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(color)).child(label.to_uppercase()))
                .child(div().text_size(px(10.)).text_color(rgb(HEADER_DIM)).child(n.to_string()))
                .child(div().ml_auto().text_size(px(10.5)).text_color(theme::rgb(0x6b6e76)).child(action))
        };
        let mut list = div().id("changes-list").h(px(self.layout.changes_h)).flex_none().pb(px(4.)).overflow_y_scroll().flex().flex_col();
        if vs_main {
            let mut all: Vec<&String> = staged.iter().chain(unstaged.iter()).copied().collect();
            all.sort();
            for p in all {
                list = list.child(file_row(p, false));
            }
        } else {
            if !staged.is_empty() {
                list = list.child(group("Staged", staged.len(), 0x9fe3bd, "− Unstage all"));
                for p in &staged {
                    list = list.child(file_row(p, true));
                }
            }
            if !unstaged.is_empty() {
                list = list.child(group("Changes", unstaged.len(), MODIFIED, "+ Stage all"));
            }
            for p in &unstaged {
                list = list.child(file_row(p, false));
            }
        }
        let footer = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(11.))
            .py(px(8.))
            .border_t_1()
            .border_color(rgb(LINE))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .font_family(theme::FONT_MONO)
                    .text_size(px(11.))
                    .child(div().text_color(theme::rgb(0x6b6e76)).child(format!("{total} file{}", if total == 1 { "" } else { "s" })))
                    .when(add > 0, |d| d.child(div().text_color(rgb(ADD)).child(format!("+{add}"))))
                    .when(del > 0, |d| d.child(div().ml(px(-2.)).text_color(rgb(DEL)).child(format!("−{del}")))),
            )
            .child(
                div()
                    .ml_auto()
                    .px(px(11.))
                    .py(px(5.))
                    .rounded(px(7.))
                    .bg(theme::rgb(0x7c5cff))
                    .text_size(px(11.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(gpui_kit::white())
                    .child("Review"),
            );
        div()
            .flex()
            .flex_col()
            .child(header)
            .when(open, |d| {
                d.child(card_divider()).child(toggle).map(|d| {
                    if total == 0 {
                        d.child(
                            div()
                                .px(px(12.))
                                .pb(px(10.))
                                .text_size(px(11.))
                                .text_color(rgb(MUTED_DIM))
                                .child(if vs_main { "No changes in this branch" } else { "No uncommitted changes" }),
                        )
                    } else {
                        d.child(list).child(self.card_grip(crate::layout::Handle::ChangesCard, cx)).child(footer)
                    }
                })
            })
    }
}
