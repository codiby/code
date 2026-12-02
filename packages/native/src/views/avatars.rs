//! Remote pictures (Slack photos). `ureq` is built without TLS, so they come
//! down through the system `curl` on a background thread and are kept decoded
//! in memory for the session.

use std::collections::HashMap;
use std::sync::Arc;

use gpui_kit::*;

use crate::app::CodibyApp;

#[derive(Default)]
pub(crate) struct Avatars {
    /// `None` while loading or after a failure (the initials stay).
    cache: HashMap<String, Option<Arc<Image>>>,
}

impl CodibyApp {
    /// The picture at `url` if it has arrived; starts the download otherwise.
    pub(crate) fn avatar(&self, url: &str) -> Option<Arc<Image>> {
        self.avatars.cache.get(url).cloned().flatten()
    }

    /// Queues downloads for `urls` not seen yet.
    pub(crate) fn want_avatars(&mut self, urls: impl IntoIterator<Item = String>, cx: &mut Context<Self>) {
        for url in urls {
            if url.is_empty() || self.avatars.cache.contains_key(&url) {
                continue;
            }
            self.avatars.cache.insert(url.clone(), None);
            cx.spawn(async move |this, cx| {
                let u = url.clone();
                let img = cx.background_executor().spawn(async move { fetch(&u) }).await;
                if let Some(img) = img {
                    let _ = this.update(cx, |this, cx| {
                        this.avatars.cache.insert(url, Some(img));
                        cx.notify();
                    });
                }
            })
            .detach();
        }
    }
}

fn fetch(url: &str) -> Option<Arc<Image>> {
    let out = std::process::Command::new("curl").args(["-sfL", "--max-time", "15", url]).output().ok()?;
    if !out.status.success() || out.stdout.is_empty() {
        return None;
    }
    let b = &out.stdout;
    let format = if b.starts_with(&[0x89, b'P', b'N', b'G']) {
        ImageFormat::Png
    } else if b.starts_with(&[0xff, 0xd8]) {
        ImageFormat::Jpeg
    } else if b.starts_with(b"GIF") {
        ImageFormat::Gif
    } else if b.len() > 12 && &b[8..12] == b"WEBP" {
        ImageFormat::Webp
    } else {
        return None;
    };
    Some(Arc::new(Image::from_bytes(format, out.stdout)))
}
