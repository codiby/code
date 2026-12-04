//! Composer (`ChatComposer.tsx`): input, provider/model/effort/mode selects, send/stop.

use gpui_kit::assets::IconName;
use gpui_kit::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::component::input::Textarea;
use crate::format::capitalize;
use crate::menus::Menu;
use crate::ui::icon;

use crate::app::CodibyApp;
use crate::theme;

use std::sync::Arc;

use base64::Engine as _;
use serde_json::{Value, json};

/// `MAX_IMAGE_BYTES` in `ChatComposer.tsx`.
const MAX_IMAGE_BYTES: usize = 10 * 1024 * 1024;

/// An image waiting in the composer: what goes on the wire (`images` of
/// `send_message`) plus the decoded thumbnail.
#[derive(Clone)]
pub(crate) struct PastedImage {
    pub media_type: &'static str,
    pub data: String,
    pub thumb: Arc<Image>,
}

impl PastedImage {
    /// Formats the model accepts go through as they are; TIFF and BMP (what
    /// macOS screenshots and some apps put on the clipboard) become PNG.
    fn from_bytes(format: ImageFormat, bytes: Vec<u8>) -> Option<Self> {
        let (media_type, format, bytes) = match format {
            ImageFormat::Png => ("image/png", format, bytes),
            ImageFormat::Jpeg => ("image/jpeg", format, bytes),
            ImageFormat::Gif => ("image/gif", format, bytes),
            ImageFormat::Webp => ("image/webp", format, bytes),
            ImageFormat::Tiff | ImageFormat::Bmp => {
                let decoded = image::load_from_memory(&bytes).ok()?;
                let mut png = std::io::Cursor::new(Vec::new());
                decoded.write_to(&mut png, image::ImageFormat::Png).ok()?;
                ("image/png", ImageFormat::Png, png.into_inner())
            }
            _ => return None,
        };
        if bytes.len() > MAX_IMAGE_BYTES {
            eprintln!("codiby: pasted image over 10 MB, skipped");
            return None;
        }
        Some(Self {
            media_type,
            data: base64::engine::general_purpose::STANDARD.encode(&bytes),
            thumb: Arc::new(Image::from_bytes(format, bytes)),
        })
    }

    pub(crate) fn from_path(path: &std::path::Path) -> Option<Self> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        let format = match ext.as_str() {
            "png" => ImageFormat::Png,
            "jpg" | "jpeg" => ImageFormat::Jpeg,
            "gif" => ImageFormat::Gif,
            "webp" => ImageFormat::Webp,
            "tif" | "tiff" => ImageFormat::Tiff,
            "bmp" => ImageFormat::Bmp,
            _ => return None,
        };
        Self::from_bytes(format, std::fs::read(path).ok()?)
    }

    pub(crate) fn wire(images: &[PastedImage]) -> Value {
        Value::Array(images.iter().map(|i| json!({"media_type": i.media_type, "data": i.data})).collect())
    }
}

impl CodibyApp {
    /// ⌘V in the composer: images on the clipboard (bitmap data or copied
    /// image files) are attached; returns false when there were none, so
    /// the text input pastes as usual.
    pub(crate) fn paste_images(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(item) = cx.read_from_clipboard() else { return false };
        let mut found = false;
        for entry in &item.entries {
            match entry {
                ClipboardEntry::Image(img) => {
                    found = true;
                    if let Some(p) = PastedImage::from_bytes(img.format, img.bytes.clone()) {
                        self.pasted_images.push(p);
                    }
                }
                ClipboardEntry::ExternalPaths(paths) => {
                    for p in paths.paths().iter().filter_map(|p| PastedImage::from_path(p)) {
                        found = true;
                        self.pasted_images.push(p);
                    }
                }
                ClipboardEntry::String(_) => {}
            }
        }
        if found {
            cx.notify();
        }
        found
    }

    fn render_pasted_images(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div().pt(px(12.)).px(px(14.)).flex().flex_wrap().gap(px(8.)).children(self.pasted_images.iter().enumerate().map(|(i, p)| {
            div()
                .id(("pasted-image", i))
                .group("pasted")
                .relative()
                .size(px(64.))
                .rounded(px(10.))
                .overflow_hidden()
                .border_1()
                .border_color(theme::border_light())
                .bg(theme::surface_light())
                .child(img(p.thumb.clone()).size_full().object_fit(ObjectFit::Cover))
                .child(
                    div()
                        .id(("pasted-image-remove", i))
                        .absolute()
                        .top(px(3.))
                        .right(px(3.))
                        .size(px(18.))
                        .rounded_full()
                        .bg(hsla(0., 0., 0., 0.65))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if i < this.pasted_images.len() {
                                this.pasted_images.remove(i);
                            }
                            cx.notify();
                        }))
                        .child(icon(IconName::Close, 10., gpui_kit::white())),
                )
        }))
    }


    pub(crate) fn render_composer(&self, in_session: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let target = self.composer_target();
        let session = target.as_ref().and_then(|id| self.sessions.iter().find(|s| &s.id == id));
        let streaming = target.as_ref().and_then(|id| self.chats.get(id)).is_some_and(|c| c.streaming);
        let model_label = match self.current_model() {
            Some(m) => self.model_label(&m),
            None => {
                let provider = self.composer_provider();
                let id = self
                    .host_default_model(&provider)
                    .or_else(|| session.and_then(|s| s.provider_default_model.clone()));
                match id {
                    Some(id) => format!("Default ({})", self.model_label(&id)),
                    None => "Default".into(),
                }
            }
        };
        let effort = self
            .current_effort()
            .map(|e| crate::menus::EFFORTS.iter().find(|(id, _)| *id == e).map(|(_, l)| l.to_string()).unwrap_or_else(|| capitalize(&e)))
            .unwrap_or_else(|| "Effort".into());
        let mode = self.current_mode();
        let (mode_label, danger) = match mode.as_str() {
            "acceptEdits" => ("Accept Edits", false),
            "plan" => ("Plan", false),
            "default" => ("Ask", false),
            _ => ("Bypass All", true),
        };
        let send_active = streaming || !self.pasted_images.is_empty() || !self.composer.read(cx).value().trim().is_empty();
        div()
            .w_full()
            .min_w_0()
            .rounded(px(18.))
            .bg(theme::composer_frame())
            .shadow(vec![
                BoxShadow { color: hsla(0., 0., 1., 0.12), offset: point(px(0.), px(1.)), blur_radius: px(0.), spread_radius: px(0.), inset: true },
                BoxShadow { color: hsla(0., 0., 0., 0.28), offset: point(px(0.), px(8.)), blur_radius: px(22.), spread_radius: px(0.), inset: false },
                BoxShadow { color: hsla(0., 0., 1., 0.06), offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(1.), inset: false },
            ])
            .when(!self.pasted_images.is_empty(), |d| d.child(self.render_pasted_images(cx)))
            .children(target.as_deref().and_then(|id| self.render_reply_tray(id, cx)))
            .child(
                self.composer_handlers(div(), cx)
                    .relative()
                    .pt(px(14.))
                    .px(px(16.))
                    .child({
                        let at = self.composer_bounds.clone();
                        canvas(move |b, _, _| at.set(Some(b)), |_, _, _, _| {}).absolute().top_0().left_0().size_full()
                    })
                    .capture_action(cx.listener(|this, _: &gpui_kit::component::input::Paste, _, cx| {
                        if this.paste_images(cx) {
                            cx.stop_propagation();
                        }
                    }))
                    // Escape with quotes waiting drops the last one.
                    .capture_action(cx.listener(|this, _: &gpui_kit::component::input::Escape, window, cx| {
                        if this.composer_escape(window, cx) {
                            cx.stop_propagation();
                        }
                    }))
                    .child(
                    Textarea::new(&self.composer)
                        .token({
                            let composer = self.composer.clone();
                            move |t, _, _| crate::quote_ui::quote_chip(composer.clone(), t)
                        })
                        .appearance(false)
                        .text_size(px(14.))
                        .text_color(theme::zinc_200()),
                ),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .px(px(8.))
                    .pb(px(8.))
                    .pt(px(6.))
                    .flex()
                    .items_end()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(4.))
                            .child(
                                div()
                                    .size(px(28.))
                                    .flex_none()
                                    .rounded_full()
                                    .border_1()
                                    .border_color(theme::border_light())
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icon(IconName::Plus, 14., theme::zinc_400())),
                            )
                            .when(in_session, |d| {
                                let can_switch = target.as_deref().is_some_and(|id| self.is_session_empty(id));
                                let provider = self.composer_provider();
                                let label = crate::new_session::provider_label(&provider);
                                let dot = crate::new_session::provider_color(&provider);
                                let provider_chip: AnyElement = if can_switch {
                                    let open = self.open_menu == Some(Menu::Provider);
                                    div()
                                        .relative()
                                        .child(
                                            div()
                                                .id("sel-provider")
                                                .h(px(28.))
                                                .flex_none()
                                                .pl(px(9.))
                                                .pr(px(8.))
                                                .rounded(px(9.))
                                                .flex()
                                                .items_center()
                                                .gap(px(6.))
                                                .whitespace_nowrap()
                                                .text_size(px(12.))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(theme::zinc_300())
                                                .when(open, |d| d.bg(theme::surface_lighter()))
                                                .hover(|s| s.bg(theme::surface_lighter()))
                                                .cursor_pointer()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.toggle_menu(Menu::Provider);
                                                    cx.notify();
                                                }))
                                                .child(div().size(px(10.)).flex_none().rounded(px(3.)).bg(dot))
                                                .child(label)
                                                .child(icon(IconName::ChevronDown, 12., theme::zinc_500())),
                                        )
                                        .when(open, |d| d.child(self.render_menu(Menu::Provider, Anchor::BottomLeft, cx)))
                                        .into_any_element()
                                } else {
                                    div()
                                        .h(px(28.))
                                        .flex_none()
                                        .px(px(8.))
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .whitespace_nowrap()
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme::zinc_500())
                                        .child(div().size(px(10.)).flex_none().rounded(px(3.)).bg(dot))
                                        .child(label)
                                        .into_any_element()
                                };
                                let cwd_label = session
                                    .map(|s| s.cwd.as_str())
                                    .filter(|c| !c.is_empty())
                                    .map(crate::format::short_cwd);
                                d.child(provider_chip).when(can_switch, |d| {
                                    let open = self.open_menu == Some(Menu::Folder);
                                    d.child(
                                        div()
                                            .relative()
                                            .child(
                                                div()
                                                    .id("sel-folder")
                                                    .h(px(28.))
                                                    .flex_none()
                                                    .pl(px(9.))
                                                    .pr(px(8.))
                                                    .rounded(px(9.))
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(5.))
                                                    .whitespace_nowrap()
                                                    .text_size(px(12.))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(theme::zinc_400())
                                                    .when(open, |d| d.bg(theme::surface_lighter()))
                                                    .hover(|s| s.bg(theme::surface_lighter()))
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.toggle_menu(Menu::Folder);
                                                        cx.notify();
                                                    }))
                                                    .child(icon(IconName::FolderClosed, 12., theme::zinc_500()))
                                                    .child(cwd_label.unwrap_or_else(|| "Folder".into()))
                                                    .child(icon(IconName::ChevronDown, 12., theme::zinc_500())),
                                            )
                                            .when(open, |d| d.child(self.render_menu(Menu::Folder, Anchor::BottomLeft, cx))),
                                    )
                                })
                            })
                            .child(self.select_chip(Menu::Model, model_label, false, cx))
                            .child(self.select_chip(Menu::Effort, effort, false, cx))
                            .child(self.select_chip(Menu::Mode, mode_label.into(), danger, cx)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(icon(IconName::Mic, 15., theme::zinc_500()))
                            .child(
                                div()
                                    .id("send")
                                    .size(px(30.))
                                    .flex_none()
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(if send_active { theme::rgb(0x6d4ee0) } else { theme::surface_light() })
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if streaming {
                                            if let Some(id) = this.composer_target() {
                                                this.client_for(&id).interrupt(&id);
                                            }
                                        } else {
                                            this.submit(window, cx);
                                        }
                                    }))
                                    .child(if streaming {
                                        div().size(px(10.)).rounded(px(2.)).bg(gpui_kit::white()).into_any_element()
                                    } else {
                                        icon(IconName::Send, 14., if send_active { gpui_kit::white().into() } else { Hsla::from(theme::zinc_600()) })
                                            .into_any_element()
                                    }),
                            ),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::PastedImage;
    use gpui_kit::ImageFormat;

    fn encoded(format: image::ImageFormat) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(4, 3, image::Rgba([200, 30, 90, 255]));
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img).write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    #[::core::prelude::v1::test]
    fn png_passes_through() {
        let bytes = encoded(image::ImageFormat::Png);
        let p = PastedImage::from_bytes(ImageFormat::Png, bytes.clone()).unwrap();
        assert_eq!(p.media_type, "image/png");
        use base64::Engine as _;
        assert_eq!(base64::engine::general_purpose::STANDARD.decode(&p.data).unwrap(), bytes);
    }

    #[::core::prelude::v1::test]
    fn tiff_becomes_png() {
        let p = PastedImage::from_bytes(ImageFormat::Tiff, encoded(image::ImageFormat::Tiff)).unwrap();
        assert_eq!(p.media_type, "image/png");
        use base64::Engine as _;
        let png = base64::engine::general_purpose::STANDARD.decode(&p.data).unwrap();
        assert_eq!(image::load_from_memory(&png).unwrap().width(), 4);
        let wire = PastedImage::wire(&[p]);
        assert_eq!(wire[0]["media_type"], "image/png");
    }

    #[::core::prelude::v1::test]
    fn unsupported_format_is_skipped() {
        assert!(PastedImage::from_bytes(ImageFormat::Svg, b"<svg/>".to_vec()).is_none());
    }
}
