//! `CODIBY_BROWSER_SELFTEST=1`: drives the browser panel through the same
//! frames the bridge sends (`open_browser`, `browser_request`, …) and checks
//! every `browser_response` against what `provider/browser-cdp.ts` expects.
//! The app's client is swapped for a detached one, so the replies are read
//! here instead of reaching the server.

use std::process::{Child, Command};
use std::sync::mpsc;
use std::time::Duration;

use gpui_kit::*;
use serde_json::{Value, json};

use crate::api::Client;
use crate::app::CodibyApp;

const PORT: u16 = 8766;
const SID: &str = "selftest";

struct Server(Child);
impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.0.kill();
    }
}

fn find_ref(yaml: &str, needle: &str) -> Option<String> {
    let line = yaml.lines().find(|l| l.contains(needle))?;
    let start = line.find("[ref=")? + 5;
    Some(line[start..].split(']').next()?.to_owned())
}

pub fn run(view: Entity<CodibyApp>, window: Option<AnyWindowHandle>, cx: &mut App) {
    let fixture = concat!(env!("CARGO_MANIFEST_DIR"), "/../webview/tests/fixture");
    let server = Command::new("python3")
        .args(["-m", "http.server", &PORT.to_string(), "--bind", "127.0.0.1", "--directory", fixture])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(Server)
        .expect("start fixture server");
    let (client, replies) = Client::detached();
    view.update(cx, |v, _| {
        v.client = client;
        v.active = Some(SID.into());
    });

    cx.spawn(async move |cx| {
        let _server = server;
        let ex = cx.background_executor().clone();
        ex.timer(Duration::from_millis(600)).await;
        let url = format!("http://127.0.0.1:{PORT}/index.html");
        let frame = |name: &str, extra: Value| {
            let mut f = json!({"sessionId": SID, "name": "preview"});
            if let (Some(o), Some(e)) = (f.as_object_mut(), extra.as_object()) {
                o.extend(e.clone());
            }
            let _ = name;
            f
        };
        let _ = cx.update(|cx| {
            view.update(cx, |v, cx| {
                v.on_browser_frame("open_browser", &frame("", json!({"url": url, "title": "Preview"})), cx);
                cx.notify();
            })
        });
        ex.timer(Duration::from_millis(1500)).await;

        let mut seq = 0u32;
        let mut pass = 0;
        let mut fail = 0;
        // One request → its reply (result or error).
        let mut call = async |action: &str, args: Value| -> Result<Value, String> {
            seq += 1;
            let rid = format!("r{seq}");
            let f = frame("", json!({"requestId": rid, "action": action, "args": args}));
            let _ = cx.update(|cx| view.update(cx, |v, cx| v.on_browser_frame("browser_request", &f, cx)));
            let start = std::time::Instant::now();
            loop {
                match replies.try_recv() {
                    Ok(r) if r["type"] == "browser_response" && r["requestId"] == rid.as_str() => {
                        return match r.get("error") {
                            Some(e) => Err(e.as_str().unwrap_or_default().to_owned()),
                            None => Ok(r["result"].clone()),
                        };
                    }
                    Ok(_) => {}
                    Err(mpsc::TryRecvError::Empty) if start.elapsed() < Duration::from_secs(12) => {
                        ex.timer(Duration::from_millis(20)).await
                    }
                    Err(_) => return Err("no reply".into()),
                }
            }
        };
        let mut check = |ok: bool, name: &str, detail: String| {
            eprintln!("selftest: {} {name} — {detail}", if ok { "PASS" } else { "FAIL" });
            if ok { pass += 1 } else { fail += 1 }
        };
        let short = |v: &Result<Value, String>| {
            let s = match v { Ok(v) => v.to_string(), Err(e) => format!("error: {e}") };
            s.chars().take(160).collect::<String>()
        };
        let r = call("navigate", json!({"url": url})).await;
        check(r.as_ref().is_ok_and(|v| v["ok"] == true), "navigate {url}", short(&r));

        let r = call("snapshot", json!({})).await;
        let yaml = r.as_ref().ok().and_then(|v| v["yaml"].as_str()).unwrap_or_default().to_owned();
        let ok = r.as_ref().is_ok_and(|v| v["url"] == url.as_str() && v["title"] == "Codiby webview spike")
            && yaml.contains("button \"Click me\"")
            && !yaml.contains("- document");
        check(ok, "snapshot", format!("{} lines; {}", yaml.lines().count(), short(&r)));
        let click_ref = find_ref(&yaml, "Click me").unwrap_or_default();
        let name_ref = find_ref(&yaml, "textbox \"Name\"").unwrap_or_default();
        let color_ref = find_ref(&yaml, "combobox \"Color\"").unwrap_or_default();
        let fetch_ref = find_ref(&yaml, "Load data").unwrap_or_default();
        let ask_ref = find_ref(&yaml, "button \"Ask\"").unwrap_or_default();

        let r = call("click", json!({"ref": click_ref})).await;
        let out = call("evaluate", json!({"function": "() => out1.textContent"})).await;
        check(
            r.is_ok() && out.as_ref().is_ok_and(|v| v["value"] == "clicked trusted=true"),
            "click (trusted)",
            short(&out),
        );

        let r = call("evaluate", json!({"function": "(el) => el.tagName", "ref": click_ref})).await;
        check(r.as_ref().is_ok_and(|v| v["value"] == "BUTTON"), "evaluate with ref", short(&r));

        let _ = call("type", json!({"ref": name_ref, "text": "Ada"})).await;
        let r = call("type", json!({"ref": name_ref, "text": "Bob"})).await;
        let out = call("evaluate", json!({"function": "() => [fullname.value, window.lastKeyTrusted]"})).await;
        check(
            r.is_ok() && out.as_ref().is_ok_and(|v| v["value"] == json!(["Bob", true])),
            "type replaces value (trusted keys)",
            short(&out),
        );

        let r = call("press_key", json!({"key": "Control+a"})).await;
        check(r.is_ok(), "press_key Control+a", short(&r));

        let r = call("select_option", json!({"ref": color_ref, "values": ["Green"]})).await;
        let out = call("evaluate", json!({"function": "() => color.value"})).await;
        check(r.is_ok() && out.as_ref().is_ok_and(|v| v["value"] == "g"), "select_option", short(&out));

        let r = call("hover", json!({"ref": fetch_ref})).await;
        check(r.is_ok(), "hover", short(&r));
        let r = call("scroll", json!({"y": 0})).await;
        check(r.is_ok(), "scroll", short(&r));

        let _ = call("click", json!({"ref": fetch_ref})).await;
        let r = call("wait_for", json!({"text": "fetched true", "timeoutMs": 4000})).await;
        check(r.is_ok(), "wait_for text", short(&r));
        let r = call("network_requests", json!({"tail": 20})).await;
        let ok = r.as_ref().is_ok_and(|v| {
            v["entries"].as_array().is_some_and(|a| a.iter().any(|e| e["url"].as_str().is_some_and(|u| u.ends_with("/data.json"))))
        });
        check(ok, "network_requests", short(&r));

        let _ = call("click", json!({"ref": ask_ref})).await;
        ex.timer(Duration::from_millis(200)).await;
        let r = call("handle_dialog", json!({"accept": true})).await;
        let ok = r.as_ref().is_ok_and(|v| v["handled"]["type"] == "confirm" && v["handled"]["message"] == "Proceed?");
        let after = call("wait_for", json!({"text": "confirm=true", "timeoutMs": 2000})).await;
        check(ok && after.is_ok(), "handle_dialog", short(&r));
        let r = call("handle_dialog", json!({})).await;
        check(r.as_ref().is_ok_and(|v| v["handled"].is_null()), "handle_dialog with none pending", short(&r));

        let r = call("console_messages", json!({"tail": 50})).await;
        let ok = r.as_ref().is_ok_and(|v| {
            v["entries"].as_array().is_some_and(|a| a.iter().any(|e| e["level"] == "warn" && e["text"] == "page loaded"))
        });
        check(ok, "console_messages", short(&r));

        let r = call("wait_for", json!({"text": "never there", "timeoutMs": 300})).await;
        check(r.as_ref().err().is_some_and(|e| e == "wait_for timed out after 300ms"), "wait_for timeout error", short(&r));
        let r = call("wait_for", json!({})).await;
        check(r.as_ref().err().is_some_and(|e| e.starts_with("wait_for requires")), "wait_for without args", short(&r));

        let r = call("click", json!({"ref": "e999"})).await;
        check(
            r.as_ref().err().is_some_and(|e| e.contains("unknown ref \"e999\" — call browser_snapshot first")),
            "unknown ref error",
            short(&r),
        );

        let r = call("take_screenshot", json!({})).await;
        let len = r.as_ref().ok().and_then(|v| v["data"].as_str()).map(str::len).unwrap_or(0);
        check(r.as_ref().is_ok_and(|v| v["format"] == "png") && len > 1000, "take_screenshot", format!("{len} b64 chars"));

        // A request for a view this client does not have: no reply at all.
        let f = json!({"sessionId": SID, "name": "other", "requestId": "x", "action": "snapshot", "args": {}});
        let _ = cx.update(|cx| view.update(cx, |v, cx| v.on_browser_frame("browser_request", &f, cx)));
        ex.timer(Duration::from_millis(300)).await;
        let silent = !std::iter::from_fn(|| replies.try_recv().ok()).any(|r| r["requestId"] == "x");
        check(silent, "silent for unknown view", String::new());

        if let (Ok(path), Some(window)) = (std::env::var("CODIBY_SNAPSHOT"), window) {
            let _ = cx.update_window(window, |_, window, _| window.refresh());
            ex.timer(Duration::from_millis(300)).await;
            if let Ok(Ok(img)) = cx.update_window(window, |_, window, _| window.render_to_image()) {
                let _ = img.save(&path);
                eprintln!("selftest: wrote {path}");
            }
        }
        let _ = cx.update(|cx| {
            view.update(cx, |v, cx| v.on_browser_frame("close_browser", &json!({"sessionId": SID, "name": "preview"}), cx))
        });
        let gone = cx.update(|cx| !view.read(cx).session_has_browser(SID));
        check(gone, "close_browser", String::new());

        eprintln!("selftest: {pass} passed, {fail} failed");
        let _ = cx.update(|cx| cx.quit());
    })
    .detach();
}
