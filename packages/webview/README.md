# codiby-webview

The system webview embedded in a host window, with the control surface the
browser tools need. Today `packages/desktop/cdp.ts` drives Electron through
CDP. This crate gets the same control from WKWebView, without shipping
Chromium.

| Capability | macOS (WKWebView) | Windows (WebView2) — compile-checked only |
| --- | --- | --- |
| Evaluate JS (`Runtime.evaluate`) | `callAsyncJavaScript`. Errors keep their message | CDP `Runtime.evaluate` with `awaitPromise` + `returnByValue`, same wrapping as macOS |
| Console (`Runtime.consoleAPICalled`) | Script injected at document start + `WKScriptMessageHandler` | CDP `Runtime.consoleAPICalled` + `Runtime.exceptionThrown` |
| Dialogs (`Page.javascriptDialog*`) | `WKUIDelegate`. Dialogs stay pending until `handle_dialog` | `ScriptDialogOpening` with a deferral, completed by `handle_dialog` |
| Click / type (`Input.dispatch*`) | Native `NSEvent`s sent to the view, so the page sees `isTrusted = true` | CDP `Input.dispatchMouseEvent` / `dispatchKeyEvent` (trusted); non-ASCII text via `Input.insertText` |
| A11y tree (`Accessibility.getFullAXTree`) | ARIA snapshot computed in the page, with `[ref=eN]` handles | Same injected script (`AddScriptToExecuteOnDocumentCreated`), so the same tree |
| Network (`Network.*`) | `_WKResourceLoadDelegate` (WebKit SPI) for network loads, merged with Resource Timing for HTTP-cache hits | CDP `Network.requestWillBeSent` / `requestServedFromCache` / `responseReceived` / `loadingFinished` / `loadingFailed` |
| Screenshot | `takeSnapshot` → PNG | `CapturePreview` → PNG |

The Windows column has been built with `cargo check --target
x86_64-pc-windows-msvc` and its pure parts (CDP command building, event
parsing, network merge) are unit-tested on macOS, but **it has never run on
Windows**. Treat it as untested until the spike passes there.

## Windows specifics

- **Parent handle**: `WebView::new(parent, frame)` takes the parent `HWND`
  as `NonNull<c_void>`. `frame` is in points and is scaled by the parent's
  DPI (`GetDpiForWindow`), since WebView2 bounds are pixels.
- **Async startup**: WebView2 creates its environment and controller
  asynchronously, through the UI thread's message loop. `new` returns at
  once and queues calls until the controller is ready (getters return
  `None` / `false` meanwhile). `ready()` resolves when it is up or with the
  reason it failed; `create_async` is `new` + `ready`. Both exist on macOS
  too and resolve immediately there. Never block the UI thread waiting on
  them.
- **Threading**: `new` initialises COM as STA on the calling thread; an MTA
  thread is rejected.
- **Profile**: `%CODIBY_WEBVIEW2_DATA_DIR%`, else
  `%LOCALAPPDATA%\Codiby\WebView2`.
- **Input is asynchronous**: `click_at`, `type_text` and `press_key` start
  the CDP calls and return; protocol errors are not surfaced there.
  `click(ref)` awaits them. `input_route` exists for API parity; both
  routes use CDP.
- **Dialogs**: `beforeunload` is reported as `DialogKind::Confirm`.
- **Runtime**: needs the WebView2 Runtime (preinstalled on Windows 11).
  `webview2-com-sys` ships `WebView2Loader.dll` and links against it; the
  DLL must sit next to the executable when it is packaged.

## Known gaps

- **HTTP-cache hits** come from Resource Timing, which WebKit fills with the
  URL and type only. They are reported with `from_cache: true` and no status
  or MIME type.
- **SPI dependence**: `_WKResourceLoadDelegate` is a private WebKit API. That
  is fine outside the App Store, but a future macOS could change it.
  `network_supported` tells whether it is present.
- **Linux**: the backend is not written yet.
- **Windows** is compile-checked only (see above).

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
