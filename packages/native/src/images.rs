//! Pictures in the thread: the ones sent with a user message (or posted into
//! the chat), the ones inside a tool result (`lib/tool-result-images.ts`), and
//! the full-window viewer they open in (`FullscreenPreview.tsx`).
//!
//! Each picture is base64-decoded once, on first sight, and kept by
//! `<message id>#<n>`: rows are rebuilt as the list scrolls, so decoding in
//! the render path would redo it every frame.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use base64::Engine as _;
use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::Value;

use crate::api::{ChatMessage, WireImage};
use crate::app::CodibyApp;
use crate::theme;
use crate::ui::icon;

/// A decoded picture and its size in pixels.
#[derive(Clone)]
pub(crate) struct Picture {
    pub image: Arc<Image>,
    pub width: f32,
    pub height: f32,
}

thread_local! {
    static CACHE: RefCell<HashMap<String, Option<Picture>>> = RefCell::new(HashMap::new());
    static TOOL_RESULTS: RefCell<HashMap<(String, usize), Rc<ToolResultImages>>> = RefCell::new(HashMap::new());
}

/// How many pictures stay decoded before the cache starts over.
const CACHE_LIMIT: usize = 400;

pub(crate) fn key(message_id: &str, n: usize) -> String {
    format!("{message_id}#{n}")
}

fn format_of(media_type: &str) -> Option<ImageFormat> {
    Some(match media_type {
        "image/png" => ImageFormat::Png,
        "image/jpeg" | "image/jpg" => ImageFormat::Jpeg,
        "image/gif" => ImageFormat::Gif,
        "image/webp" => ImageFormat::Webp,
        "image/bmp" => ImageFormat::Bmp,
        "image/tiff" => ImageFormat::Tiff,
        _ => return None,
    })
}

fn picture(image: Arc<Image>) -> Option<Picture> {
    let (w, h) = image::ImageReader::new(std::io::Cursor::new(image.bytes()))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()?;
    Some(Picture { image, width: w as f32, height: h as f32 })
}

fn decode(media_type: &str, data: &str) -> Option<Picture> {
    let bytes = base64::engine::general_purpose::STANDARD.decode(data.trim()).ok()?;
    let format = format_of(media_type)
        .or_else(|| format_of(&format!("image/{}", image::guess_format(&bytes).ok()?.extensions_str().first()?)))?;
    picture(Arc::new(Image::from_bytes(format, bytes)))
}

/// A picture from raw file bytes, its format sniffed (Resources' images).
pub(crate) fn decode_bytes(bytes: Vec<u8>) -> Option<Picture> {
    let format = match image::guess_format(&bytes).ok()? {
        image::ImageFormat::Png => ImageFormat::Png,
        image::ImageFormat::Jpeg => ImageFormat::Jpeg,
        image::ImageFormat::Gif => ImageFormat::Gif,
        image::ImageFormat::WebP => ImageFormat::Webp,
        image::ImageFormat::Bmp => ImageFormat::Bmp,
        image::ImageFormat::Tiff => ImageFormat::Tiff,
        _ => return None,
    };
    picture(Arc::new(Image::from_bytes(format, bytes)))
}

/// A small PNG copy of an image, at most `max_w`×`max_h`, for a card: a
/// 3440×1440 screenshot drawn at card size would keep the whole bitmap on
/// the GPU for every card. Slow (decode + resize): call off the main thread.
pub(crate) fn thumbnail(bytes: &[u8], max_w: u32, max_h: u32) -> Option<Picture> {
    let img = image::load_from_memory(bytes).ok()?;
    let small = img.thumbnail(max_w, max_h);
    let mut out = std::io::Cursor::new(Vec::new());
    small.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(Picture { image: Arc::new(Image::from_bytes(ImageFormat::Png, out.into_inner())), width: small.width() as f32, height: small.height() as f32 })
}

fn insert(key: String, value: Option<Picture>) {
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() >= CACHE_LIMIT {
            c.clear();
        }
        c.insert(key, value);
    });
}

/// Files an already decoded picture (a pasted one, for its own echo).
pub(crate) fn remember(key: &str, image: Arc<Image>) {
    if let Some(p) = picture(image) {
        insert(key.to_owned(), Some(p));
    }
}

/// Maximum local image file size read for `Read` tool previews (25 MB).
const MAX_LOCAL_IMAGE_BYTES: u64 = 25 * 1024 * 1024;

pub(crate) fn file_key(path: &str) -> String {
    format!("file:{path}")
}

/// True when `path` ends with a raster image extension we can decode and preview.
pub(crate) fn is_image_path(path: &str) -> bool {
    let Some(ext) = std::path::Path::new(path).extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tif" | "tiff"
    )
}

pub(crate) fn is_read_tool(name: &str) -> bool {
    matches!(name.to_ascii_lowercase().as_str(), "read" | "read_file" | "view_file")
}

/// Returns the local image path read by a `Read` / `read_file` / `view_file` tool call, if any.
pub(crate) fn read_image_path(m: &ChatMessage) -> Option<&str> {
    let tool = m.tool_name.as_deref()?;
    if !is_read_tool(tool) {
        return None;
    }
    let input = m.tool_input.as_ref()?;
    let path = ["file_path", "Path", "path"]
        .iter()
        .find_map(|k| input.get(*k).and_then(Value::as_str))?;
    is_image_path(path).then_some(path)
}

fn decode_file(path: &str) -> Option<Picture> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_LOCAL_IMAGE_BYTES {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    let ext = std::path::Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let guessed = image::guess_format(&bytes).ok();
    let format = match guessed {
        Some(image::ImageFormat::Png) => ImageFormat::Png,
        Some(image::ImageFormat::Jpeg) => ImageFormat::Jpeg,
        Some(image::ImageFormat::Gif) => ImageFormat::Gif,
        Some(image::ImageFormat::WebP) => ImageFormat::Webp,
        Some(image::ImageFormat::Bmp) => ImageFormat::Bmp,
        Some(image::ImageFormat::Tiff) => ImageFormat::Tiff,
        _ => match ext.as_str() {
            "png" => ImageFormat::Png,
            "jpg" | "jpeg" => ImageFormat::Jpeg,
            "gif" => ImageFormat::Gif,
            "webp" => ImageFormat::Webp,
            "bmp" => ImageFormat::Bmp,
            "tif" | "tiff" => ImageFormat::Tiff,
            _ => return None,
        },
    };
    picture(Arc::new(Image::from_bytes(format, bytes)))
}

/// Decodes and caches a local image file by path so `Read` tool expansions can preview it.
pub(crate) fn get_file(path: &str) -> Option<Picture> {
    let k = file_key(path);
    if let Some(hit) = CACHE.with(|c| c.borrow().get(&k).cloned()) {
        return hit;
    }
    let p = decode_file(path);
    insert(k, p.clone());
    p
}

/// The picture under `key`, decoding `media_type`/`data` the first time.
pub(crate) fn get(key: &str, media_type: &str, data: &str) -> Option<Picture> {
    if let Some(hit) = CACHE.with(|c| c.borrow().get(key).cloned()) {
        return hit;
    }
    let p = decode(media_type, data);
    insert(key.to_owned(), p.clone());
    p
}

/// What `parseToolResultImages` finds in a tool result: its pictures (as
/// `(media_type, base64)`) and the text beside them.
#[derive(Default)]
pub(crate) struct ToolResultImages {
    pub images: Vec<WireImage>,
    pub text: String,
}

/// `parseToolResultImages`. `None` when the content holds no picture.
pub(crate) fn parse_tool_result_images(content: &Value) -> Option<ToolResultImages> {
    let parsed;
    let blocks = match content {
        Value::String(s) => {
            let t = s.trim_start();
            if !t.starts_with('[') && !t.starts_with('{') {
                return None;
            }
            parsed = serde_json::from_str::<Value>(t).ok()?;
            &parsed
        }
        other => other,
    };
    let list: Vec<&Value> = match blocks {
        Value::Array(a) => a.iter().collect(),
        Value::Object(_) => vec![blocks],
        _ => return None,
    };
    let mut out = ToolResultImages::default();
    let mut text = Vec::new();
    for b in list {
        match b.get("type").and_then(Value::as_str) {
            Some("image") if b.pointer("/source/type").and_then(Value::as_str) == Some("base64") => {
                if let Some(data) = b.pointer("/source/data").and_then(Value::as_str) {
                    let media_type = b.pointer("/source/media_type").and_then(Value::as_str).unwrap_or("image/png");
                    out.images.push(WireImage { media_type: media_type.to_owned(), data: data.to_owned() });
                }
            }
            Some("text") => {
                if let Some(t) = b.get("text").and_then(Value::as_str) {
                    text.push(t);
                }
            }
            _ => {}
        }
    }
    out.text = text.join("\n");
    (!out.images.is_empty()).then_some(out)
}

/// `parse_tool_result_images` for result message `m`, parsed once per content.
pub(crate) fn tool_result_images(m: &ChatMessage) -> Option<Rc<ToolResultImages>> {
    let len = match &m.content {
        Value::String(s) => s.len(),
        _ => 0,
    };
    // Cheap test first: only a JSON content array can carry one.
    if !matches!(&m.content, Value::String(s) if s.contains("\"image\"")) && !m.content.is_array() {
        return None;
    }
    let k = (m.id.clone(), len);
    if let Some(hit) = TOOL_RESULTS.with(|c| c.borrow().get(&k).cloned()) {
        return (!hit.images.is_empty()).then_some(hit);
    }
    let parsed = Rc::new(parse_tool_result_images(&m.content).unwrap_or_default());
    TOOL_RESULTS.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() >= CACHE_LIMIT {
            c.clear();
        }
        c.insert(k, parsed.clone());
    });
    (!parsed.images.is_empty()).then_some(parsed)
}

/// A picture `max_h` tall at most, its width following, no wider than `max_w`.
fn fit(p: &Picture, max_w: f32, max_h: f32) -> (f32, f32) {
    let s = (max_h / p.height).min(max_w / p.width).min(1.);
    ((p.width * s).max(1.), (p.height * s).max(1.))
}

/// One clickable picture of the thread, `key`ed for the viewer.
pub(crate) fn thumb(key: &str, pic: &WireImage, max_w: f32, max_h: f32, cover: bool, open: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>) -> AnyElement {
    let Some(p) = get(key, &pic.media_type, &pic.data) else {
        return div()
            .px(px(8.))
            .py(px(4.))
            .rounded(px(4.))
            .border_1()
            .border_color(theme::border())
            .text_size(px(11.))
            .text_color(theme::zinc_500())
            .child("image")
            .into_any_element();
    };
    let (w, h) = fit(&p, max_w, max_h);
    let key = key.to_owned();
    div()
        .id(SharedString::from(format!("img-{key}")))
        // As wide as fits up to `w`, the height following the picture's
        // shape (`max-w-full` with `max-h-*`).
        .w(px(w))
        .max_w_full()
        .flex_shrink(1.)
        .aspect_ratio(w / h)
        .rounded(px(4.))
        .overflow_hidden()
        .border_1()
        .border_color(theme::border())
        .cursor_pointer()
        .child(img(p.image.clone()).size_full().object_fit(if cover { ObjectFit::Cover } else { ObjectFit::Contain }))
        .when_some(open, |d, open| {
            d.on_click(move |_, window, cx| {
                cx.stop_propagation();
                open(key.clone(), window, cx);
            })
        })
        .into_any_element()
}

/// Clickable thumbnail for a local image file (e.g. an expanded `Read` tool call).
pub(crate) fn file_thumb(
    path: &str,
    p: &Picture,
    max_w: f32,
    max_h: f32,
    open: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
) -> AnyElement {
    let (w, h) = fit(p, max_w, max_h);
    let key = file_key(path);
    div()
        .id(SharedString::from(format!("img-{key}")))
        .w(px(w))
        .max_w_full()
        .flex_shrink(1.)
        .aspect_ratio(w / h)
        .rounded(px(4.))
        .overflow_hidden()
        .border_1()
        .border_color(theme::border())
        .cursor_pointer()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(img(p.image.clone()).size_full().object_fit(ObjectFit::Contain))
        .when_some(open, |d, open| {
            d.on_click(move |_, window, cx| {
                cx.stop_propagation();
                open(key.clone(), window, cx);
            })
        })
        .into_any_element()
}

/// The full-window viewer: one picture large, the thread's others in a strip.
pub(crate) struct Viewer {
    pub items: Vec<Picture>,
    pub index: usize,
    pub focus: FocusHandle,
}

/// Every picture of `messages` (and the queue) in thread order, by key.
pub(crate) fn thread_gallery(chat: &crate::app::Chat) -> Vec<(String, Picture)> {
    let mut out = Vec::new();
    let add = |id: &str, imgs: &[WireImage], out: &mut Vec<(String, Picture)>| {
        for (i, im) in imgs.iter().enumerate() {
            let k = key(id, i);
            if let Some(p) = get(&k, &im.media_type, &im.data) {
                out.push((k, p));
            }
        }
    };
    for m in &chat.messages {
        if m.parent_tool_use_id.is_some() {
            continue;
        }
        if !m.images.is_empty() {
            add(&m.id, &m.images, &mut out);
        } else if m.is_tool_result {
            if let Some(t) = tool_result_images(m) {
                add(&m.id, &t.images, &mut out);
            }
        } else if let Some(path) = read_image_path(m) {
            let k = file_key(path);
            if !out.iter().any(|(existing, _)| existing == &k) {
                if let Some(p) = get_file(path) {
                    out.push((k, p));
                }
            }
        }
    }
    for q in &chat.queued {
        add(&q.id, &q.images, &mut out);
    }
    out
}

impl CodibyApp {
    /// Opens the viewer on picture `key` of session `sid`'s thread.
    pub(crate) fn open_image(&mut self, sid: &str, key: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat) = self.chats.get(sid) else { return };
        let mut gallery = thread_gallery(chat);
        if !gallery.iter().any(|(k, _)| k == key) {
            if let Some(path) = key.strip_prefix("file:") {
                if let Some(p) = get_file(path) {
                    gallery.push((key.to_owned(), p));
                }
            }
        }
        let index = gallery.iter().position(|(k, _)| k == key).unwrap_or(0);
        let items: Vec<Picture> = gallery.into_iter().map(|(_, p)| p).collect();
        if items.is_empty() {
            return;
        }
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        self.image_viewer = Some(Viewer { items, index, focus });
        cx.notify();
    }

    /// Opens the viewer on `items` (not a thread's pictures: Resources').
    pub(crate) fn open_pictures(&mut self, items: Vec<Picture>, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if items.is_empty() {
            return;
        }
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let index = index.min(items.len() - 1);
        self.image_viewer = Some(Viewer { items, index, focus });
        cx.notify();
    }

    fn close_image_viewer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.image_viewer = None;
        self.composer.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    fn step_image_viewer(&mut self, delta: isize, cx: &mut Context<Self>) {
        if let Some(v) = &mut self.image_viewer {
            let n = v.items.len() as isize;
            v.index = ((v.index as isize + delta).rem_euclid(n)) as usize;
            cx.notify();
        }
    }

    pub(crate) fn render_image_viewer(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let v = self.image_viewer.as_ref()?;
        let p = v.items.get(v.index)?;
        let many = v.items.len() > 1;
        let vp = window.viewport_size();
        let strip_h = if many { 76. } else { 0. };
        let (w, h) = fit(p, f32::from(vp.width) - 32., f32::from(vp.height) - 96. - strip_h);
        let round_btn = |id: &'static str| {
            div()
                .id(id)
                .size(px(36.))
                .rounded_full()
                .bg(hsla(240. / 360., 0.06, 0.1, 0.7))
                .border_1()
                .border_color(hsla(0., 0., 1., 0.1))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
        };
        let mut root = div()
            .id("image-viewer")
            .absolute()
            .inset_0()
            .occlude()
            .track_focus(&v.focus)
            .bg(hsla(0., 0., 0., 0.95))
            .flex()
            .items_center()
            .justify_center()
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                match ev.keystroke.key.as_str() {
                    "escape" => this.close_image_viewer(window, cx),
                    "left" => this.step_image_viewer(-1, cx),
                    "right" => this.step_image_viewer(1, cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.close_image_viewer(window, cx)))
            .child(
                div()
                    .id("image-viewer-current")
                    .w(px(w))
                    .h(px(h))
                    .mb(px(strip_h))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(img(p.image.clone()).size_full().object_fit(ObjectFit::Contain)),
            )
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(px(56.))
                    .px(px(16.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .when(many, |d| {
                        d.child(div().text_size(px(11.)).text_color(theme::zinc_500()).child(format!("{} / {}", v.index + 1, v.items.len())))
                    })
                    .child(div().flex_1())
                    .child(
                        round_btn("image-viewer-close")
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(|this, _, window, cx| this.close_image_viewer(window, cx)))
                            .child(icon(IconName::Close, 14., theme::zinc_200())),
                    ),
            );
        if many {
            for (id, delta, ic, left) in [("image-viewer-prev", -1, IconName::ChevronLeft, true), ("image-viewer-next", 1, IconName::ChevronRight, false)] {
                let b = round_btn(id)
                    .absolute()
                    .top(px((f32::from(vp.height) - strip_h) / 2. - 18.))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| this.step_image_viewer(delta, cx)))
                    .child(icon(ic, 16., theme::zinc_200()));
                root = root.child(if left { b.left(px(12.)) } else { b.right(px(12.)) });
            }
            let strip = div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .flex()
                .justify_center()
                .px(px(12.))
                .pb(px(8.))
                .child(
                    div()
                        .id("image-viewer-strip")
                        .max_w_full()
                        .overflow_x_scroll()
                        .flex()
                        .gap(px(6.))
                        .p(px(8.))
                        .rounded(px(16.))
                        .bg(hsla(240. / 360., 0.06, 0.1, 0.7))
                        .border_1()
                        .border_color(hsla(0., 0., 1., 0.1))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .children(v.items.iter().enumerate().map(|(i, it)| {
                            let active = i == v.index;
                            div()
                                .id(("image-viewer-thumb", i))
                                .flex_none()
                                .size(px(48.))
                                .rounded(px(8.))
                                .overflow_hidden()
                                .border_1()
                                .border_color(if active { hsla(0., 0., 1., 0.8) } else { hsla(0., 0., 1., 0.1) })
                                .when(!active, |d| d.opacity(0.6))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(v) = &mut this.image_viewer {
                                        v.index = i;
                                    }
                                    cx.notify();
                                }))
                                .child(img(it.image.clone()).size_full().object_fit(ObjectFit::Cover))
                        })),
                );
            root = root.child(strip);
        }
        Some(root.into_any_element())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let img = image::RgbaImage::from_pixel(w, h, image::Rgba([10, 20, 30, 255]));
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img).write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[::core::prelude::v1::test]
    fn wide_screenshot_thumbnail_keeps_its_shape() {
        let t = thumbnail(&png(3440, 1440), 392, 240).unwrap();
        assert_eq!((t.width, t.height), (392., 164.));
    }

    #[::core::prelude::v1::test]
    fn raw_bytes_decode_with_their_real_size() {
        let p = decode_bytes(png(40, 20)).unwrap();
        assert_eq!((p.width, p.height), (40., 20.));
        assert!(decode_bytes(b"not an image".to_vec()).is_none());
    }

    fn png_b64() -> String {
        let img = image::RgbaImage::from_pixel(6, 3, image::Rgba([1, 2, 3, 255]));
        let mut out = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(img).write_to(&mut out, image::ImageFormat::Png).unwrap();
        base64::engine::general_purpose::STANDARD.encode(out.into_inner())
    }

    #[::core::prelude::v1::test]
    fn decodes_once_and_reads_the_size() {
        let data = png_b64();
        let a = get("m#0", "image/png", &data).unwrap();
        assert_eq!((a.width, a.height), (6., 3.));
        // A second call is the cached decode, even with other data.
        let b = get("m#0", "image/png", "garbage").unwrap();
        assert!(Arc::ptr_eq(&a.image, &b.image));
        assert!(get("bad#0", "image/png", "!!!").is_none());
    }

    #[::core::prelude::v1::test]
    fn tool_result_pictures_come_out_of_the_content_array() {
        let data = png_b64();
        let content = json!([
            {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": data}},
            {"type": "text", "text": "a screenshot"}
        ])
        .to_string();
        let parsed = parse_tool_result_images(&Value::String(content)).unwrap();
        assert_eq!(parsed.images.len(), 1);
        assert_eq!(parsed.text, "a screenshot");
        assert!(parse_tool_result_images(&json!("plain output")).is_none());
        assert!(parse_tool_result_images(&json!("[{\"type\":\"text\",\"text\":\"x\"}]")).is_none());
    }

    #[::core::prelude::v1::test]
    fn fit_keeps_the_aspect() {
        let p = Picture { image: Arc::new(Image::from_bytes(ImageFormat::Png, vec![])), width: 400., height: 200. };
        assert_eq!(fit(&p, 1000., 160.), (320., 160.));
        assert_eq!(fit(&p, 100., 160.), (100., 50.));
        assert_eq!(fit(&p, 1000., 1000.), (400., 200.));
    }

    #[::core::prelude::v1::test]
    fn local_image_file_loads_and_caches_for_read_tool() {
        let img = image::RgbaImage::from_pixel(12, 8, image::Rgba([40, 120, 200, 255]));
        let path = std::env::temp_dir().join(format!("codiby-read-preview-{}.png", std::process::id()));
        img.save(&path).unwrap();
        let path_str = path.to_string_lossy().into_owned();
        assert!(is_image_path(&path_str));
        assert!(!is_image_path("/tmp/notes.rs"));
        let p = get_file(&path_str).expect("local png should decode");
        assert_eq!((p.width, p.height), (12., 8.));
        let p2 = get_file(&path_str).expect("cached decode");
        assert!(Arc::ptr_eq(&p.image, &p2.image));
        let _ = std::fs::remove_file(&path);
    }
}
