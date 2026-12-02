//! Read-only file preview: the editor pane `handleFileOpen` opens beside the
//! chat (a Monaco preview tab on the web). Here it is gpui-component's code
//! editor in read-only mode with syntect highlighting.

use gpui_kit::component::input::{Editor, EditorState};
use gpui_kit::*;

use crate::app::CodibyApp;
use crate::theme;

use super::enc;

pub(crate) struct Preview {
    pub path: String,
    pub content: Option<String>,
    pub error: Option<String>,
    pub editor: Option<Entity<EditorState>>,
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
            });
            cx.notify();
            return;
        }
        self.right.preview = Some(Preview { path: path.clone(), content: None, error: None, editor: None });
        #[derive(serde::Deserialize)]
        struct FileContent {
            content: String,
        }
        let p = path.clone();
        self.rp_get::<FileContent>(format!("/file-content?path={}", enc(&path)), cx, move |this, res, _| {
            let Some(prev) = this.right.preview.as_mut().filter(|pv| pv.path == p) else { return };
            match res {
                Ok(f) => prev.content = Some(f.content),
                Err(e) => prev.error = Some(format!("Could not read the file: {e}")),
            }
        });
        cx.notify();
    }

    /// The editor pane: a 32px tab strip (`EditorTabs`) over the editor.
    pub(crate) fn render_preview(&self, p: &Preview, cx: &mut Context<Self>) -> impl IntoElement {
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
            .child(div().size(px(7.)).rounded_full().bg(theme::zinc_400()))
            .child(div().max_w(px(160.)).truncate().italic().child(name))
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
        let body = match (&p.editor, &p.error) {
            (_, Some(err)) => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(12.))
                .text_color(theme::zinc_500())
                .child(err.clone())
                .into_any_element(),
            (Some(ed), None) => div()
                .size_full()
                .bg(theme::rgb(0x1e1e1e))
                .font_family(theme::FONT_MONO)
                .text_size(px(13.))
                .child(Editor::new(ed).readonly(true).bordered(false).h_full())
                .into_any_element(),
            (None, None) => div()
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
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::surface())
            .child(
                div()
                    .h(px(32.))
                    .flex_none()
                    .px(px(4.))
                    .flex()
                    .items_stretch()
                    .border_b_1()
                    .border_color(theme::border())
                    .child(tab),
            )
            .child(div().flex_1().min_h_0().child(body))
    }
}
