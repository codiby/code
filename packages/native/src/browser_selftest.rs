//! `CODIBY_BROWSER_SELFTEST=1`: drives the browser panel through the same
//! frames the bridge sends (`open_browser`, `browser_request`, …) and checks
//! every `browser_response` against what `provider/browser-cdp.ts` expects.
//! The app's client is swapped for a detached one, so the replies are read
//! here instead of reaching the server.
//!
//! The action suite runs docked, again with the browser popped out into its
//! own window, and a subset after docking back; page state (a typed value, a
//! script variable, history, the console / network buffers and an open
//! dialog) is checked across each move. Then pop out / dock / close cycles,
//! and two sessions popped out at once.
//!
//! With `CODIBY_SNAPSHOT=<stem>.png` it also writes `<stem>.png` (docked),
//! `<stem>-detached.png` (the popped-out window) and `<stem>-placeholder.png`
//! (the main window meanwhile), web views composited from their own shots.

use std::process::{Child, Command};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::Duration;

use codiby_webview::WebView;
use gpui_kit::*;
use serde_json::{Value, json};

use crate::api::Client;
use crate::app::CodibyApp;

const PORT: u16 = 8766;
const SID: &str = "selftest";
const SID2: &str = "selftest-2";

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

fn short(v: &Result<Value, String>) -> String {
    let s = match v {
        Ok(v) => v.to_string(),
        Err(e) => format!("error: {e}"),
    };
    s.chars().take(160).collect()
}

struct Driver {
    view: Entity<CodibyApp>,
    replies: mpsc::Receiver<Value>,
    cx: AsyncApp,
    ex: BackgroundExecutor,
    seq: u32,
    phase: &'static str,
    /// (phase, passed, failed), in order.
    tally: Vec<(&'static str, u32, u32)>,
}

impl Driver {
    fn phase(&mut self, name: &'static str) {
        self.phase = name;
        self.tally.push((name, 0, 0));
        eprintln!("selftest: ── {name}");
    }

    fn check(&mut self, ok: bool, name: &str, detail: String) {
        eprintln!("selftest: {} [{}] {name} — {detail}", if ok { "PASS" } else { "FAIL" }, self.phase);
        if let Some(t) = self.tally.last_mut() {
            if ok { t.1 += 1 } else { t.2 += 1 }
        }
    }

    async fn wait(&self, ms: u64) {
        self.ex.timer(Duration::from_millis(ms)).await;
    }

    /// One request → its reply (result or error).
    async fn call_on(&mut self, sid: &str, action: &str, args: Value) -> Result<Value, String> {
        self.seq += 1;
        let rid = format!("r{}", self.seq);
        let f = json!({"sessionId": sid, "name": "preview", "requestId": rid, "action": action, "args": args});
        let view = self.view.clone();
        let _ = self.cx.update(|cx| view.update(cx, |v, cx| v.on_browser_frame("browser_request", &f, cx)));
        let start = std::time::Instant::now();
        loop {
            match self.replies.try_recv() {
                Ok(r) if r["type"] == "browser_response" && r["requestId"] == rid.as_str() => {
                    return match r.get("error") {
                        Some(e) => Err(e.as_str().unwrap_or_default().to_owned()),
                        None => Ok(r["result"].clone()),
                    };
                }
                Ok(_) => {}
                Err(mpsc::TryRecvError::Empty) if start.elapsed() < Duration::from_secs(12) => self.wait(20).await,
                Err(_) => return Err("no reply".into()),
            }
        }
    }

    async fn call(&mut self, action: &str, args: Value) -> Result<Value, String> {
        self.call_on(SID, action, args).await
    }

    async fn eval(&mut self, f: &str) -> Value {
        self.call("evaluate", json!({"function": f})).await.map(|v| v["value"].clone()).unwrap_or(Value::Null)
    }

    /// Polls `f` until it returns `want` (or ~4 s pass); returns the last value.
    async fn eval_until(&mut self, f: &str, want: &Value) -> Value {
        let mut last = Value::Null;
        for _ in 0..40 {
            last = self.eval(f).await;
            if &last == want {
                break;
            }
            self.wait(100).await;
        }
        last
    }

    async fn refs(&mut self) -> (String, Value) {
        let r = self.call("snapshot", json!({})).await;
        let yaml = r.as_ref().ok().and_then(|v| v["yaml"].as_str()).unwrap_or_default().to_owned();
        (yaml, r.unwrap_or(Value::Null))
    }

    fn app<R>(&mut self, f: impl FnOnce(&mut CodibyApp, &mut Context<CodibyApp>) -> R) -> Option<R> {
        let view = self.view.clone();
        Some(self.cx.update(|cx| view.update(cx, f)))
    }

    fn read<R>(&mut self, f: impl FnOnce(&CodibyApp, &App) -> R) -> Option<R> {
        let view = self.view.clone();
        Some(self.cx.update(|cx| f(view.read(cx), cx)))
    }

    fn windows(&mut self) -> usize {
        self.cx.update(|cx| cx.windows().len())
    }

    fn webview(&mut self, sid: &str) -> Option<Rc<WebView>> {
        let sid = sid.to_owned();
        self.read(move |a, _| a.browsers.tabs_for(&sid).next().map(|t| t.view.clone())).flatten()
    }

    /// Draws a window now (a hidden or idle window may not draw on its own).
    fn draw(&mut self, window: AnyWindowHandle) {
        let _ = self.cx.update_window(window, |_, window, cx| crate::snapshot_frame(window, cx).map(|_| ()));
    }

    fn detached_window(&mut self, sid: &str) -> Option<AnyWindowHandle> {
        let sid = sid.to_owned();
        self.read(move |a, _| a.browsers.detached.get(&sid).map(|d| d.window)).flatten()
    }
}

/// Every action, as the bridge's tools use them (`full`), or a few.
async fn suite(d: &mut Driver, url: &str, full: bool) {
    let r = d.call("navigate", json!({"url": url})).await;
    d.check(r.as_ref().is_ok_and(|v| v["ok"] == true), &format!("navigate {url}"), short(&r));

    let (yaml, snap) = d.refs().await;
    let ok = snap["url"] == url && snap["title"] == "Codiby webview spike" && yaml.contains("button \"Click me\"") && !yaml.contains("- document");
    d.check(ok, "snapshot", format!("{} lines", yaml.lines().count()));
    let click_ref = find_ref(&yaml, "Click me").unwrap_or_default();
    let name_ref = find_ref(&yaml, "textbox \"Name\"").unwrap_or_default();
    let color_ref = find_ref(&yaml, "combobox \"Color\"").unwrap_or_default();
    let fetch_ref = find_ref(&yaml, "Load data").unwrap_or_default();
    let ask_ref = find_ref(&yaml, "button \"Ask\"").unwrap_or_default();

    let r = d.call("click", json!({"ref": click_ref})).await;
    let out = d.call("evaluate", json!({"function": "() => out1.textContent"})).await;
    d.check(r.is_ok() && out.as_ref().is_ok_and(|v| v["value"] == "clicked trusted=true"), "click (trusted)", short(&out));

    let r = d.call("evaluate", json!({"function": "(el) => el.tagName", "ref": click_ref})).await;
    d.check(r.as_ref().is_ok_and(|v| v["value"] == "BUTTON"), "evaluate with ref", short(&r));

    let _ = d.call("type", json!({"ref": name_ref, "text": "Ada"})).await;
    let r = d.call("type", json!({"ref": name_ref, "text": "Bob"})).await;
    let out = d.call("evaluate", json!({"function": "() => [fullname.value, window.lastKeyTrusted]"})).await;
    d.check(r.is_ok() && out.as_ref().is_ok_and(|v| v["value"] == json!(["Bob", true])), "type replaces value (trusted keys)", short(&out));

    let r = d.call("take_screenshot", json!({})).await;
    let len = r.as_ref().ok().and_then(|v| v["data"].as_str()).map(str::len).unwrap_or(0);
    d.check(r.as_ref().is_ok_and(|v| v["format"] == "png") && len > 1000, "take_screenshot", format!("{len} b64 chars"));

    let r = d.call("console_messages", json!({"tail": 50})).await;
    let ok = r.as_ref().is_ok_and(|v| v["entries"].as_array().is_some_and(|a| a.iter().any(|e| e["level"] == "warn" && e["text"] == "page loaded")));
    d.check(ok, "console_messages", short(&r));

    if !full {
        return;
    }

    let r = d.call("press_key", json!({"key": "Control+a"})).await;
    d.check(r.is_ok(), "press_key Control+a", short(&r));

    let r = d.call("select_option", json!({"ref": color_ref, "values": ["Green"]})).await;
    let out = d.call("evaluate", json!({"function": "() => color.value"})).await;
    d.check(r.is_ok() && out.as_ref().is_ok_and(|v| v["value"] == "g"), "select_option", short(&out));

    let r = d.call("hover", json!({"ref": fetch_ref})).await;
    d.check(r.is_ok(), "hover", short(&r));
    let r = d.call("scroll", json!({"y": 0})).await;
    d.check(r.is_ok(), "scroll", short(&r));

    let _ = d.call("click", json!({"ref": fetch_ref})).await;
    let r = d.call("wait_for", json!({"text": "fetched true", "timeoutMs": 4000})).await;
    d.check(r.is_ok(), "wait_for text", short(&r));
    let r = d.call("network_requests", json!({"tail": 20})).await;
    let ok = r.as_ref().is_ok_and(|v| v["entries"].as_array().is_some_and(|a| a.iter().any(|e| e["url"].as_str().is_some_and(|u| u.ends_with("/data.json")))));
    d.check(ok, "network_requests", short(&r));

    let _ = d.call("click", json!({"ref": ask_ref})).await;
    d.wait(200).await;
    let r = d.call("handle_dialog", json!({"accept": true})).await;
    let ok = r.as_ref().is_ok_and(|v| v["handled"]["type"] == "confirm" && v["handled"]["message"] == "Proceed?");
    let after = d.call("wait_for", json!({"text": "confirm=true", "timeoutMs": 2000})).await;
    d.check(ok && after.is_ok(), "handle_dialog", short(&r));
    let r = d.call("handle_dialog", json!({})).await;
    d.check(r.as_ref().is_ok_and(|v| v["handled"].is_null()), "handle_dialog with none pending", short(&r));

    let r = d.call("navigate", json!({"action": "reload"})).await;
    let back = d.eval_until("() => document.readyState === 'complete' && out1.textContent === ''", &json!(true)).await;
    d.check(r.is_ok() && back == true, "navigate reload", short(&r));

    let r = d.call("wait_for", json!({"text": "never there", "timeoutMs": 300})).await;
    d.check(r.as_ref().err().is_some_and(|e| e == "wait_for timed out after 300ms"), "wait_for timeout error", short(&r));
    let r = d.call("wait_for", json!({})).await;
    d.check(r.as_ref().err().is_some_and(|e| e.starts_with("wait_for requires")), "wait_for without args", short(&r));

    let r = d.call("click", json!({"ref": "e999"})).await;
    d.check(r.as_ref().err().is_some_and(|e| e.contains("unknown ref \"e999\" — call browser_snapshot first")), "unknown ref error", short(&r));

    // A request for a view this client does not have: no reply at all.
    let f = json!({"sessionId": SID, "name": "other", "requestId": "x", "action": "snapshot", "args": {}});
    let _ = d.app(|v, cx| v.on_browser_frame("browser_request", &f, cx));
    d.wait(300).await;
    let silent = !std::iter::from_fn(|| d.replies.try_recv().ok()).any(|r| r["requestId"] == "x");
    d.check(silent, "silent for unknown view", String::new());
}

/// Leaves state to look for after a move: a history entry, a typed value, a
/// script variable, and (when `dialog`) a confirm left open.
async fn leave_state(d: &mut Driver, url: &str, step: u32, dialog: bool) -> (usize, usize) {
    let _ = d.call("navigate", json!({"url": format!("{url}?step={step}")})).await;
    let (yaml, _) = d.refs().await;
    let name_ref = find_ref(&yaml, "textbox \"Name\"").unwrap_or_default();
    let _ = d.call("type", json!({"ref": name_ref, "text": format!("kept {step}")})).await;
    let _ = d.eval(&format!("() => {{ window.__mark = 'm{step}'; console.log('mark', {step}); return true; }}")).await;
    let _ = d.call("click", json!({"ref": find_ref(&yaml, "Load data").unwrap_or_default()})).await;
    let _ = d.call("wait_for", json!({"text": "fetched true", "timeoutMs": 4000})).await;
    let console = d.call("console_messages", json!({"tail": 200})).await.ok().and_then(|v| v["entries"].as_array().map(Vec::len)).unwrap_or(0);
    let network = d.call("network_requests", json!({"tail": 200})).await.ok().and_then(|v| v["entries"].as_array().map(Vec::len)).unwrap_or(0);
    if dialog {
        let _ = d.call("click", json!({"ref": find_ref(&yaml, "button \"Ask\"").unwrap_or_default()})).await;
        d.wait(200).await;
    }
    (console, network)
}

/// Checks what `leave_state` left, then that history still goes back.
async fn check_state(d: &mut Driver, step: u32, dialog: bool, before: (usize, usize), what: &str) {
    if dialog {
        let r = d.call("handle_dialog", json!({"accept": false})).await;
        let ok = r.as_ref().is_ok_and(|v| v["handled"]["type"] == "confirm" && v["handled"]["message"] == "Proceed?");
        d.check(ok, &format!("dialog left open {what} is still answerable"), short(&r));
        let r = d.call("wait_for", json!({"text": "confirm=false", "timeoutMs": 2000})).await;
        d.check(r.is_ok(), &format!("page got the answer {what}"), short(&r));
    }
    let v = d.eval("() => [fullname.value, window.__mark ?? null, location.search, performance.getEntriesByType('navigation')[0].type]").await;
    d.check(v == json!([format!("kept {step}"), format!("m{step}"), format!("?step={step}"), "navigate"]), &format!("page state survived {what} (no reload)"), v.to_string());
    let console = d.call("console_messages", json!({"tail": 200})).await.ok().and_then(|v| v["entries"].as_array().map(Vec::len)).unwrap_or(0);
    let network = d.call("network_requests", json!({"tail": 200})).await.ok().and_then(|v| v["entries"].as_array().map(Vec::len)).unwrap_or(0);
    d.check(console >= before.0 && network >= before.1 && before.0 > 0 && before.1 > 0, &format!("console / network buffers kept {what}"), format!("console {} → {console}, network {} → {network}", before.0, before.1));
    let r = d.call("navigate", json!({"action": "back"})).await;
    // The suite before ran on the bare page: that is the entry behind.
    let prev = json!("");
    let got = d.eval_until("() => location.search", &prev).await;
    d.check(r.is_ok() && got == prev, &format!("history back works {what}"), format!("location.search = {got}"));
    let r = d.call("navigate", json!({"action": "forward"})).await;
    let want = json!(format!("?step={step}"));
    let got = d.eval_until("() => location.search", &want).await;
    d.check(r.is_ok() && got == want, &format!("history forward works {what}"), format!("location.search = {got}"));
}

/// `window` drawn to `path`, with the web views it shows composited in.
async fn shoot(d: &mut Driver, window: AnyWindowHandle, sids: &[&str], path: &str) {
    for _ in 0..3 {
        d.draw(window);
        d.wait(150).await;
    }
    let res = d.cx.update_window(window, |_, window, cx| (crate::snapshot_frame(window, cx), window.scale_factor()));
    let Ok((Ok(mut img), scale)) = res else {
        eprintln!("selftest: render {path} failed");
        return;
    };
    let views: Vec<(Bounds<Pixels>, Rc<WebView>)> = sids
        .iter()
        .filter_map(|sid| {
            let sid = sid.to_string();
            d.read(move |a, _| a.browsers.active_tab(&sid).and_then(|t| Some((t.host.get()?, t.view.clone())))).flatten()
        })
        .filter(|(_, v)| v.is_visible())
        .collect();
    for (b, wv) in views {
        if let Ok(png) = wv.screenshot().await {
            if let Ok(shot) = image::load_from_memory(&png) {
                let w = (f32::from(b.size.width) * scale) as u32;
                let h = (f32::from(b.size.height) * scale) as u32;
                let shot = image::imageops::resize(&shot.to_rgba8(), w, h, image::imageops::FilterType::Triangle);
                image::imageops::overlay(&mut img, &shot, (f32::from(b.origin.x) * scale) as i64, (f32::from(b.origin.y) * scale) as i64);
            }
        }
    }
    match img.save(path) {
        Ok(()) => eprintln!("selftest: wrote {path}"),
        Err(e) => eprintln!("selftest: save {path}: {e}"),
    }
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
    view.update(cx, |v, cx| {
        if std::env::var("CODIBY_THEME").as_deref() == Ok("light") {
            v.apply_theme(true, cx);
        }
        v.client = client;
        v.active = Some(SID.into());
        v.nav = crate::model::NavView::Sessions;
    });
    let stem = std::env::var("CODIBY_SNAPSHOT").ok().map(|p| p.trim_end_matches(".png").to_owned());

    cx.spawn(async move |cx| {
        let _server = server;
        let Some(main) = window else { return };
        let mut d = Driver {
            view: view.clone(),
            replies,
            cx: cx.clone(),
            ex: cx.background_executor().clone(),
            seq: 0,
            phase: "",
            tally: Vec::new(),
        };
        d.wait(600).await;
        let url = format!("http://127.0.0.1:{PORT}/index.html");
        let open = |sid: &str| json!({"sessionId": sid, "name": "preview", "url": url, "title": "Preview"});
        let f = open(SID);
        d.app(|v, cx| v.on_browser_frame("open_browser", &f, cx));
        d.wait(1500).await;
        d.draw(main);

        // ── Docked ──
        d.phase("docked");
        suite(&mut d, &url, true).await;
        let wv = d.webview(SID).expect("web view");
        let main_parent = d.read(|a, _| a.browsers.parent).flatten();
        d.check(wv.is_visible() && wv.parent() == main_parent, "view lives in the main window, shown", String::new());
        if let Some(stem) = &stem {
            shoot(&mut d, main, &[SID], &format!("{stem}.png")).await;
        }

        // ── Pop out ──
        d.phase("pop out");
        let base = d.windows();
        let before = leave_state(&mut d, &url, 1, true).await;
        d.app(|v, cx| v.detach_browser(SID, cx));
        d.wait(500).await;
        let dw = d.detached_window(SID);
        if let Some(w) = dw {
            d.draw(w);
        }
        d.draw(main);
        let windows = d.windows();
        d.check(dw.is_some() && windows == base + 1, "pop out opens a window", format!("{base} → {windows} windows"));
        let parent = d.read(|a, _| a.browsers.detached.get(SID).map(|d| d.parent)).flatten();
        d.check(wv.parent().is_some() && wv.parent() == parent && wv.parent() != main_parent, "the same view moved into it", String::new());
        let host = d.read(|a, _| a.browsers.active_tab(SID).and_then(|t| t.host.get())).flatten();
        d.check(wv.is_visible() && host.is_some_and(|b| b.size.width > px(400.)), "shown, filling the window", format!("{host:?}"));
        check_state(&mut d, 1, true, before, "popping out").await;
        let title = d.read(|a, cx| a.browsers.detached.get(SID).map(|d| d.root.read(cx).title().to_owned())).flatten();
        d.check(title.as_deref() == Some("Codiby webview spike"), "window title is the page title", format!("{title:?}"));
        // The main window going elsewhere (or under an overlay) leaves it alone.
        d.app(|v, cx| {
            v.nav = crate::model::NavView::Board;
            cx.notify();
        });
        d.draw(main);
        let shown_board = wv.is_visible();
        d.app(|v, cx| {
            v.nav = crate::model::NavView::Sessions;
            v.active = Some("another-session".into());
            cx.notify();
        });
        d.draw(main);
        let shown_other = wv.is_visible();
        d.app(|v, cx| {
            v.active = Some(SID.into());
            cx.notify();
        });
        d.draw(main);
        d.check(shown_board && shown_other, "stays shown whatever the main window shows", format!("board {shown_board}, other session {shown_other}"));
        let f = json!({"sessionId": SID, "name": "preview"});
        d.app(|v, cx| v.on_browser_frame("focus_browser", &f, cx));
        d.wait(200).await;
        let still = d.detached_window(SID) == dw;
        d.check(still, "focus_browser raises the window (stays popped out)", String::new());

        // ── Detached ──
        d.phase("detached");
        suite(&mut d, &url, true).await;
        if let (Some(stem), Some(w)) = (&stem, dw) {
            shoot(&mut d, w, &[SID], &format!("{stem}-detached.png")).await;
            shoot(&mut d, main, &[], &format!("{stem}-placeholder.png")).await;
        }

        // ── Dock back (the window's close button) ──
        d.phase("dock back");
        let before = leave_state(&mut d, &url, 2, true).await;
        if let Some(w) = dw {
            // What closing from the titlebar does: the should-close hook, then the window goes.
            let _ = d.cx.update_window(w, |_, window, cx| {
                view.update(cx, |v, cx| v.on_browser_docked(SID, cx));
                window.remove_window();
            });
        }
        d.wait(400).await;
        d.draw(main);
        let windows = d.windows();
        let out = d.detached_window(SID);
        d.check(out.is_none() && windows == base, "closing the window docks it", format!("{windows} windows"));
        let host = d.read(|a, _| a.browsers.active_tab(SID).and_then(|t| t.host.get())).flatten();
        d.check(wv.parent() == main_parent && wv.is_visible() && host.is_some(), "the view is back in the side pane, shown", format!("{host:?}"));
        check_state(&mut d, 2, true, before, "docking back").await;

        // ── Docked again ──
        d.phase("docked again");
        suite(&mut d, &url, false).await;

        // ── Cycles ──
        d.phase("cycles");
        d.app(|v, cx| v.detach_browser(SID, cx));
        d.wait(400).await;
        let w = d.detached_window(SID);
        if let Some(w) = w {
            d.draw(w);
        }
        // The Dock button / "Dock here" / the palette's "Dock browser".
        d.app(|v, cx| v.dock_browser(SID, cx));
        d.wait(400).await;
        d.draw(main);
        let windows = d.windows();
        let out = d.detached_window(SID);
        d.check(w.is_some() && out.is_none() && windows == base && wv.parent() == main_parent, "Dock closes the window, view back", format!("{windows} windows"));
        let palette = d.read(|a, _| a.palette_actions().iter().filter(|a| a.section == "Browser").map(|a| a.label.clone()).collect::<Vec<_>>()).unwrap_or_default();
        d.check(palette == ["Pop out browser"], "palette offers Pop out when docked", format!("{palette:?}"));

        // Two sessions out at once.
        let f = open(SID2);
        d.app(|v, cx| v.on_browser_frame("open_browser", &f, cx));
        d.wait(800).await;
        d.app(|v, cx| {
            v.detach_browser(SID, cx);
            v.detach_browser(SID2, cx);
        });
        d.wait(500).await;
        let (w1, w2) = (d.detached_window(SID), d.detached_window(SID2));
        for w in [w1, w2].into_iter().flatten() {
            d.draw(w);
        }
        let windows = d.windows();
        d.check(w1.is_some() && w2.is_some() && w1 != w2 && windows == base + 2, "two sessions popped out at once", format!("{windows} windows"));
        let palette = d.read(|a, _| a.palette_actions().iter().filter(|a| a.section == "Browser").map(|a| a.label.clone()).collect::<Vec<_>>()).unwrap_or_default();
        d.check(palette == ["Show browser window", "Dock browser"], "palette offers Show / Dock when out", format!("{palette:?}"));
        let a = d.call_on(SID, "evaluate", json!({"function": "() => location.href"})).await;
        let b = d.call_on(SID2, "snapshot", json!({})).await;
        let both = d.webview(SID).is_some_and(|v| v.is_visible()) && d.webview(SID2).is_some_and(|v| v.is_visible());
        d.check(a.is_ok() && b.as_ref().is_ok_and(|v| v["title"] == "Codiby webview spike") && both, "both answer requests, both shown", short(&b));
        // A new tab of a popped-out session opens in its window.
        let f = json!({"sessionId": SID, "name": "second", "url": url});
        d.app(|v, cx| v.on_browser_frame("open_browser", &f, cx));
        d.wait(300).await;
        let p1 = d.read(|a, _| a.browsers.detached.get(SID).map(|d| d.parent)).flatten();
        let second = d.read(|a, _| a.browsers.find(SID, "second").map(|i| a.browsers.tabs[i].view.parent())).flatten().flatten();
        d.check(second.is_some() && second == p1, "a new tab opens in the popped-out window", String::new());
        let f = json!({"sessionId": SID, "name": "second"});
        d.app(|v, cx| v.on_browser_frame("close_browser", &f, cx));
        d.wait(200).await;
        let out = d.detached_window(SID);
        d.check(out.is_some(), "closing one of two tabs keeps the window", String::new());
        // Closing the browser closes its window.
        for sid in [SID2, SID] {
            let f = json!({"sessionId": sid, "name": "preview"});
            d.app(|v, cx| v.on_browser_frame("close_browser", &f, cx));
        }
        d.wait(400).await;
        let windows = d.windows();
        let gone = d.read(|a, _| !a.session_has_browser(SID) && !a.session_has_browser(SID2)).unwrap_or(false);
        let out = (d.detached_window(SID), d.detached_window(SID2));
        d.check(gone && windows == base && out == (None, None), "close_browser closes the windows", format!("{windows} windows"));

        let (mut pass, mut fail) = (0, 0);
        for (phase, p, f) in &d.tally {
            eprintln!("selftest: {phase}: {p} passed, {f} failed");
            pass += p;
            fail += f;
        }
        eprintln!("selftest: {pass} passed, {fail} failed");
        let _ = d.cx.update(|cx| cx.quit());
    })
    .detach();
}
