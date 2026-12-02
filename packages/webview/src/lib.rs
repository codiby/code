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
//! Everything is main-thread (UI-thread) only, like the views it wraps.

use serde::{Deserialize, Serialize};

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::{InputRoute, WebView};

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

pub(crate) const INJECT_JS: &str = include_str!("inject.js");
