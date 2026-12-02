//! `CODIBY_WEBVIEW_SPIKE=1`: embeds a `codiby-webview` in the main window and
//! checks, against `packages/webview/tests/fixture`, the four things the
//! Electron browser gets from CDP and WKWebView does not hand out: native
//! (trusted) input, an accessibility snapshot, network events and dialogs.
//! Prints PASS/FAIL per check and writes the page to a PNG.

use std::process::{Child, Command};
use std::rc::Rc;
use std::time::Duration;

use codiby_webview::{DialogKind, InputRoute, Rect, WebView};
use gpui_kit::*;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

const PORT: u16 = 8765;

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
    }
}

fn report(ok: bool, name: &str, detail: impl std::fmt::Display) -> bool {
    eprintln!("spike: {} {name} — {detail}", if ok { "PASS" } else { "FAIL" });
    ok
}

fn find_ref(snapshot: &str, needle: &str) -> Option<String> {
    let line = snapshot.lines().find(|l| l.contains(needle))?;
    let start = line.find("[ref=")? + 5;
    Some(line[start..].split(']').next()?.to_owned())
}

pub fn run(window: AnyWindowHandle, cx: &mut App) {
    let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/../webview/tests/fixture");
    let server = Command::new("python3")
        .args(["-m", "http.server", &PORT.to_string(), "--bind", "127.0.0.1", "--directory", fixture])
        .stdout(std::process::Stdio::null())
        .stderr(std::fs::File::create("/tmp/spike-http.log").map(std::process::Stdio::from).unwrap_or(std::process::Stdio::null()))
        .spawn()
        .map(Server)
        .expect("start fixture server");
    let route = std::env::var("CODIBY_WEBVIEW_ROUTE").unwrap_or_default();

    cx.spawn(async move |cx| {
        let _server = server;
        let executor = cx.background_executor().clone();
        let timer = |ms| executor.timer(Duration::from_millis(ms));
        timer(800).await;

        // Embed: the web view sits over the workspace panel, under its header.
        let wv = cx
            .update_window(window, |_, window, _| {
                let handle = window.window_handle().expect("window handle");
                let RawWindowHandle::AppKit(h) = handle.as_raw() else { panic!("not AppKit") };
                let frame = Rect { x: 211., y: 71., width: 1220., height: 806. };
                let mut wv = unsafe { WebView::new(h.ns_view, frame) }.expect("create web view");
                if route == "window" {
                    wv.input_route = InputRoute::Window;
                }
                Rc::new(wv)
            })
            .expect("window");
        report(true, "embed", format!("WKWebView inside the GPUI window; network SPI available: {}", wv.network_supported));

        let warmup: u64 = std::env::var("CODIBY_WEBVIEW_WARMUP").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
        timer(warmup).await;
        wv.navigate(&format!("http://127.0.0.1:{PORT}/index.html")).unwrap();
        for _ in 0..50 {
            timer(100).await;
            if wv.evaluate("return location.protocol === 'http:' && document.readyState === 'complete' && !!window.__cb").await.ok() == Some(serde_json::Value::Bool(true)) {
                break;
            }
        }
        let mut passed = 0;
        let mut total = 0;
        let mut check = |ok: bool| {
            total += 1;
            if ok {
                passed += 1;
            }
        };

        // 1. Accessibility snapshot.
        let snap = wv.snapshot().await.unwrap_or_else(|e| format!("error: {e}"));
        eprintln!("spike: snapshot ↓\n{snap}");
        let click_ref = find_ref(&snap, "button \"Click me\"");
        let input_ref = find_ref(&snap, "textbox \"Name\"");
        let fetch_ref = find_ref(&snap, "button \"Load data\"");
        let ask_ref = find_ref(&snap, "button \"Ask\"");
        check(report(
            click_ref.is_some() && input_ref.is_some() && snap.contains("heading \"Webview spike\" [level=1]") && snap.contains("link \"Example link\""),
            "a11y snapshot",
            "roles, names, heading level, link and refs",
        ));

        // 2. Native click, trusted.
        if let Some(r) = &click_ref {
            let res = wv.click(r).await;
            timer(300).await;
            let out = wv.evaluate("return out1.textContent").await.unwrap_or_default();
            check(report(out == "clicked trusted=true", "native click", format!("{res:?} → {out}")));
        }

        // 3. Native typing, trusted.
        if let Some(r) = &input_ref {
            let _ = wv.click(r).await;
            timer(200).await;
            let _ = wv.type_text("Jovanny ñá");
            let _ = wv.press_key("Backspace");
            timer(300).await;
            let v = wv.evaluate("return [fullname.value, window.lastKeyTrusted === true]").await.unwrap_or_default();
            check(report(v[0] == "Jovanny ñ" && v[1] == true, "native typing", v));
        }

        // 4. Network events.
        if let Some(r) = &fetch_ref {
            let _ = wv.click(r).await;
            timer(800).await;
            let net = wv.network_requests();
            for n in &net {
                eprintln!("spike: net {} {} {} {:?} {:?} finished={} cache={}", n.method, n.url, n.resource_type, n.status, n.mime_type, n.finished, n.from_cache);
            }
            let ok_status = |n: &codiby_webview::NetworkRequest| matches!(n.status, Some(200) | Some(304)) || n.from_cache;
            let doc = net.iter().any(|n| n.url.ends_with("/index.html") && ok_status(n) && n.resource_type == "Document");
            let data = net.iter().any(|n| n.url.ends_with("/data.json") && ok_status(n) && n.finished && n.resource_type == "Fetch");
            let out = wv.evaluate("return out2.textContent").await.unwrap_or_default();
            check(report(doc && data, "network", format!("document={doc} fetch={data} page says {out}")));
        }

        // 5. Dialogs.
        if let Some(r) = &ask_ref {
            let _ = wv.click(r).await;
            timer(400).await;
            let pending = wv.pending_dialog();
            let handled = wv.handle_dialog(true, None);
            timer(300).await;
            let out = wv.evaluate("return out3.textContent").await.unwrap_or_default();
            let ok = pending.as_ref().is_some_and(|d| d.kind == DialogKind::Confirm && d.message == "Proceed?")
                && handled.is_ok()
                && out == "confirm=true";
            check(report(ok, "dialog", format!("{pending:?} → {out}")));
        }

        // 6. Console.
        let console = wv.console_messages();
        let ok = console.iter().any(|m| m.level == "warn" && m.text == "page loaded")
            && console.iter().any(|m| m.level == "log" && m.text == "click true");
        check(report(ok, "console", format!("{console:?}")));

        // 7. Script errors surface with their message.
        let err = wv.evaluate("throw new Error('boom')").await;
        check(report(matches!(&err, Err(e) if e.0.contains("boom")), "evaluate errors", format!("{err:?}")));

        // 8. Screenshot.
        match wv.screenshot().await {
            Ok(png) => {
                let path = "/private/tmp/codiby-ref/webview-spike.png";
                let _ = std::fs::write(path, &png);
                check(report(png.len() > 1000, "screenshot", format!("{} bytes → {path}", png.len())));
            }
            Err(e) => check(report(false, "screenshot", e)),
        }

        eprintln!("spike: {passed}/{total} passed");
        timer(500).await;
        drop(wv);
        let _ = cx.update(|cx| cx.quit());
    })
    .detach();
}
