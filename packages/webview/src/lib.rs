//! `codiby-webview`: the system webview, embedded in a host window, with the
//! control surface Codiby's browser tools need (`packages/desktop/cdp.ts`
//! today drives Electron through CDP).
//!
//! | CDP domain the Electron browser uses | Here (macOS)                                   |
//! | ------------------------------------ | ---------------------------------------------- |
//! | `Runtime.evaluate` / `callFunctionOn`| `callAsyncJavaScript`                          |
//! | `Runtime.consoleAPICalled`           | injected script + `WKScriptMessageHandler`     |
//! | `Page.javascriptDialog*`             | `WKUIDelegate`                                 |
//! | `Input.dispatch*Event`               | native `NSEvent`s sent to the view (trusted)   |
//! | `Accessibility.getFullAXTree`        | ARIA snapshot computed in the page, with refs  |
//! | `Network.*`                          | `_WKResourceLoadDelegate` (WebKit SPI)         |
//!
//! On Windows the same API sits on WebView2 and its own CDP endpoint
//! (`CallDevToolsProtocolMethod`): `Runtime.evaluate`, `Input.dispatch*`,
//! `Runtime.consoleAPICalled` and `Network.*` are the real thing there; the
//! ARIA snapshot still comes from the injected script, so both platforms
//! produce the same tree.
//!
//! A live view can move to another parent view or window with
//! `WebView::reparent` (`removeFromSuperview` / `addSubview:` of the same
//! `WKWebView` on macOS, `put_ParentWindow` on WebView2): the page keeps its
//! state, history, cookies, buffers and any open dialog.
//!
//! Everything is main-thread (UI-thread) only, like the views it wraps.

use serde::{Deserialize, Serialize};

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::{InputRoute, WebView, focus_host};

mod cdp;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
pub use windows::{InputRoute, WebView};

/// A rectangle in the parent view, in points, origin at the top-left.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ConsoleMessage {
    pub level: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    /// Milliseconds since the epoch.
    #[serde(default)]
    pub ts: f64,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct NetworkRequest {
    pub id: u64,
    pub method: String,
    pub url: String,
    pub resource_type: String,
    pub status: Option<i64>,
    pub mime_type: Option<String>,
    pub error: Option<String>,
    pub from_cache: bool,
    pub finished: bool,
    /// Milliseconds since the epoch: request sent / finished.
    pub ts: f64,
    pub end_ts: Option<f64>,
    /// Approximate response body size in bytes (from `expectedContentLength` / `Content-Length`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_length: Option<i64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub request_headers: Vec<(String, String)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub response_headers: Vec<(String, String)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_body: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_body: Option<String>,
    /// Matched to a Resource Timing entry (internal bookkeeping).
    #[serde(skip)]
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    pub(crate) timing_seen: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum DialogKind {
    Alert,
    Confirm,
    Prompt,
}

#[derive(Clone, Debug, Serialize)]
pub struct Dialog {
    pub kind: DialogKind,
    pub message: String,
    pub default_text: Option<String>,
}

#[derive(Debug)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

/// Keys `press_key` understands, named as in Playwright / CDP.
pub const KEYS: &[&str] = &[
    "Enter", "Tab", "Backspace", "Delete", "Escape", "ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown", "Home", "End",
    "PageUp", "PageDown", "Space",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MouseButton {
    #[default]
    Left,
    Right,
    Middle,
}

/// Modifier keys for `press_key_with`, parsed from `Control+Shift+a` style names.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub control: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
}

/// Splits `Control+Shift+a` into modifiers and the key (`a`). `+` alone is a key.
pub fn parse_key_combo(combo: &str) -> (Modifiers, String) {
    let mut m = Modifiers::default();
    let parts: Vec<&str> = if combo == "+" { vec!["+"] } else { combo.split('+').collect() };
    let (key, mods) = parts.split_last().map(|(k, rest)| (k.to_string(), rest.to_vec())).unwrap_or_default();
    for p in mods {
        match p.to_ascii_lowercase().as_str() {
            "control" | "ctrl" => m.control = true,
            "alt" | "option" => m.alt = true,
            "shift" => m.shift = true,
            "meta" | "cmd" | "command" | "controlormeta" => m.meta = true,
            _ => {}
        }
    }
    (m, key)
}

pub(crate) fn now_ms() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64() * 1000.).unwrap_or(0.)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_combos() {
        let (m, k) = parse_key_combo("Control+Shift+a");
        assert!(m.control && m.shift && !m.meta && !m.alt);
        assert_eq!(k, "a");
        assert_eq!(parse_key_combo("Enter").1, "Enter");
        assert_eq!(parse_key_combo("+").1, "+");
        assert!(parse_key_combo("Meta+Enter").0.meta);
    }
}

pub(crate) const INJECT_JS: &str = include_str!("inject.js");
