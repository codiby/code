//! Composer (`ChatComposer.tsx`): input, provider/model/effort/mode selects, send/stop.

use gpui_kit::assets::IconName;
use gpui_kit::*;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::component::input::Textarea;
use gpui_kit::component::ActiveTheme as _;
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
/// `MAX_UPLOAD_BYTES` in `ChatComposer.tsx` (100 MB for remote file uploads).
const MAX_UPLOAD_BYTES: usize = 100 * 1024 * 1024;
/// Large paste offload threshold (`ChatComposer.tsx`: >30 lines or >10 KB).
const SNIPPET_MIN_LINES: usize = 30;
const SNIPPET_MIN_BYTES: usize = 10 * 1024;

/// A non-image file, folder, or large pasted snippet attached to the composer.
#[derive(Clone, Debug)]
pub(crate) struct AttachedFile {
    pub name: String,
    pub path: String,
    pub sub: String,
    pub badge: String,
    pub is_dir: bool,
}

/// Per-session composer draft preserved across tab switches, keystrokes, and restarts.
#[derive(Clone, Default)]
pub(crate) struct SessionDraft {
    pub text: String,
    pub images: Vec<PastedImage>,
    pub files: Vec<AttachedFile>,
}

fn drafts_store_path() -> Option<std::path::PathBuf> {
    if let Some(p) = std::env::var_os("CODIBY_DRAFTS_FILE") {
        let pb = std::path::PathBuf::from(p);
        return (!pb.as_os_str().is_empty()).then_some(pb);
    }
    let home = std::env::var_os("HOME")?;
    Some(std::path::PathBuf::from(home).join(".codiby").join("native-drafts.json"))
}

pub(crate) fn load_drafts_from_path(path: &std::path::Path) -> std::collections::HashMap<String, SessionDraft> {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return std::collections::HashMap::new();
    };
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(&raw) else {
        return std::collections::HashMap::new();
    };
    let mut out = std::collections::HashMap::new();
    for (k, v) in map {
        if let Some(text) = v.as_str().filter(|s| !s.is_empty()) {
            out.insert(k, SessionDraft { text: text.to_owned(), images: Vec::new(), files: Vec::new() });
        }
    }
    out
}

pub(crate) fn save_drafts_to_path(path: &std::path::Path, drafts: &std::collections::HashMap<String, SessionDraft>) {
    let mut map = serde_json::Map::new();
    for (k, d) in drafts {
        if !d.text.is_empty() && !crate::new_session::is_pending(k) {
            map.insert(k.clone(), Value::String(d.text.clone()));
        }
    }
    let Some(parent) = path.parent() else { return };
    if std::fs::create_dir_all(parent).is_err() {
        return;
    }
    let Ok(body) = serde_json::to_string(&Value::Object(map)) else { return };
    let tmp = path.with_extension("json.tmp");
    if std::fs::write(&tmp, body).is_ok() {
        let _ = std::fs::rename(&tmp, path);
    }
}

/// Loads persisted per-session composer drafts from `~/.codiby/native-drafts.json`.
pub(crate) fn load_persisted_drafts() -> std::collections::HashMap<String, SessionDraft> {
    drafts_store_path().map(|p| load_drafts_from_path(&p)).unwrap_or_default()
}

/// Persists all non-empty per-session draft texts atomically to `~/.codiby/native-drafts.json`.
pub(crate) fn save_persisted_drafts(drafts: &std::collections::HashMap<String, SessionDraft>) {
    if let Some(path) = drafts_store_path() {
        save_drafts_to_path(&path, drafts);
    }
}

pub(crate) fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

pub(crate) fn file_badge(name: &str, sub: &str, path: &str) -> String {
    let clean = name.replace(['[', ']'], "");
    format!("[{clean} · {sub}](codiby-file:<{path}>)")
}

pub(crate) fn snippet_badge(name: &str, lines: usize, path: &str) -> String {
    let clean = name.replace(['[', ']'], "");
    format!("[{clean} · {lines} lines](codiby-snippet:<{path}>)")
}

fn is_image_ext(path: &std::path::Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else { return false };
    matches!(ext.to_ascii_lowercase().as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "tif" | "tiff" | "bmp")
}

fn guess_snippet_ext(text: &str) -> Option<&'static str> {
    let t = text.trim_start();
    if t.starts_with('{') || t.starts_with('[') {
        Some(".json")
    } else if t.starts_with("fn ") || t.starts_with("pub fn ") || t.starts_with("use ") || t.starts_with("impl ") {
        Some(".rs")
    } else if t.starts_with("import ") || t.starts_with("export ") || t.starts_with("interface ") || t.starts_with("const ") {
        Some(".ts")
    } else if t.starts_with("def ") || t.starts_with("class ") || t.starts_with("from ") {
        Some(".py")
    } else if t.starts_with("<!DOCTYPE") || t.starts_with("<html") || t.starts_with("<div") {
        Some(".html")
    } else if t.starts_with("#!/") {
        Some(".sh")
    } else {
        Some(".txt")
    }
}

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
    /// Key under which the current composer's draft is stored in `self.drafts`.
    pub(crate) fn draft_key_for(target: Option<&str>) -> String {
        target.map(str::to_owned).unwrap_or_else(|| "__new__".to_owned())
    }

    /// True when session `sid` has an unsent draft (text, image, or attached file).
    pub(crate) fn session_has_draft(&self, sid: &str, cx: &Context<Self>) -> bool {
        if self.draft_owner == sid {
            return !self.composer.read(cx).value().trim().is_empty()
                || !self.pasted_images.is_empty()
                || !self.attached_files.is_empty();
        }
        self.drafts.get(sid).is_some_and(|d| {
            !d.text.trim().is_empty() || !d.images.is_empty() || !d.files.is_empty()
        })
    }

    /// Saves the active composer's current text into `self.drafts` and flushes
    /// local draft storage on every keystroke.
    pub(crate) fn persist_active_draft(&mut self, cx: &mut Context<Self>) {
        let key = self.draft_owner.clone();
        let text = self.composer.read(cx).value().to_string();
        let prev = self.drafts.get(&key).map(|d| d.text.as_str()).unwrap_or("");
        if text == prev {
            return;
        }
        if text.is_empty() && self.pasted_images.is_empty() && self.attached_files.is_empty() {
            self.drafts.remove(&key);
        } else {
            let entry = self.drafts.entry(key).or_default();
            entry.text = text;
        }
        save_persisted_drafts(&self.drafts);
    }

    /// Transfers an in-memory draft from a pending instant placeholder to its
    /// resolved real session id and flushes it to local storage.
    pub(crate) fn transfer_pending_draft(&mut self, pid: &str, real_id: &str, cx: &mut Context<Self>) {
        let mut changed = false;
        if let Some(d) = self.drafts.remove(pid) {
            self.drafts.insert(real_id.to_owned(), d);
            changed = true;
        }
        if self.draft_owner == pid {
            self.draft_owner = real_id.to_owned();
            let text = self.composer.read(cx).value().to_string();
            if !text.is_empty() {
                self.drafts.entry(real_id.to_owned()).or_default().text = text;
                changed = true;
            }
        }
        if changed {
            save_persisted_drafts(&self.drafts);
        }
    }

    /// Saves the outgoing session's draft and restores the incoming session's
    /// draft whenever `composer_target()` switches (or when the bridge delivers
    /// a persisted `uiState.input` for the active empty composer).
    pub(crate) fn sync_composer_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.composer_target();
        let next_key = Self::draft_key_for(target.as_deref());
        if self.draft_owner != next_key {
            // The dictated text belongs to the outgoing session's composer.
            self.cancel_dictation();
            let old_key = std::mem::replace(&mut self.draft_owner, next_key.clone());
            let old_text = self.composer.read(cx).value().to_string();
            let old_images = std::mem::take(&mut self.pasted_images);
            let old_files = std::mem::take(&mut self.attached_files);
            if old_text.is_empty() && old_images.is_empty() && old_files.is_empty() {
                self.drafts.remove(&old_key);
            } else {
                self.drafts.insert(old_key.clone(), SessionDraft { text: old_text.clone(), images: old_images, files: old_files });
            }
            save_persisted_drafts(&self.drafts);
            if old_key != "__new__" && !crate::new_session::is_pending(&old_key) {
                self.client_for(&old_key).update_ui_state(&old_key, json!({ "input": old_text }));
            }
            let restored = self.drafts.get(&next_key).cloned().unwrap_or_default();
            self.pasted_images = restored.images;
            self.attached_files = restored.files;
            self.composer.update(cx, |s, cx| s.set_value(&restored.text, window, cx));
            self.draft_reload_needed = false;
            self.history = None;
        } else if self.draft_reload_needed {
            self.draft_reload_needed = false;
            if self.composer.read(cx).value().is_empty() {
                if let Some(d) = self.drafts.get(&next_key) {
                    if !d.text.is_empty() {
                        let text = d.text.clone();
                        self.composer.update(cx, |s, cx| s.set_value(&text, window, cx));
                    }
                }
            }
        }
    }

    /// Opens a native multi-file / folder picker and attaches every chosen item.
    pub(crate) fn pick_attachments(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: true,
            multiple: true,
            prompt: Some("Attach files or folders".into()),
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = rx.await {
                let _ = this.update(cx, |this, cx| {
                    this.attach_external_paths(paths, cx);
                });
            }
        })
        .detach();
    }

    /// Attaches dropped, picked, or pasted filesystem paths: images become
    /// `pasted_images`, local files/folders become `codiby-file:` badges, and
    /// files on remote sessions upload via `POST /sessions/:id/resources`.
    pub(crate) fn attach_external_paths(&mut self, paths: Vec<std::path::PathBuf>, cx: &mut Context<Self>) {
        if paths.is_empty() {
            return;
        }
        let target = self.composer_target();
        let is_remote = target
            .as_deref()
            .and_then(|id| self.sessions.iter().find(|s| s.id == id))
            .is_some_and(|s| s.remote_id.is_some());
        let mut to_upload: Vec<(std::path::PathBuf, String)> = Vec::new();
        for path in paths {
            if path.is_dir() {
                if is_remote {
                    eprintln!("codiby: skipping folder upload to remote session: {}", path.display());
                    continue;
                }
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("folder").to_owned();
                let abs = path.to_string_lossy().to_string();
                if !self.attached_files.iter().any(|f| f.path == abs) {
                    let badge = file_badge(&format!("{name}/"), "folder", &abs);
                    self.attached_files.push(AttachedFile { name, path: abs, sub: "folder".into(), badge, is_dir: true });
                }
                continue;
            }
            if is_image_ext(&path) {
                if let Some(p) = PastedImage::from_path(&path) {
                    self.pasted_images.push(p);
                    continue;
                }
            }
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file").to_owned();
            if is_remote {
                to_upload.push((path, name));
            } else {
                let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                let sub = format_bytes(size);
                let abs = path.to_string_lossy().to_string();
                if !self.attached_files.iter().any(|f| f.path == abs) {
                    let badge = file_badge(&name, &sub, &abs);
                    self.attached_files.push(AttachedFile { name, path: abs, sub, badge, is_dir: false });
                }
            }
        }
        if !to_upload.is_empty() {
            if let Some(sid) = target.filter(|id| !crate::new_session::is_pending(id)) {
                let port = self.port_for(&sid);
                let sid_req = sid.clone();
                cx.spawn(async move |this, cx| {
                    let uploaded: Vec<AttachedFile> = cx
                        .background_executor()
                        .spawn(async move {
                            let mut out = Vec::new();
                            for (path, name) in to_upload {
                                let Ok(bytes) = std::fs::read(&path) else { continue };
                                if bytes.len() > MAX_UPLOAD_BYTES {
                                    eprintln!("codiby: file over 100 MB, skipped: {}", path.display());
                                    continue;
                                }
                                let sub = format_bytes(bytes.len() as u64);
                                match crate::api::upload_session_file(port, &sid_req, &name, &bytes) {
                                    Ok((remote_path, out_name)) => {
                                        let badge = file_badge(&out_name, &sub, &remote_path);
                                        out.push(AttachedFile { name: out_name, path: remote_path, sub, badge, is_dir: false });
                                    }
                                    Err(e) => eprintln!("codiby: upload {name}: {e}"),
                                }
                            }
                            out
                        })
                        .await;
                    if !uploaded.is_empty() {
                        let _ = this.update(cx, |this, cx| {
                            if this.composer_target().as_deref() == Some(sid.as_str()) {
                                for f in uploaded {
                                    if !this.attached_files.iter().any(|a| a.path == f.path) {
                                        this.attached_files.push(f);
                                    }
                                }
                            } else {
                                let entry = this.drafts.entry(sid.clone()).or_default();
                                for f in uploaded {
                                    if !entry.files.iter().any(|a| a.path == f.path) {
                                        entry.files.push(f);
                                    }
                                }
                            }
                            cx.notify();
                        });
                    }
                })
                .detach();
            }
        }
        cx.notify();
    }

    /// ⌘V in the composer: images, copied files/folders, and very large text
    /// blocks (>30 lines or >10 KB, offloaded as `codiby-snippet:`) are handled
    /// here; returns false for normal text so the textarea pastes as usual.
    pub(crate) fn paste_images(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(item) = cx.read_from_clipboard() else { return false };
        let mut found = false;
        let mut ext_paths: Vec<std::path::PathBuf> = Vec::new();
        let mut large_text: Option<String> = None;
        for entry in &item.entries {
            match entry {
                ClipboardEntry::Image(img) => {
                    found = true;
                    if let Some(p) = PastedImage::from_bytes(img.format, img.bytes.clone()) {
                        self.pasted_images.push(p);
                    }
                }
                ClipboardEntry::ExternalPaths(paths) => {
                    for p in paths.paths() {
                        ext_paths.push(p.clone());
                    }
                }
                ClipboardEntry::String(s) => {
                    let t = s.text();
                    let line_count = t.lines().count();
                    if line_count > SNIPPET_MIN_LINES || t.len() > SNIPPET_MIN_BYTES {
                        large_text = Some(t.to_owned());
                    }
                }
            }
        }
        if !ext_paths.is_empty() {
            found = true;
            self.attach_external_paths(ext_paths, cx);
        }
        if !found {
            if let Some(text) = large_text {
                if let Some(sid) = self.composer_target().filter(|id| !crate::new_session::is_pending(id)) {
                    let port = self.port_for(&sid);
                    let lines = text.lines().count();
                    let ext = guess_snippet_ext(&text);
                    let sid_req = sid.clone();
                    cx.spawn(async move |this, cx| {
                        let res = cx
                            .background_executor()
                            .spawn(async move { crate::api::save_snippet(port, &sid_req, &text, ext) })
                            .await;
                        if let Ok((path, name)) = res {
                            let badge = snippet_badge(&name, lines, &path);
                            let sub = format!("{lines} lines");
                            let file = AttachedFile { name, path, sub, badge, is_dir: false };
                            let _ = this.update(cx, |this, cx| {
                                if this.composer_target().as_deref() == Some(sid.as_str()) {
                                    this.attached_files.push(file);
                                } else {
                                    this.drafts.entry(sid).or_default().files.push(file);
                                }
                                cx.notify();
                            });
                        }
                    })
                    .detach();
                    return true;
                }
            }
        }
        if found {
            cx.notify();
        }
        found
    }

    fn render_attached_files(&self, cx: &mut Context<Self>) -> impl IntoElement {
        div().pt(px(10.)).px(px(14.)).flex().flex_wrap().gap(px(6.)).children(self.attached_files.iter().enumerate().map(|(i, f)| {
            let glyph = if f.is_dir { IconName::Folder } else { IconName::File };
            div()
                .id(("attached-file", i))
                .h(px(26.))
                .px(px(8.))
                .rounded(px(8.))
                .border_1()
                .border_color(theme::border_light())
                .bg(theme::surface_light())
                .flex()
                .items_center()
                .gap(px(6.))
                .max_w(px(260.))
                .child(icon(glyph, 12., theme::zinc_400()))
                .child(div().truncate().text_size(px(11.5)).font_weight(FontWeight::MEDIUM).text_color(theme::zinc_200()).child(f.name.clone()))
                .child(div().flex_none().text_size(px(10.5)).text_color(theme::zinc_500()).child(f.sub.clone()))
                .child(
                    div()
                        .id(("attached-file-remove", i))
                        .size(px(16.))
                        .flex_none()
                        .rounded_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .hover(|s| s.bg(theme::surface_lighter()))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if i < this.attached_files.len() {
                                this.attached_files.remove(i);
                            }
                            cx.notify();
                        }))
                        .child(icon(IconName::Close, 10., theme::zinc_400())),
                )
        }))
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
        let effort_raw = self.current_effort();
        let effort_bars = crate::menus::effort_bars_level(effort_raw.as_deref());
        let effort = effort_raw
            .map(|e| crate::menus::EFFORTS.iter().find(|(id, _)| *id == e).map(|(_, l)| l.to_string()).unwrap_or_else(|| capitalize(&e)))
            .unwrap_or_else(|| "Effort".into());
        let mode = self.current_mode();
        let (mode_label, danger) = match mode.as_str() {
            "acceptEdits" => ("Accept Edits", false),
            "plan" => ("Plan", false),
            "default" => ("Default", false),
            _ => ("Bypass All", true),
        };
        let raw_val = self.composer.read(cx).value().to_string();
        let is_term_mode = crate::composer_extras::terminal_mode_cmd(&raw_val).is_some();
        let send_active = streaming
            || !self.pasted_images.is_empty()
            || !self.attached_files.is_empty()
            || !raw_val.trim().is_empty();
        let picker = self.render_composer_picker(cx);
        let mention_chips = self.render_mention_chips(cx);
        let fence_preview = self.render_code_fence_preview(cx);
        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_col()
            .children(picker)
            .child(
        div()
            .id("composer-frame")
            .w_full()
            .min_w_0()
            .rounded(px(18.))
            .bg(theme::composer_frame())
            .border_1()
            .border_color(if is_term_mode { Hsla::from(theme::emerald_500()) } else { gpui_kit::transparent_black() })
            .drag_over::<ExternalPaths>(|s, _, _, _| s.border_color(theme::rgb(0x7c5cff)))
            .drag_over::<crate::composer_extras::FileDragRef>(|s, _, _, _| s.border_color(theme::amber_400()))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.attach_external_paths(paths.paths().to_vec(), cx);
            }))
            .on_drop(cx.listener(|this, drag: &crate::composer_extras::FileDragRef, window, cx| {
                this.insert_file_mention(&drag.rel_path, window, cx);
            }))
            .shadow(vec![
                BoxShadow { color: hsla(0., 0., 1., 0.12), offset: point(px(0.), px(1.)), blur_radius: px(0.), spread_radius: px(0.), inset: true },
                BoxShadow { color: hsla(0., 0., 0., 0.28), offset: point(px(0.), px(8.)), blur_radius: px(22.), spread_radius: px(0.), inset: false },
                BoxShadow { color: hsla(0., 0., 1., 0.06), offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(1.), inset: false },
            ])
            .when(is_term_mode, |d| {
                d.child(
                    div()
                        .pt(px(8.))
                        .px(px(14.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_size(px(11.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(theme::emerald_400())
                        .child(icon(IconName::SquareTerminal, 12., theme::emerald_400()))
                        .child("Inline terminal command — Enter runs in session shell"),
                )
            })
            .when(!self.pasted_images.is_empty(), |d| d.child(self.render_pasted_images(cx)))
            .when(!self.attached_files.is_empty(), |d| d.child(self.render_attached_files(cx)))
            .children(mention_chips)
            .children(fence_preview)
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
                    // Escape closes active composer picker first, then drops waiting quotes / arms interrupt.
                    .capture_action(cx.listener(|this, _: &gpui_kit::component::input::Escape, window, cx| {
                        if this.composer_picker_dismiss(cx) || this.composer_escape(window, cx) {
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
                                    .id("composer-attach")
                                    .size(px(28.))
                                    .flex_none()
                                    .rounded_full()
                                    .border_1()
                                    .border_color(theme::border_light())
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .hover(|s| s.bg(theme::surface_lighter()))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.pick_attachments(cx);
                                    }))
                                    .child(icon(IconName::Plus, 14., theme::zinc_400())),
                            )
                            .when(in_session, |d| {
                                let is_empty = target.as_deref().is_some_and(|id| self.is_session_empty(id));
                                let switching = target.as_deref().is_some()
                                    && self.launch.switching_provider.as_deref() == target.as_deref();
                                let provider = self.composer_provider();
                                let label = crate::new_session::provider_label(&provider);
                                let dot = crate::new_session::provider_color(&provider);
                                let open = !switching && self.open_menu == Some(Menu::Provider);
                                let provider_chip: AnyElement = div()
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
                                            .text_color(if switching { theme::zinc_500() } else { theme::zinc_300() })
                                            .when(open, |d| d.bg(theme::surface_lighter()))
                                            .when(!switching, |d| {
                                                d.hover(|s| s.bg(theme::surface_lighter())).cursor_pointer().on_click(cx.listener(
                                                    |this, _, _, cx| {
                                                        this.toggle_menu(Menu::Provider);
                                                        cx.notify();
                                                    },
                                                ))
                                            })
                                            .when(switching, |d| d.opacity(0.65))
                                            .child(div().size(px(10.)).flex_none().rounded(px(3.)).bg(dot))
                                            .child(if switching { "Switching…" } else { label })
                                            .child(icon(IconName::ChevronDown, 12., theme::zinc_500())),
                                    )
                                    .when(open, |d| d.child(self.render_menu(Menu::Provider, Anchor::BottomLeft, cx)))
                                    .into_any_element();
                                let cwd_label = session
                                    .map(|s| s.cwd.as_str())
                                    .filter(|c| !c.is_empty())
                                    .map(crate::format::short_cwd);
                                d.child(provider_chip).when(is_empty, |d| {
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
                            .child({
                                let open = self.open_menu == Some(Menu::Effort);
                                div()
                                    .relative()
                                    .child(
                                        div()
                                            .id("sel-effort")
                                            .h(px(28.))
                                            .flex_none()
                                            .pl(px(10.))
                                            .pr(px(8.))
                                            .rounded(px(9.))
                                            .flex()
                                            .items_center()
                                            .gap(px(6.))
                                            .whitespace_nowrap()
                                            .text_size(px(12.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme::zinc_400())
                                            .when(open, |d| d.bg(theme::surface_lighter()))
                                            .hover(|s| s.bg(theme::surface_lighter()))
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.toggle_menu(Menu::Effort);
                                                cx.notify();
                                            }))
                                            .when(effort_bars > 0, |d| d.child(crate::menus::render_effort_bars(effort_bars)))
                                            .child(effort)
                                            .child(icon(IconName::ChevronDown, 12., theme::zinc_500())),
                                    )
                                    .when(open, |d| d.child(self.render_menu(Menu::Effort, Anchor::BottomLeft, cx)))
                            })
                            .child(self.select_chip(Menu::Mode, mode_label.into(), danger, cx)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(icon(IconName::Mic, 15., theme::zinc_500()))
                            .child(self.render_dictation_button("dictate".into(), None, cx))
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
            ),
            )
    }

    /// Full-fidelity composer rendered for an unfocused card in split view so
    /// the composer never disappears or collapses when switching between split
    /// agents. Clicking any area focuses that session and activates its input
    /// or opens the clicked chip menu directly.
    pub(crate) fn render_composer_inactive(&self, sid: &str, in_session: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let session = self.sessions.iter().find(|s| s.id == sid);
        let streaming = self.chats.get(sid).is_some_and(|c| c.streaming);
        let provider = session
            .map(|s| s.provider.as_str())
            .filter(|p| !p.is_empty())
            .unwrap_or("claude");
        let model_raw = session.and_then(|s| s.model.clone()).filter(|m| !m.is_empty());
        let model_label = match model_raw {
            Some(m) => self.model_label(&m),
            None => {
                let id = self
                    .host_default_model(provider)
                    .or_else(|| session.and_then(|s| s.provider_default_model.clone()));
                match id {
                    Some(id) => format!("Default ({})", self.model_label(&id)),
                    None => "Default".into(),
                }
            }
        };
        let effort_raw = session.and_then(|s| s.effort.clone()).filter(|e| !e.is_empty());
        let effort_bars = crate::menus::effort_bars_level(effort_raw.as_deref());
        let effort = effort_raw
            .map(|e| crate::menus::EFFORTS.iter().find(|(id, _)| *id == e).map(|(_, l)| l.to_string()).unwrap_or_else(|| capitalize(&e)))
            .unwrap_or_else(|| "Effort".into());
        let mode = session
            .map(|s| s.permission_mode.as_str())
            .filter(|m| !m.is_empty())
            .unwrap_or("bypassPermissions");
        let (mode_label, danger) = match mode {
            "acceptEdits" => ("Accept Edits", false),
            "plan" => ("Plan", false),
            "default" => ("Default", false),
            _ => ("Bypass All", true),
        };
        let draft = self.drafts.get(sid);
        let draft_text = draft.map(|d| d.text.as_str()).unwrap_or("");
        let has_images = draft.is_some_and(|d| !d.images.is_empty());
        let has_files = draft.is_some_and(|d| !d.files.is_empty());
        let has_text = !draft_text.trim().is_empty();
        let is_term_mode = crate::composer_extras::terminal_mode_cmd(draft_text).is_some();
        let send_active = streaming || has_images || has_files || has_text;
        let is_empty = self.is_session_empty(sid);

        let focus_click = |sid: String, open_menu: Option<Menu>, focus_input: bool| {
            cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.select_session(sid.clone(), cx);
                if let Some(m) = open_menu {
                    this.open_menu = Some(m);
                    cx.notify();
                } else if focus_input {
                    this.composer.update(cx, |s, cx| s.focus(window, cx));
                }
            })
        };

        let make_chip = |id_suffix: &str, label: String, danger: bool, menu: Menu| {
            let sid_c = sid.to_owned();
            div()
                .id(SharedString::from(format!("ic-chip-{sid}-{id_suffix}")))
                .h(px(28.))
                .flex_none()
                .pl(px(10.))
                .pr(px(8.))
                .rounded(px(9.))
                .flex()
                .items_center()
                .gap(px(6.))
                .whitespace_nowrap()
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if danger { theme::rose_300() } else { theme::zinc_400() })
                .when(danger, |d| d.bg(theme::red_500_10()))
                .hover(|s| s.bg(theme::surface_lighter()))
                .cursor_pointer()
                .on_click(focus_click(sid_c, Some(menu), false))
                .child(label)
                .child(icon(IconName::ChevronDown, 12., if danger { theme::rose_300() } else { theme::zinc_500() }))
        };

        let sid_text = sid.to_owned();
        let sid_attach = sid.to_owned();
        let sid_send = sid.to_owned();
        let sid_prov = sid.to_owned();
        let sid_folder = sid.to_owned();
        let sid_effort = sid.to_owned();

        let provider_label = crate::new_session::provider_label(provider);
        let provider_dot = crate::new_session::provider_color(provider);
        let cwd_label = session
            .map(|s| s.cwd.as_str())
            .filter(|c| !c.is_empty())
            .map(crate::format::short_cwd);

        let text_display: String = if has_text {
            draft_text.to_owned()
        } else {
            "Send a message…".to_owned()
        };

        div()
            .id(SharedString::from(format!("ic-frame-{sid}")))
            .w_full()
            .min_w_0()
            .rounded(px(18.))
            .bg(theme::composer_frame())
            .border_1()
            .border_color(if is_term_mode { Hsla::from(theme::emerald_500()) } else { gpui_kit::transparent_black() })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .shadow(vec![
                BoxShadow { color: hsla(0., 0., 1., 0.12), offset: point(px(0.), px(1.)), blur_radius: px(0.), spread_radius: px(0.), inset: true },
                BoxShadow { color: hsla(0., 0., 0., 0.28), offset: point(px(0.), px(8.)), blur_radius: px(22.), spread_radius: px(0.), inset: false },
                BoxShadow { color: hsla(0., 0., 1., 0.06), offset: point(px(0.), px(0.)), blur_radius: px(0.), spread_radius: px(1.), inset: false },
            ])
            .child(
                div()
                    .id(SharedString::from(format!("ic-input-{sid}")))
                    .w_full()
                    .pt(px(14.))
                    .px(px(16.))
                    .cursor_text()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.select_session(sid_text.clone(), cx);
                            this.composer.update(cx, |s, cx| s.focus(window, cx));
                        }),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .min_h(px(36.))
                            .max_h(px(120.))
                            .px(px(10.))
                            .py(px(8.))
                            .overflow_hidden()
                            .text_size(px(14.))
                            .line_height(px(20.))
                            .text_color(if has_text { Hsla::from(theme::zinc_200()) } else { cx.theme().muted_foreground })
                            .child(text_display),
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
                                    .id(SharedString::from(format!("ic-attach-{sid}")))
                                    .size(px(28.))
                                    .flex_none()
                                    .rounded_full()
                                    .border_1()
                                    .border_color(theme::border_light())
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .hover(|s| s.bg(theme::surface_lighter()))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        this.select_session(sid_attach.clone(), cx);
                                        this.pick_attachments(cx);
                                    }))
                                    .child(icon(IconName::Plus, 14., theme::zinc_400())),
                            )
                            .when(in_session, |d| {
                                d.child(
                                    div()
                                        .id(SharedString::from(format!("ic-prov-{sid}")))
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
                                        .hover(|s| s.bg(theme::surface_lighter()))
                                        .cursor_pointer()
                                        .on_click(focus_click(sid_prov, Some(Menu::Provider), false))
                                        .child(div().size(px(10.)).flex_none().rounded(px(3.)).bg(provider_dot))
                                        .child(provider_label)
                                        .child(icon(IconName::ChevronDown, 12., theme::zinc_500())),
                                )
                                .when(is_empty, |d| {
                                    d.child(
                                        div()
                                            .id(SharedString::from(format!("ic-folder-{sid}")))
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
                                            .hover(|s| s.bg(theme::surface_lighter()))
                                            .cursor_pointer()
                                            .on_click(focus_click(sid_folder, Some(Menu::Folder), false))
                                            .child(icon(IconName::FolderClosed, 12., theme::zinc_500()))
                                            .child(cwd_label.unwrap_or_else(|| "Folder".into()))
                                            .child(icon(IconName::ChevronDown, 12., theme::zinc_500())),
                                    )
                                })
                            })
                            .child(make_chip("model", model_label, false, Menu::Model))
                            .child(
                                div()
                                    .id(SharedString::from(format!("ic-effort-{sid}")))
                                    .h(px(28.))
                                    .flex_none()
                                    .pl(px(10.))
                                    .pr(px(8.))
                                    .rounded(px(9.))
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .whitespace_nowrap()
                                    .text_size(px(12.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(theme::zinc_400())
                                    .hover(|s| s.bg(theme::surface_lighter()))
                                    .cursor_pointer()
                                    .on_click(focus_click(sid_effort, Some(Menu::Effort), false))
                                    .when(effort_bars > 0, |d| d.child(crate::menus::render_effort_bars(effort_bars)))
                                    .child(effort)
                                    .child(icon(IconName::ChevronDown, 12., theme::zinc_500())),
                            )
                            .child(make_chip("mode", mode_label.into(), danger, Menu::Mode)),
                    )
                    .child(
                        div()
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(icon(IconName::Mic, 15., theme::zinc_500()))
                            .child(self.render_dictation_button(format!("ic-dictate-{sid}").into(), Some(sid.to_string()), cx))
                            .child(
                                div()
                                    .id(SharedString::from(format!("ic-send-{sid}")))
                                    .size(px(30.))
                                    .flex_none()
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .bg(if send_active { theme::rgb(0x6d4ee0) } else { theme::surface_light() })
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        cx.stop_propagation();
                                        if streaming {
                                            this.client_for(&sid_send).interrupt(&sid_send);
                                        } else {
                                            this.select_session(sid_send.clone(), cx);
                                            this.composer.update(cx, |s, cx| s.focus(window, cx));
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

    #[::core::prelude::v1::test]
    fn drafts_persist_and_reload_skipping_pending_and_empty() {
        let dir = std::env::temp_dir().join(format!("codiby-drafts-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("native-drafts.json");

        let mut map = std::collections::HashMap::new();
        map.insert("sess-1".into(), super::SessionDraft { text: "hola mundo".into(), images: vec![], files: vec![] });
        map.insert("sess-empty".into(), super::SessionDraft { text: String::new(), images: vec![], files: vec![] });
        map.insert("pending:instant:123".into(), super::SessionDraft { text: "temp".into(), images: vec![], files: vec![] });
        super::save_drafts_to_path(&path, &map);

        let loaded = super::load_drafts_from_path(&path);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded["sess-1"].text, "hola mundo");

        // Clearing a draft removes it from disk too.
        map.remove("sess-1");
        super::save_drafts_to_path(&path, &map);
        let loaded_after = super::load_drafts_from_path(&path);
        assert!(loaded_after.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
