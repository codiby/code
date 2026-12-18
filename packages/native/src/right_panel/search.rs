//! Search-in-files card (`search/SearchPanel.tsx`), backed by `GET /search`.

use gpui_kit::assets::IconName;
use gpui_kit::component::input::Input;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::api;
use crate::app::CodibyApp;
use crate::theme;
use crate::ui::icon;

use super::explorer::{HEADER_DIM, card_divider};
use super::{SearchHit, enc};

impl CodibyApp {
    /// Debounced (150 ms) search; a newer keystroke drops older results.
    pub(crate) fn run_search(&mut self, cx: &mut Context<Self>) {
        let query = self.right.search_input.as_ref().map(|i| i.read(cx).value().trim().to_string()).unwrap_or_default();
        let ignore = self.right.ignore_input.as_ref().map(|i| i.read(cx).value().trim().to_string()).unwrap_or_default();
        self.right.search_query = query.clone();
        self.right.search_seq += 1;
        let seq = self.right.search_seq;
        let Some(root) = self.right.root.clone().filter(|_| !query.is_empty()) else {
            self.right.search_results.clear();
            self.right.searching = false;
            cx.notify();
            return;
        };
        self.right.searching = true;
        let mut path = format!(
            "/files/search?root={}&q={}&case={}",
            enc(&root),
            enc(&query),
            if self.right.case_sensitive { "sensitive" } else { "insensitive" }
        );
        if !ignore.is_empty() {
            path.push_str(&format!("&ignore={}", enc(&ignore)));
        }
        let port = self.active_port();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(std::time::Duration::from_millis(150)).await;
            if this.update(cx, |this, _| this.right.search_seq != seq).unwrap_or(true) {
                return;
            }
            let res = cx.background_executor().spawn(async move { api::get_json(port, &path) }).await;
            let hits: Vec<SearchHit> = res
                .ok()
                .and_then(|v| v.get("results").cloned())
                .and_then(|r| serde_json::from_value(r).ok())
                .unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                if this.right.search_seq == seq {
                    this.right.search_results = hits;
                    this.right.searching = false;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub(crate) fn render_search_card(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let input_box = |input: Option<&Entity<gpui_kit::component::input::InputState>>, size: f32| {
            div()
                .w_full()
                .h(px(if size > 11.5 { 26. } else { 24. }))
                .rounded(px(4.))
                .bg(theme::surface())
                .border_1()
                .border_color(theme::border())
                .pl(px(8.))
                .flex()
                .items_center()
                .text_size(px(size))
                .text_color(theme::zinc_200())
                .when_some(input, |d, i| d.child(Input::new(i).appearance(false).p_0().text_size(px(size))))
        };
        let case_on = self.right.case_sensitive;
        let case_btn = div()
            .id("search-case")
            .size(px(20.))
            .flex_none()
            .mr(px(4.))
            .rounded(px(4.))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(10.))
            .font_weight(FontWeight::SEMIBOLD)
            .map(|d| if case_on { d.bg(theme::rgba(0x7f22fe4d)).text_color(theme::rgb(0xc4b4ff)) } else { d.text_color(theme::zinc_500()) })
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                this.right.case_sensitive = !this.right.case_sensitive;
                this.run_search(cx);
            }))
            .child("Aa");
        // Group hits by file, keeping the server's order.
        let mut groups: Vec<(String, Vec<&SearchHit>)> = Vec::new();
        for h in &self.right.search_results {
            let f = h.file.strip_prefix("./").unwrap_or(&h.file).to_owned();
            match groups.iter_mut().find(|(k, _)| *k == f) {
                Some((_, v)) => v.push(h),
                None => groups.push((f, vec![h])),
            }
        }
        let root = self.right.root.clone().unwrap_or_default();
        let mut results = div().id("search-results").flex_1().min_h_0().overflow_y_scroll().flex().flex_col();
        if self.right.searching {
            results = results.child(div().py(px(16.)).flex().justify_center().text_size(px(11.)).text_color(theme::zinc_600()).child("Searching..."));
        } else if !self.right.search_query.is_empty() && groups.is_empty() {
            results = results.child(div().py(px(16.)).flex().justify_center().text_size(px(11.)).text_color(theme::zinc_600()).child("No results"));
        }
        for (file, hits) in groups {
            let collapsed = self.right.search_collapsed.contains(&file);
            let filename = file.rsplit('/').next().unwrap_or(&file).to_owned();
            let dir = file[..file.len() - filename.len()].trim_end_matches('/').to_owned();
            let key = file.clone();
            let mut block = div().border_b_1().border_color(Hsla::from(theme::border()).opacity(0.3)).child(
                div()
                    .id(SharedString::from(format!("sf-{file}")))
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .px(px(6.))
                    .py(px(4.))
                    .hover(|s| s.bg(Hsla::from(theme::surface_light()).opacity(0.4)))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.right.search_collapsed.remove(&key) {
                            this.right.search_collapsed.insert(key.clone());
                        }
                        cx.notify();
                    }))
                    .child(icon(if collapsed { IconName::ChevronRight } else { IconName::ChevronDown }, 12., theme::zinc_500()))
                    .child(div().truncate().text_size(px(11.)).text_color(theme::zinc_300()).child(filename))
                    .when(!dir.is_empty(), |d| d.child(div().truncate().text_size(px(10.)).text_color(theme::zinc_600()).child(dir)))
                    .child(
                        div()
                            .ml_auto()
                            .flex_none()
                            .px(px(4.))
                            .rounded(px(4.))
                            .bg(Hsla::from(theme::surface_light()).opacity(0.4))
                            .text_size(px(10.))
                            .text_color(theme::zinc_500())
                            .child(hits.len().to_string()),
                    ),
            );
            if !collapsed {
                for (i, h) in hits.into_iter().enumerate() {
                    let abs = if root.is_empty() { file.clone() } else { format!("{root}/{file}") };
                    block = block.child(
                        div()
                            .id(SharedString::from(format!("sh-{file}-{i}")))
                            .flex()
                            .items_baseline()
                            .gap(px(8.))
                            .pl(px(24.))
                            .pr(px(8.))
                            .py(px(2.))
                            .hover(|s| s.bg(Hsla::from(theme::surface_light()).opacity(0.5)))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| this.open_file(abs.clone(), cx)))
                            .child(div().flex_none().text_size(px(10.)).text_color(theme::zinc_600()).child(h.line.to_string()))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(theme::FONT_MONO)
                                    .text_size(px(10.))
                                    .text_color(theme::zinc_400())
                                    .child(h.text.trim().to_owned()),
                            ),
                    );
                }
            }
            results = results.child(block);
        }
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .rounded(px(11.))
            .border_1()
            .border_color(theme::rgb(0x1e1f24))
            .bg(theme::rgb(0x141519))
            .overflow_hidden()
            .child(
                div()
                    .h(px(34.))
                    .flex_none()
                    .px(px(11.))
                    .flex()
                    .items_center()
                    .gap(px(9.))
                    .child(div().size(px(15.)).flex().items_center().justify_center().child(icon(IconName::Search, 13., theme::rgb(0x7c5cff))))
                    .child(div().text_size(px(10.5)).font_weight(FontWeight::SEMIBOLD).text_color(theme::explorer_header()).child("SEARCH"))
                    .child(
                        div()
                            .id("search-close")
                            .ml_auto()
                            .size(px(22.))
                            .rounded(px(6.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .hover(|s| s.bg(theme::rgb(0x191a1f)))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.right.search_active = false;
                                cx.notify();
                            }))
                            .child(icon(IconName::X, 14., rgb(HEADER_DIM))),
                    ),
            )
            .child(card_divider())
            .child(
                div()
                    .px(px(8.))
                    .py(px(8.))
                    .border_b_1()
                    .border_color(theme::border())
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(input_box(self.right.search_input.as_ref(), 12.).child(case_btn))
                    .child(input_box(self.right.ignore_input.as_ref(), 11.).pr(px(8.))),
            )
            .child(results)
    }
}
