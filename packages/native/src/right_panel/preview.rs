//! Read-only file preview: the editor pane `handleFileOpen` opens beside the
//! chat (a Monaco preview tab on the web). Here it is gpui-component's code
//! editor in read-only mode with syntect highlighting.

use gpui_kit::component::input::{Editor, EditorState};
use gpui_kit::component::text::TextView;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::app::CodibyApp;
use crate::theme;

use super::enc;

pub(crate) struct Preview {
    pub path: String,
    pub content: Option<String>,
    pub error: Option<String>,
    pub editor: Option<Entity<EditorState>>,
    pub markdown_preview: bool,
}

/// Extensions the web opens in its image tab instead of the editor.
const IMAGE_EXTS: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "avif"];

fn language_for(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => ext.to_lowercase(),
        _ => name.to_owned(),
    }
}

impl Preview {
    /// Builds the editor once the content is in (needs a window).
    pub fn ensure_editor(&mut self, window: &mut Window, cx: &mut App) {
        if self.editor.is_some() {
            return;
        }
        let Some(content) = self.content.clone() else { return };
        let lang = language_for(&self.path);
        self.editor = Some(cx.new(|cx| {
            EditorState::new(window, cx).language(lang).soft_wrap(true).default_value(content)
        }));
    }
}

impl CodibyApp {
    pub(crate) fn open_file(&mut self, path: String, cx: &mut Context<Self>) {
        self.reveal_panel(cx);
        if self.right.preview.as_ref().is_some_and(|p| p.path == path) {
            return;
        }
        let ext = language_for(&path);
        if IMAGE_EXTS.contains(&ext.as_str()) {
            self.right.preview = Some(Preview {
                path,
                content: None,
                error: Some("Image preview is not available in the native app yet.".into()),
                editor: None,
                markdown_preview: false,
            });
            cx.notify();
            return;
        }
        self.right.preview = Some(Preview { path: path.clone(), content: None, error: None, editor: None, markdown_preview: false });
        #[derive(serde::Deserialize)]
        struct FileContent {
            content: String,
        }
        let p = path.clone();
        self.rp_get::<FileContent>(format!("/files/content?path={}", enc(&path)), cx, move |this, res, _| {
            let Some(prev) = this.right.preview.as_mut().filter(|pv| pv.path == p) else { return };
            match res {
                Ok(f) => prev.content = Some(f.content),
                Err(e) => prev.error = Some(format!("Could not read the file: {e}")),
            }
        });
        cx.notify();
    }

    /// Renders just the file/markdown preview content body for embedding inside
    /// a unified dock pane alongside other tabs.
    pub(crate) fn render_preview_body(&self, p: &Preview, _cx: &mut Context<Self>) -> AnyElement {
        match (&p.editor, &p.error, p.markdown_preview) {
            (_, Some(err), _) => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(12.))
                .text_color(theme::zinc_500())
                .child(err.clone())
                .into_any_element(),
            (_, None, true) => {
                let prose = p.content.clone().unwrap_or_default();
                div()
                    .id("preview-md-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .p(px(20.))
                    .bg(theme::surface())
                    .child(
                        TextView::markdown(ElementId::Name(format!("preview-md-{}", p.path).into()), prose)
                            .style(crate::chat::markdown_style())
                            .selectable(true),
                    )
                    .into_any_element()
            }
            (Some(ed), None, false) => div()
                .size_full()
                .bg(theme::rgb(0x1e1e1e))
                .font_family(theme::FONT_MONO)
                .text_size(px(13.))
                .child(Editor::new(ed).readonly(true).bordered(false).h_full())
                .into_any_element(),
            (None, None, false) => div()
                .size_full()
                .bg(theme::rgb(0x1e1e1e))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(12.))
                .text_color(theme::zinc_600())
                .child("Loading…")
                .into_any_element(),
        }
    }

    /// The editor pane: a draggable tab strip over the file/markdown preview.
    pub(crate) fn render_preview(&self, p: &Preview, sid: &str, slot: Option<crate::dock::Slot>, cx: &mut Context<Self>) -> impl IntoElement {
        use crate::dock::{CardDrag, CardKind, DragGhost, DragKind, Slot};
        let name = p.path.rsplit('/').next().unwrap_or(&p.path).to_owned();
        let tab = div()
            .relative()
            .h_full()
            .px(px(10.))
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(px(12.))
            .text_color(theme::zinc_100())
            .child(div().size(px(7.)).rounded_full().bg(theme::amber()))
            .child(div().max_w(px(180.)).truncate().italic().child(name.clone()))
            .child(
                div()
                    .id("preview-close")
                    .size(px(16.))
                    .mr(px(-4.))
                    .rounded(px(4.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(13.))
                    .text_color(theme::zinc_500())
                    .hover(|s| s.bg(theme::surface_lighter()).text_color(theme::zinc_100()))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.right.preview = None;
                        cx.notify();
                    }))
                    .child("×"),
            )
            .child(div().absolute().left(px(10.)).right(px(10.)).bottom_0().h(px(2.)).rounded_full().bg(theme::zinc_100()));
        let body = match (&p.editor, &p.error, p.markdown_preview) {
            (_, Some(err), _) => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(12.))
                .text_color(theme::zinc_500())
                .child(err.clone())
                .into_any_element(),
            (_, None, true) => {
                let prose = p.content.clone().unwrap_or_default();
                div()
                    .id("preview-md-scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .p(px(20.))
                    .bg(theme::surface())
                    .child(
                        TextView::markdown(ElementId::Name(format!("preview-md-{}", p.path).into()), prose)
                            .style(crate::chat::markdown_style())
                            .selectable(true),
                    )
                    .into_any_element()
            }
            (Some(ed), None, false) => div()
                .size_full()
                .bg(theme::rgb(0x1e1e1e))
                .font_family(theme::FONT_MONO)
                .text_size(px(13.))
                .child(Editor::new(ed).readonly(true).bordered(false).h_full())
                .into_any_element(),
            (None, None, false) => div()
                .size_full()
                .bg(theme::rgb(0x1e1e1e))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(12.))
                .text_color(theme::zinc_600())
                .child("Loading…")
                .into_any_element(),
        };
        let header_bar = div()
            .id(SharedString::from(format!("preview-bar-{slot:?}")))
            .h(px(crate::ui::CARD_BAR_H))
            .flex_none()
            .px(px(6.))
            .flex()
            .items_center()
            .border_b_1()
            .border_color(theme::border())
            .when_some(slot, |d, s| {
                let drag = CardDrag {
                    sid: sid.to_owned(),
                    kind: CardKind::Preview,
                    from: Some(s),
                    label: name.clone(),
                    dot: theme::amber(),
                };
                let flag = self.dock.drag_kind.clone();
                d.cursor_grab().on_drag(drag, move |dr, _, _, cx| {
                    flag.set(DragKind::Card(CardKind::Preview));
                    let (label, dot) = (dr.label.clone(), dr.dot);
                    cx.new(move |_| DragGhost { label, dot })
                })
            })
            .child(tab)
            .child(div().flex_1())
            .when(slot == Some(Slot::Panel), |d| d.child(div().w(px(30.)).flex_none()));
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::surface())
            .child(header_bar)
            .child(div().flex_1().min_h_0().child(body))
    }
}
