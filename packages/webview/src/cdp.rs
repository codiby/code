//! Pure Chrome DevTools Protocol helpers for the WebView2 backend: building
//! `Input.*` commands, turning `Runtime.*` / `Network.*` events into the
//! crate's types, and unwrapping `Runtime.evaluate` results.
//!
//! Nothing here touches Windows, so it compiles (and is tested) everywhere.
#![cfg_attr(not(target_os = "windows"), allow(dead_code))]

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::{ConsoleMessage, Error, Modifiers, MouseButton, NetworkRequest, Result, now_ms};

/// A CDP command: method name and its params object.
pub(crate) type Command = (&'static str, Value);

// ── Runtime.evaluate ────────────────────────────────────────────────────────

/// Wraps `body` exactly like the macOS backend (the body of an async
/// function, its result sent through `JSON.stringify`), as an expression for
/// `Runtime.evaluate` with `awaitPromise: true`.
pub(crate) fn evaluate_command(body: &str) -> Command {
    let expression = format!("(async () => JSON.stringify((await (async () => {{\n{body}\n}})()) ?? null))()");
    (
        "Runtime.evaluate",
        json!({
            "expression": expression,
            "awaitPromise": true,
            "returnByValue": true,
            "userGesture": true,
        }),
    )
}

/// Unwraps the `Runtime.evaluate` reply for [`evaluate_command`].
pub(crate) fn evaluate_result(reply: &Value) -> Result<Value> {
    if let Some(ex) = reply.get("exceptionDetails") {
        return Err(Error(exception_text(ex)));
    }
    match reply.pointer("/result/value") {
        Some(Value::String(s)) => serde_json::from_str(s).map_err(|e| Error(e.to_string())),
        // `JSON.stringify` of a function or a symbol is `undefined`.
        _ => Ok(Value::Null),
    }
}

/// The message of a thrown value, close to what WebKit reports on macOS:
/// `Error: boom` for errors (first line of the stack-bearing description),
/// the value itself for thrown primitives.
pub(crate) fn exception_text(ex: &Value) -> String {
    if let Some(exc) = ex.get("exception") {
        if let Some(desc) = exc.get("description").and_then(Value::as_str) {
            if exc.get("subtype").and_then(Value::as_str) == Some("error") {
                return desc.lines().next().unwrap_or(desc).to_owned();
            }
            return desc.to_owned();
        }
        if let Some(v) = exc.get("value") {
            return match v {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
        }
    }
    ex.get("text").and_then(Value::as_str).unwrap_or("script error").to_owned()
}

/// A CDP error reply (`{"code": -32000, "message": "..."}`), or the raw text.
pub(crate) fn protocol_error(raw: &str) -> String {
    serde_json::from_str::<Value>(raw)
        .ok()
        .and_then(|v| v.get("message").and_then(Value::as_str).map(str::to_owned))
        .unwrap_or_else(|| if raw.is_empty() { "DevTools call failed".into() } else { raw.to_owned() })
}

// ── Console ─────────────────────────────────────────────────────────────────

/// `Runtime.consoleAPICalled` / `Runtime.exceptionThrown` as a console line,
/// with the levels and text format the injected script uses on macOS.
pub(crate) fn console_message(method: &str, params: &Value) -> Option<ConsoleMessage> {
    match method {
        "Runtime.consoleAPICalled" => {
            let level = match params.get("type").and_then(Value::as_str).unwrap_or("log") {
                "warning" => "warn",
                "error" | "assert" => "error",
                "info" => "info",
                "debug" => "debug",
                _ => "log",
            };
            let args = params.get("args").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
            let text = args.iter().map(remote_object_text).collect::<Vec<_>>().join(" ");
            Some(ConsoleMessage { level: level.into(), text, url: None, line: None, ts: now_ms() })
        }
        "Runtime.exceptionThrown" => {
            let ex = params.get("exceptionDetails")?;
            let mut text = exception_text(ex);
            if ex.get("text").and_then(Value::as_str).is_some_and(|t| t.contains("(in promise)")) {
                text = format!("Unhandled rejection: {text}");
            }
            let url = ex.get("url").and_then(Value::as_str).filter(|u| !u.is_empty()).map(str::to_owned);
            // CDP lines are 0-based; `ErrorEvent.lineno` is 1-based.
            let line = url.as_ref().map(|_| ex.get("lineNumber").and_then(Value::as_u64).unwrap_or(0) as u32 + 1);
            // `exception`, as the injected script on macOS reports page errors.
            Some(ConsoleMessage { level: "exception".into(), text, url, line, ts: now_ms() })
        }
        _ => None,
    }
}

/// One console argument: strings as is, errors by their stack, the rest as
/// JSON when CDP sent a value, else its description.
fn remote_object_text(o: &Value) -> String {
    match o.get("value") {
        Some(Value::String(s)) => return s.clone(),
        Some(v) if o.get("type").and_then(Value::as_str) != Some("object") || !v.is_null() => return v.to_string(),
        _ => {}
    }
    if let Some(u) = o.get("unserializableValue").and_then(Value::as_str) {
        return u.to_owned();
    }
    if o.get("type").and_then(Value::as_str) == Some("undefined") {
        return "undefined".into();
    }
    if o.get("subtype").and_then(Value::as_str) == Some("null") {
        return "null".into();
    }
    if o.get("subtype").and_then(Value::as_str) != Some("error") {
        if let Some(preview) = o.get("preview") {
            return preview_text(preview);
        }
    }
    o.get("description").and_then(Value::as_str).unwrap_or_default().to_owned()
}

/// An `ObjectPreview` as compact JSON-ish text (`{"a":1}`, `[1,2]`).
fn preview_text(p: &Value) -> String {
    let props = p.get("properties").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[]);
    let val = |prop: &Value| {
        let v = prop.get("value").and_then(Value::as_str).unwrap_or_default();
        if prop.get("type").and_then(Value::as_str) == Some("string") { Value::from(v).to_string() } else { v.to_owned() }
    };
    let more = if p.get("overflow").and_then(Value::as_bool) == Some(true) { ",…" } else { "" };
    if p.get("subtype").and_then(Value::as_str) == Some("array") {
        let items: Vec<_> = props.iter().map(val).collect();
        format!("[{}{more}]", items.join(","))
    } else {
        let items: Vec<_> = props
            .iter()
            .map(|prop| format!("{}:{}", Value::from(prop.get("name").and_then(Value::as_str).unwrap_or_default()), val(prop)))
            .collect();
        format!("{{{}{more}}}", items.join(","))
    }
}

// ── Network ─────────────────────────────────────────────────────────────────

/// Requests built from `Network.*` events, one row per request (a redirect
/// closes its row and opens a new one, like WebKit's resource loads).
#[derive(Default)]
pub(crate) struct NetworkLog {
    pub rows: Vec<NetworkRequest>,
    /// CDP `requestId` → index of its current row.
    by_id: HashMap<String, usize>,
    next_id: u64,
}

impl NetworkLog {
    pub fn apply(&mut self, method: &str, p: &Value) {
        let Some(rid) = p.get("requestId").and_then(Value::as_str) else { return };
        match method {
            "Network.requestWillBeSent" => {
                if let Some(redirect) = p.get("redirectResponse") {
                    self.with(rid, |r| {
                        r.status = redirect.get("status").and_then(Value::as_i64);
                        r.mime_type = mime(redirect);
                        r.finished = true;
                        r.end_ts = Some(now_ms());
                    });
                }
                self.next_id += 1;
                let req = p.get("request");
                let s = |k: &str| req.and_then(|r| r.get(k)).and_then(Value::as_str).map(str::to_owned);
                let mut url = s("url").unwrap_or_default();
                if let Some(frag) = s("urlFragment") {
                    url.push_str(&frag);
                }
                self.rows.push(NetworkRequest {
                    id: self.next_id,
                    method: s("method").unwrap_or_else(|| "GET".into()),
                    url,
                    resource_type: resource_type(p.get("type").and_then(Value::as_str).unwrap_or("Other")).into(),
                    ts: now_ms(),
                    ..Default::default()
                });
                self.by_id.insert(rid.to_owned(), self.rows.len() - 1);
            }
            "Network.requestServedFromCache" => self.with(rid, |r| r.from_cache = true),
            "Network.responseReceived" => {
                let Some(resp) = p.get("response") else { return };
                let cached = ["fromDiskCache", "fromPrefetchCache", "fromServiceWorker"]
                    .iter()
                    .any(|k| resp.get(*k).and_then(Value::as_bool) == Some(true));
                let kind = p.get("type").and_then(Value::as_str).map(resource_type);
                self.with(rid, |r| {
                    r.status = resp.get("status").and_then(Value::as_i64);
                    r.mime_type = mime(resp);
                    r.from_cache |= cached;
                    if let Some(k) = kind {
                        r.resource_type = k.into();
                    }
                });
            }
            "Network.loadingFinished" => self.with(rid, |r| {
                r.finished = true;
                r.end_ts = Some(now_ms());
            }),
            "Network.loadingFailed" => {
                let canceled = p.get("canceled").and_then(Value::as_bool) == Some(true);
                let text = p.get("errorText").and_then(Value::as_str).unwrap_or("failed");
                let err = if canceled && text.is_empty() { "canceled".to_owned() } else { text.to_owned() };
                self.with(rid, |r| {
                    r.error = Some(err);
                    r.finished = true;
                    r.end_ts = Some(now_ms());
                });
            }
            _ => {}
        }
    }

    fn with(&mut self, rid: &str, f: impl FnOnce(&mut NetworkRequest)) {
        if let Some(r) = self.by_id.get(rid).and_then(|&i| self.rows.get_mut(i)) {
            f(r);
        }
    }
}

fn mime(resp: &Value) -> Option<String> {
    resp.get("mimeType").and_then(Value::as_str).filter(|m| !m.is_empty()).map(str::to_owned)
}

/// CDP `Network.ResourceType`, renamed where WebKit's names (used by the
/// macOS backend) differ.
pub(crate) fn resource_type(t: &str) -> &str {
    match t {
        "XHR" => "XMLHTTPRequest",
        "CSPViolationReport" => "CSPReport",
        "Manifest" => "ApplicationManifest",
        other => other,
    }
}

// ── Input ───────────────────────────────────────────────────────────────────

/// Move, press and release the left button at viewport CSS px `(x, y)`.
pub(crate) fn click_commands(x: f64, y: f64) -> Vec<Command> {
    click_commands_with(x, y, MouseButton::Left, false)
}

/// Any button; `double` adds a second press/release with `clickCount: 2`.
pub(crate) fn click_commands_with(x: f64, y: f64, button: MouseButton, double: bool) -> Vec<Command> {
    let (name, mask) = match button {
        MouseButton::Left => ("left", 1),
        MouseButton::Right => ("right", 2),
        MouseButton::Middle => ("middle", 4),
    };
    let ev = |kind: &str, buttons: u8, count: u8| {
        json!({ "type": kind, "x": x, "y": y, "button": name, "buttons": buttons, "clickCount": count })
    };
    let mut cmds = vec![move_command(x, y)];
    for count in 1..=if double { 2 } else { 1 } {
        cmds.push(("Input.dispatchMouseEvent", ev("mousePressed", mask, count)));
        cmds.push(("Input.dispatchMouseEvent", ev("mouseReleased", 0, count)));
    }
    cmds
}

/// The pointer moving to `(x, y)`: hover.
pub(crate) fn move_command(x: f64, y: f64) -> Command {
    ("Input.dispatchMouseEvent", json!({ "type": "mouseMoved", "x": x, "y": y }))
}

/// CDP `modifiers` bit field.
pub(crate) fn modifier_bits(m: Modifiers) -> u32 {
    (m.alt as u32) | (m.control as u32) << 1 | (m.meta as u32) << 2 | (m.shift as u32) << 3
}

struct Key {
    key: &'static str,
    code: &'static str,
    vk: u32,
    text: Option<&'static str>,
}

const NAMED: &[Key] = &[
    Key { key: "Enter", code: "Enter", vk: 13, text: Some("\r") },
    Key { key: "Tab", code: "Tab", vk: 9, text: None },
    Key { key: "Backspace", code: "Backspace", vk: 8, text: None },
    Key { key: "Delete", code: "Delete", vk: 46, text: None },
    Key { key: "Escape", code: "Escape", vk: 27, text: None },
    Key { key: "ArrowLeft", code: "ArrowLeft", vk: 37, text: None },
    Key { key: "ArrowUp", code: "ArrowUp", vk: 38, text: None },
    Key { key: "ArrowRight", code: "ArrowRight", vk: 39, text: None },
    Key { key: "ArrowDown", code: "ArrowDown", vk: 40, text: None },
    Key { key: "Home", code: "Home", vk: 36, text: None },
    Key { key: "End", code: "End", vk: 35, text: None },
    Key { key: "PageUp", code: "PageUp", vk: 33, text: None },
    Key { key: "PageDown", code: "PageDown", vk: 34, text: None },
];

const SHIFT: u32 = 8;

fn key_pair(key: &str, code: &str, vk: u32, text: Option<&str>, modifiers: u32) -> Vec<Command> {
    let mut down = json!({
        "type": if text.is_some() { "keyDown" } else { "rawKeyDown" },
        "key": key,
        "windowsVirtualKeyCode": vk,
        "nativeVirtualKeyCode": vk,
        "modifiers": modifiers,
    });
    if !code.is_empty() {
        down["code"] = code.into();
    }
    if let Some(t) = text {
        down["text"] = t.into();
        down["unmodifiedText"] = t.into();
    }
    let mut up = json!({
        "type": "keyUp",
        "key": key,
        "windowsVirtualKeyCode": vk,
        "nativeVirtualKeyCode": vk,
        "modifiers": modifiers,
    });
    if !code.is_empty() {
        up["code"] = code.into();
    }
    vec![("Input.dispatchKeyEvent", down), ("Input.dispatchKeyEvent", up)]
}

/// The events for one typed character. ASCII gets a full key down/up pair
/// (so `keydown` / `keypress` / `input` / `keyup` all fire, trusted); other
/// characters have no key on a US layout and go through `Input.insertText`.
pub(crate) fn char_commands(ch: char) -> Vec<Command> {
    let s = ch.to_string();
    match ch {
        '\n' | '\r' => key_pair("Enter", "Enter", 13, Some("\r"), 0),
        '\t' => key_pair("Tab", "Tab", 9, None, 0),
        ' ' => key_pair(" ", "Space", 32, Some(" "), 0),
        'a'..='z' => {
            let code = format!("Key{}", ch.to_ascii_uppercase());
            key_pair(&s, &code, ch.to_ascii_uppercase() as u32, Some(&s), 0)
        }
        'A'..='Z' => key_pair(&s, &format!("Key{ch}"), ch as u32, Some(&s), SHIFT),
        '0'..='9' => key_pair(&s, &format!("Digit{ch}"), ch as u32, Some(&s), 0),
        c if c.is_ascii_graphic() => key_pair(&s, "", 0, Some(&s), 0),
        _ => vec![("Input.insertText", json!({ "text": s }))],
    }
}

/// `press_key` with modifiers held. With Control, Alt or Meta down the key
/// produces no text, as on a real keyboard, so `Control+a` selects instead of
/// typing an `a`.
pub(crate) fn key_commands_with(name: &str, mods: Modifiers) -> Result<Vec<Command>> {
    let mut cmds = key_commands(name)?;
    let bits = modifier_bits(mods);
    if bits == 0 {
        return Ok(cmds);
    }
    let chord = mods.control || mods.alt || mods.meta;
    for (method, p) in &mut cmds {
        if *method != "Input.dispatchKeyEvent" {
            continue;
        }
        p["modifiers"] = (p["modifiers"].as_u64().unwrap_or(0) as u32 | bits).into();
        if chord {
            if let Some(o) = p.as_object_mut() {
                o.remove("text");
                o.remove("unmodifiedText");
            }
            if p["type"] == "keyDown" {
                p["type"] = "rawKeyDown".into();
            }
        }
    }
    // `insertText` (non-ASCII) cannot carry modifiers; a chord on it is a no-op key.
    cmds.retain(|(m, _)| !(chord && *m == "Input.insertText"));
    Ok(cmds)
}

/// The events for `press_key`: a name from [`crate::KEYS`] or one character.
pub(crate) fn key_commands(name: &str) -> Result<Vec<Command>> {
    if name == "Space" {
        return Ok(char_commands(' '));
    }
    if let Some(k) = NAMED.iter().find(|k| k.key == name) {
        return Ok(key_pair(k.key, k.code, k.vk, k.text, 0));
    }
    let mut chars = name.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => Ok(char_commands(c)),
        _ => Err(Error(format!("unknown key: {name}"))),
    }
}

// ── Misc ────────────────────────────────────────────────────────────────────

/// Whether `url` has a scheme (`https:`, `about:`, `file:` ...). WebView2's
/// `Navigate` rejects anything else, and the call may be queued, so check
/// up front to fail like the macOS backend does.
pub(crate) fn has_scheme(url: &str) -> bool {
    let Some((scheme, _)) = url.split_once(':') else { return false };
    let mut c = scheme.chars();
    c.next().is_some_and(|f| f.is_ascii_alphabetic())
        && c.all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '-' | '.'))
}

/// A rect in points → physical pixels (`left, top, right, bottom`) at `scale`
/// (`dpi / 96`), which is what `ICoreWebView2Controller::SetBounds` takes.
pub(crate) fn to_pixels(r: crate::Rect, scale: f64) -> (i32, i32, i32, i32) {
    let px = |v: f64| (v * scale).round() as i32;
    let (l, t) = (px(r.x), px(r.y));
    (l, t, l + px(r.width.max(0.)), t + px(r.height.max(0.)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluate_wraps_like_macos() {
        let (m, p) = evaluate_command("return 1 + 1;");
        assert_eq!(m, "Runtime.evaluate");
        let e = p["expression"].as_str().unwrap();
        assert!(e.contains("JSON.stringify((await (async () => {\nreturn 1 + 1;\n})()) ?? null)"));
        assert_eq!(p["awaitPromise"], true);
        assert_eq!(p["returnByValue"], true);
    }

    #[test]
    fn evaluate_result_parses_json_string() {
        let r = json!({ "result": { "type": "string", "value": "{\"a\":[1,2]}" } });
        assert_eq!(evaluate_result(&r).unwrap(), json!({ "a": [1, 2] }));
        let r = json!({ "result": { "type": "string", "value": "null" } });
        assert_eq!(evaluate_result(&r).unwrap(), Value::Null);
        let r = json!({ "result": { "type": "undefined" } });
        assert_eq!(evaluate_result(&r).unwrap(), Value::Null);
    }

    #[test]
    fn evaluate_result_reports_errors() {
        let r = json!({ "result": {}, "exceptionDetails": { "text": "Uncaught", "exception": {
            "type": "object", "subtype": "error", "description": "Error: boom\n    at <anonymous>:2:7" } } });
        assert_eq!(evaluate_result(&r).unwrap_err().0, "Error: boom");
        let r = json!({ "exceptionDetails": { "text": "Uncaught", "exception": { "type": "string", "value": "nope" } } });
        assert_eq!(evaluate_result(&r).unwrap_err().0, "nope");
        let r = json!({ "exceptionDetails": { "text": "Uncaught SyntaxError" } });
        assert_eq!(evaluate_result(&r).unwrap_err().0, "Uncaught SyntaxError");
    }

    #[test]
    fn protocol_error_message() {
        assert_eq!(protocol_error(r#"{"code":-32601,"message":"'X.y' wasn't found"}"#), "'X.y' wasn't found");
        assert_eq!(protocol_error("weird"), "weird");
        assert_eq!(protocol_error(""), "DevTools call failed");
    }

    #[test]
    fn console_api_called() {
        let p = json!({ "type": "warning", "args": [
            { "type": "string", "value": "hi" },
            { "type": "number", "value": 3, "description": "3" },
            { "type": "object", "className": "Object", "description": "Object",
              "preview": { "type": "object", "overflow": false, "properties": [
                { "name": "a", "type": "number", "value": "1" }, { "name": "b", "type": "string", "value": "x" } ] } },
            { "type": "object", "subtype": "array", "description": "Array(2)",
              "preview": { "type": "object", "subtype": "array", "overflow": false, "properties": [
                { "name": "0", "type": "number", "value": "1" }, { "name": "1", "type": "number", "value": "2" } ] } },
            { "type": "undefined" },
            { "type": "object", "subtype": "null", "value": null },
            { "type": "number", "unserializableValue": "NaN", "description": "NaN" },
        ] });
        let m = console_message("Runtime.consoleAPICalled", &p).unwrap();
        assert_eq!(m.level, "warn");
        assert_eq!(m.text, r#"hi 3 {"a":1,"b":"x"} [1,2] undefined null NaN"#);
    }

    #[test]
    fn console_error_object_uses_stack() {
        let p = json!({ "type": "error", "args": [
            { "type": "object", "subtype": "error", "className": "Error", "description": "Error: x\n    at f" } ] });
        let m = console_message("Runtime.consoleAPICalled", &p).unwrap();
        assert_eq!((m.level.as_str(), m.text.as_str()), ("error", "Error: x\n    at f"));
    }

    #[test]
    fn console_levels() {
        for (t, l) in [("log", "log"), ("info", "info"), ("debug", "debug"), ("error", "error"), ("table", "log")] {
            let m = console_message("Runtime.consoleAPICalled", &json!({ "type": t, "args": [] })).unwrap();
            assert_eq!(m.level, l);
        }
        assert!(console_message("Network.loadingFinished", &json!({})).is_none());
    }

    #[test]
    fn exception_thrown() {
        let p = json!({ "exceptionDetails": { "text": "Uncaught", "url": "https://x.test/a.js", "lineNumber": 4,
            "exception": { "type": "object", "subtype": "error", "description": "TypeError: bad\n    at a.js:5" } } });
        let m = console_message("Runtime.exceptionThrown", &p).unwrap();
        assert_eq!(m.level, "exception");
        assert_eq!(m.text, "TypeError: bad");
        assert_eq!((m.url.as_deref(), m.line), (Some("https://x.test/a.js"), Some(5)));
        let p = json!({ "exceptionDetails": { "text": "Uncaught (in promise)",
            "exception": { "type": "string", "value": "nope" } } });
        assert_eq!(console_message("Runtime.exceptionThrown", &p).unwrap().text, "Unhandled rejection: nope");
    }

    fn sent(id: &str, url: &str, kind: &str) -> Value {
        json!({ "requestId": id, "type": kind, "request": { "url": url, "method": "GET" } })
    }

    #[test]
    fn network_lifecycle() {
        let mut log = NetworkLog::default();
        log.apply("Network.requestWillBeSent", &sent("1", "https://x.test/", "Document"));
        log.apply("Network.requestWillBeSent", &json!({ "requestId": "2", "type": "XHR",
            "request": { "url": "https://x.test/api", "method": "POST" } }));
        log.apply("Network.responseReceived", &json!({ "requestId": "1", "type": "Document",
            "response": { "status": 200, "mimeType": "text/html", "fromDiskCache": false } }));
        log.apply("Network.loadingFinished", &json!({ "requestId": "1" }));
        log.apply("Network.loadingFailed", &json!({ "requestId": "2", "errorText": "net::ERR_FAILED", "canceled": false }));
        log.apply("Network.loadingFinished", &json!({ "requestId": "unknown" }));

        assert_eq!(log.rows.len(), 2);
        let (a, b) = (&log.rows[0], &log.rows[1]);
        assert_eq!((a.id, a.method.as_str(), a.resource_type.as_str()), (1, "GET", "Document"));
        assert_eq!((a.status, a.mime_type.as_deref(), a.finished, a.from_cache), (Some(200), Some("text/html"), true, false));
        assert_eq!((b.id, b.method.as_str(), b.resource_type.as_str()), (2, "POST", "XMLHTTPRequest"));
        assert_eq!((b.error.as_deref(), b.finished, b.status), (Some("net::ERR_FAILED"), true, None));
    }

    #[test]
    fn network_cache_hits() {
        let mut log = NetworkLog::default();
        log.apply("Network.requestWillBeSent", &sent("m", "https://x.test/a.css", "Stylesheet"));
        log.apply("Network.requestServedFromCache", &json!({ "requestId": "m" }));
        log.apply("Network.responseReceived", &json!({ "requestId": "m", "type": "Stylesheet",
            "response": { "status": 200, "mimeType": "text/css" } }));
        log.apply("Network.requestWillBeSent", &sent("d", "https://x.test/a.png", "Image"));
        log.apply("Network.responseReceived", &json!({ "requestId": "d", "type": "Image",
            "response": { "status": 200, "mimeType": "image/png", "fromDiskCache": true } }));
        assert!(log.rows.iter().all(|r| r.from_cache));
        assert_eq!(log.rows[0].status, Some(200));
    }

    #[test]
    fn network_redirect_splits_rows() {
        let mut log = NetworkLog::default();
        log.apply("Network.requestWillBeSent", &sent("1", "http://x.test/", "Document"));
        log.apply("Network.requestWillBeSent", &json!({ "requestId": "1", "type": "Document",
            "request": { "url": "https://x.test/", "method": "GET" },
            "redirectResponse": { "status": 301, "mimeType": "text/html" } }));
        log.apply("Network.responseReceived", &json!({ "requestId": "1", "response": { "status": 200, "mimeType": "text/html" } }));
        log.apply("Network.loadingFinished", &json!({ "requestId": "1" }));
        assert_eq!(log.rows.len(), 2);
        assert_eq!((log.rows[0].status, log.rows[0].finished), (Some(301), true));
        assert_eq!((log.rows[1].url.as_str(), log.rows[1].status, log.rows[1].finished), ("https://x.test/", Some(200), true));
    }

    #[test]
    fn resource_type_names_match_webkit() {
        assert_eq!(resource_type("XHR"), "XMLHTTPRequest");
        assert_eq!(resource_type("Fetch"), "Fetch");
        assert_eq!(resource_type("Manifest"), "ApplicationManifest");
    }

    #[test]
    fn double_right_click() {
        let c = click_commands_with(1.0, 2.0, MouseButton::Right, true);
        assert_eq!(c.len(), 5);
        assert_eq!((c[3].1["button"].as_str(), c[3].1["clickCount"].as_i64(), c[3].1["buttons"].as_i64()), (Some("right"), Some(2), Some(2)));
    }

    #[test]
    fn chords_drop_text() {
        let (m, k) = crate::parse_key_combo("Control+a");
        let c = key_commands_with(&k, m).unwrap();
        assert_eq!(c[0].1["type"], "rawKeyDown");
        assert_eq!(c[0].1["modifiers"], 2);
        assert!(c[0].1.get("text").is_none());
        let (m, k) = crate::parse_key_combo("Shift+Tab");
        assert_eq!(key_commands_with(&k, m).unwrap()[0].1["modifiers"], 8);
    }

    #[test]
    fn click_is_move_press_release() {
        let c = click_commands(10.5, 20.0);
        let kinds: Vec<_> = c.iter().map(|(_, p)| p["type"].as_str().unwrap()).collect();
        assert_eq!(kinds, ["mouseMoved", "mousePressed", "mouseReleased"]);
        assert!(c.iter().all(|(m, p)| *m == "Input.dispatchMouseEvent" && p["x"] == 10.5 && p["y"] == 20.0));
        assert_eq!((c[1].1["button"].as_str(), c[1].1["clickCount"].as_i64()), (Some("left"), Some(1)));
    }

    #[test]
    fn every_documented_key_maps() {
        for k in crate::KEYS {
            let c = key_commands(k).unwrap_or_else(|e| panic!("{k}: {e}"));
            assert_eq!(c.len(), 2, "{k}");
            assert_eq!(c[1].1["type"], "keyUp");
        }
        assert!(key_commands("Hyper").is_err());
    }

    #[test]
    fn named_key_params() {
        let c = key_commands("Enter").unwrap();
        assert_eq!(c[0].1["type"], "keyDown");
        assert_eq!(c[0].1["text"], "\r");
        assert_eq!(c[0].1["windowsVirtualKeyCode"], 13);
        let c = key_commands("ArrowLeft").unwrap();
        assert_eq!(c[0].1["type"], "rawKeyDown");
        assert_eq!((c[0].1["code"].as_str(), c[0].1["windowsVirtualKeyCode"].as_u64()), (Some("ArrowLeft"), Some(37)));
        assert!(c[0].1.get("text").is_none());
        let c = key_commands("Space").unwrap();
        assert_eq!((c[0].1["key"].as_str(), c[0].1["text"].as_str()), (Some(" "), Some(" ")));
    }

    #[test]
    fn char_params() {
        let c = char_commands('a');
        assert_eq!((c[0].1["code"].as_str(), c[0].1["windowsVirtualKeyCode"].as_u64()), (Some("KeyA"), Some(65)));
        let c = char_commands('Q');
        assert_eq!((c[0].1["key"].as_str(), c[0].1["modifiers"].as_u64()), (Some("Q"), Some(SHIFT as u64)));
        let c = char_commands('7');
        assert_eq!(c[0].1["code"], "Digit7");
        let c = char_commands('!');
        assert_eq!((c[0].1["text"].as_str(), c[0].1.get("code")), (Some("!"), None));
        let c = char_commands('é');
        assert_eq!(c, vec![("Input.insertText", json!({ "text": "é" }))]);
        assert_eq!(char_commands('\n')[0].1["key"], "Enter");
    }

    #[test]
    fn scheme_check() {
        assert!(has_scheme("https://example.com"));
        assert!(has_scheme("about:blank"));
        assert!(has_scheme("file:///C:/x.html"));
        assert!(!has_scheme("example.com"));
        assert!(!has_scheme("1http://x"));
        assert!(!has_scheme(""));
    }

    #[test]
    fn pixels_at_scale() {
        let r = crate::Rect { x: 10., y: 20., width: 100.4, height: 50. };
        assert_eq!(to_pixels(r, 1.0), (10, 20, 110, 70));
        assert_eq!(to_pixels(r, 1.5), (15, 30, 166, 105));
        let neg = crate::Rect { width: -5., ..r };
        assert_eq!(to_pixels(neg, 1.0), (10, 20, 10, 70));
    }
}
