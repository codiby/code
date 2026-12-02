# codiby-webview

The system webview embedded in a host window, with the control surface the
browser tools need. Today `packages/desktop/cdp.ts` drives Electron through
CDP. This crate gets the same control from WKWebView, without shipping
Chromium.

| Capability | macOS (WKWebView) |
| --- | --- |
| Evaluate JS (`Runtime.evaluate`) | `callAsyncJavaScript`. Errors keep their message |
| Console (`Runtime.consoleAPICalled`) | Script injected at document start + `WKScriptMessageHandler` |
| Dialogs (`Page.javascriptDialog*`) | `WKUIDelegate`. Dialogs stay pending until `handle_dialog` |
| Click / type (`Input.dispatch*`) | Native `NSEvent`s sent to the view, so the page sees `isTrusted = true` |
| A11y tree (`Accessibility.getFullAXTree`) | ARIA snapshot computed in the page, with `[ref=eN]` handles |
| Network (`Network.*`) | `_WKResourceLoadDelegate` (WebKit SPI) for network loads, merged with Resource Timing for HTTP-cache hits |
| Screenshot | `takeSnapshot` → PNG |

## Known gaps

- **HTTP-cache hits** come from Resource Timing, which WebKit fills with the
  URL and type only. They are reported with `from_cache: true` and no status
  or MIME type.
- **SPI dependence**: `_WKResourceLoadDelegate` is a private WebKit API. That
  is fine outside the App Store, but a future macOS could change it.
  `network_supported` tells whether it is present.
- **Windows / Linux**: the backends are not written yet. On Windows,
  WebView2 exposes CDP directly.

## Spike

`packages/native` runs every capability against `tests/fixture`:

```sh
cd packages/native
CODIBY_WEBVIEW_SPIKE=1 cargo run --features snapshot
```

Last run: 8/8 checks pass with a cold cache, after a 304 revalidation and
with a warm cache. Measured footprint for the fixture page, WebKit helpers
only:

| Helper | Footprint |
| --- | --- |
| GPU | 122 MB |
| WebContent | 44 MB |
| Networking | 7 MB |
