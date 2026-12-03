//! `CODIBY_PERF=<session id | longest | synthetic:<n>>`: opens a thread and
//! measures how fast the window draws it.
//!
//! Every frame is drawn by hand (`Window::draw`: render, layout, prepaint and
//! paint, no GPU present) so the numbers don't depend on the display link,
//! which macOS slows down for windows that aren't in front. Phases:
//!
//! - first frame: from selecting the session to a drawn frame with its history;
//! - idle: 3 s without input (CPU and how many frames the app drew by itself),
//!   then 60 forced redraws, what any `cx.notify()` costs;
//! - scroll: top to bottom in equal steps, one frame per step at 120 Hz;
//! - stream: an assistant reply arriving at 30 tokens/s through the same
//!   `partial_text` path the bridge drives.
//!
//! `CODIBY_PERF_HISTORY=<n>` also pages up to `n` older messages of a real
//! session in from `GET /sessions/:id/messages` and prepends them, the way
//! scrolling up past the first page would. `CODIBY_PERF_STEP=<px>` sets the
//! scroll step. `CODIBY_PERF_OUT=<file>` writes the results as JSON.

use std::cell::Cell;
use std::time::{Duration, Instant};

use gpui_kit::*;
use serde_json::{Value, json};

use crate::api::{self, ChatMessage, Event};
use crate::app::CodibyApp;

thread_local! {
    static RENDERS: Cell<u64> = const { Cell::new(0) };
    static RENDER_NS: Cell<u64> = const { Cell::new(0) };
}

/// Times `CodibyApp::render` (element construction only).
pub struct RenderTimer(Instant);

impl RenderTimer {
    pub fn start() -> Self {
        Self(Instant::now())
    }
}

impl Drop for RenderTimer {
    fn drop(&mut self) {
        RENDERS.with(|r| r.set(r.get() + 1));
        RENDER_NS.with(|r| r.set(r.get() + self.0.elapsed().as_nanos() as u64));
    }
}

fn renders() -> u64 {
    RENDERS.with(Cell::get)
}

fn render_ns() -> u64 {
    RENDER_NS.with(Cell::get)
}

/// User + system CPU time of this process.
fn cpu_time() -> Duration {
    let mut ru: libc::rusage = unsafe { std::mem::zeroed() };
    unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut ru) };
    let tv = |t: libc::timeval| Duration::from_secs(t.tv_sec as u64) + Duration::from_micros(t.tv_usec as u64);
    tv(ru.ru_utime) + tv(ru.ru_stime)
}

/// Resident set size in MB, from `ps` (what Activity Monitor's "Memory" tracks closely enough).
fn rss_mb() -> f64 {
    let out = std::process::Command::new("ps").args(["-o", "rss=", "-p", &std::process::id().to_string()]).output();
    out.ok().and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<f64>().ok()).map(|kb| kb / 1024.).unwrap_or(0.)
}

#[derive(Default)]
struct Phase {
    frames: Vec<f64>,
    render: Vec<f64>,
    cpu_pct: f64,
    wall_s: f64,
    rss_mb: f64,
    extra: Vec<(&'static str, Value)>,
}

fn pct(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.;
    }
    let i = ((sorted.len() as f64 - 1.) * p).round() as usize;
    sorted[i]
}

impl Phase {
    fn json(&self) -> Value {
        let mut f = self.frames.clone();
        f.sort_by(f64::total_cmp);
        let mut r = self.render.clone();
        r.sort_by(f64::total_cmp);
        let mut v = json!({
            "frames": f.len(),
            "p50_ms": pct(&f, 0.5),
            "p95_ms": pct(&f, 0.95),
            "max_ms": f.last().copied().unwrap_or(0.),
            "render_p50_ms": pct(&r, 0.5),
            "render_p95_ms": pct(&r, 0.95),
            "cpu_pct": self.cpu_pct,
            "wall_s": self.wall_s,
            "rss_mb": self.rss_mb,
        });
        for (k, x) in &self.extra {
            v[*k] = x.clone();
        }
        v
    }
}

/// One hand-drawn frame after a `cx.notify()` of the app, which is what an
/// event, a hover or a scroll step costs: (draw ms, of which
/// `CodibyApp::render` ms).
fn draw(view: &Entity<CodibyApp>, window: AnyWindowHandle, cx: &mut AsyncApp) -> (f64, f64) {
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |_, cx| cx.notify());
        let r0 = render_ns();
        let t = Instant::now();
        window.draw(cx).clear(cx);
        let ms = t.elapsed().as_secs_f64() * 1000.;
        (ms, (render_ns() - r0) as f64 / 1e6)
    })
    .unwrap_or((0., 0.))
}

/// Same as `draw`, plus Metal offscreen rasterization (`render_to_image`) so
/// GPU fill-rate costs (gradients, blurred shadows) show up in the timing.
fn draw_with_gpu(view: &Entity<CodibyApp>, window: AnyWindowHandle, cx: &mut AsyncApp) -> (f64, f64, f64) {
    cx.update_window(window, |_, window, cx| {
        view.update(cx, |_, cx| cx.notify());
        let r0 = render_ns();
        let t = Instant::now();
        window.draw(cx).clear(cx);
        let draw_ms = t.elapsed().as_secs_f64() * 1000.;
        let render_ms = (render_ns() - r0) as f64 / 1e6;
        let tg = Instant::now();
        let _ = window.render_to_image();
        let gpu_ms = tg.elapsed().as_secs_f64() * 1000.;
        (draw_ms, render_ms, gpu_ms)
    })
    .unwrap_or((0., 0., 0.))
}

pub fn run_nav(view: Entity<CodibyApp>, window: AnyWindowHandle, target: String, cx: &mut App) {
    cx.spawn(async move |cx| {
        let ex = cx.background_executor().clone();
        let timer = |ms: u64| ex.timer(Duration::from_millis(ms));
        timer(2500).await;

        let vp = cx
            .update_window(window, |_, window, _| {
                let s = window.viewport_size();
                let scale = window.scale_factor();
                (f32::from(s.width), f32::from(s.height), scale)
            })
            .unwrap_or((0., 0., 1.));

        if target == "board" {
            let _ = cx.update(|cx| {
                view.update(cx, |v, cx| {
                    v.nav = crate::model::NavView::Board;
                    cx.notify();
                })
            });
            timer(2000).await;
        } else if target == "inbox" {
            let _ = cx.update(|cx| view.update(cx, |v, cx| v.open_nav("inbox", cx)));
            timer(2000).await;
        }

        let stats = cx.update(|cx| {
            let app = view.read(cx);
            let open_sessions = app.sessions.iter().filter(|s| s.status == "open").count();
            let inline_msgs = app
                .inbox
                .inline_session
                .as_ref()
                .and_then(|sid| app.chats.get(sid))
                .map(|c| c.messages.len())
                .unwrap_or(0);
            json!({
                "sessions": app.sessions.len(),
                "open_sessions": open_sessions,
                "inbox_items": app.inbox.items.len(),
                "inbox_count": app.inbox_count(),
                "inbox_inline_msgs": inline_msgs,
                "viewport": [vp.0, vp.1],
                "scale": vp.2,
                "debug_assertions": cfg!(debug_assertions),
            })
        });

        // Warmup
        for _ in 0..3 {
            draw(&view, window, cx);
        }

        // Measure 30 CPU frames (Window::draw)
        let mut draws = Vec::with_capacity(30);
        let mut rends = Vec::with_capacity(30);
        for _ in 0..30 {
            let (d, r) = draw(&view, window, cx);
            draws.push(d);
            rends.push(r);
        }
        draws.sort_by(f64::total_cmp);
        rends.sort_by(f64::total_cmp);

        // Measure 15 CPU+GPU frames (Window::draw + Metal render_to_image)
        let mut gpus = Vec::with_capacity(15);
        for _ in 0..15 {
            let (_, _, g) = draw_with_gpu(&view, window, cx);
            gpus.push(g);
        }
        gpus.sort_by(f64::total_cmp);

        let report = json!({
            "target": target,
            "stats": stats,
            "draw_p50_ms": pct(&draws, 0.5),
            "draw_p95_ms": pct(&draws, 0.95),
            "draw_max_ms": draws.last().copied().unwrap_or(0.),
            "render_p50_ms": pct(&rends, 0.5),
            "render_p95_ms": pct(&rends, 0.95),
            "gpu_p50_ms": pct(&gpus, 0.5),
            "gpu_p95_ms": pct(&gpus, 0.95),
            "gpu_max_ms": gpus.last().copied().unwrap_or(0.),
            "rss_mb": rss_mb(),
        });
        eprintln!("perf-nav: {}", serde_json::to_string(&report).unwrap_or_default());
        let _ = cx.update(|cx| cx.quit());
    })
    .detach();
}

/// Measures `f` as a phase: CPU share over its wall time, frames it drew.
async fn phase<F, Fut>(f: F) -> Phase
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Phase>,
{
    let (c0, t0) = (cpu_time(), Instant::now());
    let mut p = f().await;
    let wall = t0.elapsed();
    p.wall_s = wall.as_secs_f64();
    p.cpu_pct = (cpu_time() - c0).as_secs_f64() / wall.as_secs_f64() * 100.;
    p.rss_mb = rss_mb();
    p
}

pub fn run(view: Entity<CodibyApp>, window: AnyWindowHandle, target: String, cx: &mut App) {
    if matches!(target.as_str(), "board" | "inbox" | "chat") {
        return run_nav(view, window, target, cx);
    }
    cx.spawn(async move |cx| {
        let ex = cx.background_executor().clone();
        let timer = |ms: u64| ex.timer(Duration::from_millis(ms));
        timer(2500).await;
        let mut report = json!({"target": target});

        // ── Load ────────────────────────────────────────────────────────
        let session: String;
        let mut t0 = Instant::now();
        let data_ms;
        if let Some(n) = target.strip_prefix("synthetic:") {
            let n: usize = n.parse().unwrap_or(500);
            let messages = synthetic(n);
            session = "perf-synthetic".into();
            let _ = cx.update(|cx| {
                view.update(cx, |app, cx| {
                    app.chats.insert(session.clone(), crate::app::Chat { messages, loaded: true, ..Default::default() });
                    app.active = Some(session.clone());
                    app.nav = crate::model::NavView::Sessions;
                    app.chat_loaded(&session);
                    cx.notify();
                })
            });
            data_ms = t0.elapsed().as_secs_f64() * 1000.;
        } else {
            let id = if target == "longest" {
                match cx.update(|cx| longest_open_session(view.read(cx))) {
                    Some(id) => id,
                    None => {
                        eprintln!("perf: no open session found");
                        let _ = cx.update(|cx| cx.quit());
                        return;
                    }
                }
            } else {
                target.clone()
            };
            session = id.clone();
            t0 = Instant::now();
            let _ = cx.update(|cx| view.update(cx, |v, cx| v.open_session(id.clone(), cx)));
            loop {
                let loaded = cx.update(|cx| view.read(cx).chats.get(&id).is_some_and(|c| c.loaded));
                if loaded || t0.elapsed() > Duration::from_secs(30) {
                    break;
                }
                timer(2).await;
            }
            data_ms = t0.elapsed().as_secs_f64() * 1000.;
        }
        let (first_ms, first_render) = draw(&view, window, cx);
        let first_total = t0.elapsed().as_secs_f64() * 1000.;
        let (msgs, name) = cx.update(|cx| {
            let app = view.read(cx);
            let n = app.chats.get(&session).map(|c| c.messages.len()).unwrap_or(0);
            let name = app.sessions.iter().find(|s| s.id == session).map(|s| s.name.clone()).unwrap_or_default();
            (n, name)
        });
        eprintln!("perf: {session} ({name}), {msgs} messages; data {data_ms:.0} ms, first frame {first_ms:.1} ms, select→frame {first_total:.0} ms");
        report["session"] = json!(session);
        report["name"] = json!(name);
        report["messages"] = json!(msgs);
        report["first_frame"] = json!({"data_ms": data_ms, "draw_ms": first_ms, "render_ms": first_render, "select_to_frame_ms": first_total});

        // Older pages, prepended.
        if let Some(want) = std::env::var("CODIBY_PERF_HISTORY").ok().and_then(|n| n.parse::<usize>().ok()) {
            let sid = session.clone();
            let have: Vec<ChatMessage> = cx.update(|cx| view.read(cx).chats.get(&sid).map(|c| c.messages.clone()).unwrap_or_default());
            let older = ex.spawn(async move { fetch_older(&sid, &have, want) }).await;
            let n = older.len();
            let _ = cx.update(|cx| {
                view.update(cx, |app, cx| {
                    if let Some(c) = app.chats.get_mut(&session) {
                        let mut all = older;
                        all.append(&mut c.messages);
                        c.messages = all;
                    }
                    app.chat_prepended(&session, n);
                    cx.notify();
                })
            });
            let (ms, _) = draw(&view, window, cx);
            let total = cx.update(|cx| view.read(cx).chats.get(&session).map(|c| c.messages.len()).unwrap_or(0));
            eprintln!("perf: prepended {n} older messages ({total} total), frame {ms:.1} ms");
            report["messages"] = json!(total);
            report["prepend"] = json!({"messages": n, "draw_ms": ms});
        }

        // Warm caches the way a few seconds of looking at the thread would.
        for _ in 0..3 {
            draw(&view, window, cx);
        }

        // ── Idle ────────────────────────────────────────────────────────
        let r0 = renders();
        let idle = phase(|| async {
            timer(3000).await;
            Phase::default()
        })
        .await;
        let idle_renders = renders() - r0;
        let mut idle = idle;
        idle.extra.push(("self_renders", json!(idle_renders)));
        let forced = phase(|| async {
            let mut p = Phase::default();
            // `CODIBY_PERF_IDLE_FRAMES` stretches this out to profile it.
            let n = std::env::var("CODIBY_PERF_IDLE_FRAMES").ok().and_then(|v| v.parse().ok()).unwrap_or(60);
            for _ in 0..n {
                let (ms, r) = draw(&view, window, cx);
                p.frames.push(ms);
                p.render.push(r);
                timer(30).await;
            }
            p
        })
        .await;
        idle.frames = forced.frames;
        idle.render = forced.render;
        idle.rss_mb = rss_mb();
        report["idle"] = idle.json();
        eprintln!("perf: idle {}", report["idle"]);

        // ── Scroll ──────────────────────────────────────────────────────
        let _ = cx.update(|cx| view.update(cx, |app, _| app.perf_scroll_top()));
        draw(&view, window, cx);
        draw(&view, window, cx);
        let scroll = phase(|| async {
            let mut p = Phase::default();
            // At most 400 frames from top to bottom, at least 40 px a step.
            let height = cx.update(|cx| view.read(cx).perf_scroll_height());
            // `CODIBY_PERF_STEP` pins the step, to compare runs whose
            // total height is known differently (a virtualized list only
            // knows the rows it has measured).
            let step = std::env::var("CODIBY_PERF_STEP").ok().and_then(|v| v.parse().ok()).unwrap_or((height / 400.).max(40.));
            let start = Instant::now();
            for _ in 0..2000 {
                let at_end = cx.update(|cx| view.update(cx, |app, _| app.perf_scroll_by(step)));
                let (ms, r) = draw(&view, window, cx);
                p.frames.push(ms);
                p.render.push(r);
                if at_end || start.elapsed() > Duration::from_secs(120) {
                    break;
                }
                // 120 Hz cadence; a slow frame just runs late.
                let left = 8.33 - ms;
                if left > 0.5 {
                    timer(left as u64).await;
                }
            }
            p.extra.push(("step_px", json!(step)));
            p.extra.push(("height_px", json!(height)));
            p
        })
        .await;
        report["scroll"] = scroll.json();
        eprintln!("perf: scroll {}", report["scroll"]);

        // ── Stream ──────────────────────────────────────────────────────
        let _ = cx.update(|cx| view.update(cx, |app, _| app.perf_scroll_bottom()));
        draw(&view, window, cx);
        let tokens = stream_tokens();
        let sid = session.clone();
        let stream = phase(|| async {
            let mut p = Phase::default();
            let mut text = String::new();
            let _ = cx.update(|cx| {
                view.update(cx, |app, cx| app.on_event(Event::Status { session_id: sid.clone(), status: "streaming".into(), has_queued: false }, cx))
            });
            let start = Instant::now();
            for tok in tokens.iter().take(240) {
                if start.elapsed() > Duration::from_secs(60) {
                    break;
                }
                text.push_str(tok);
                let ev = Event::PartialText { session_id: sid.clone(), text: text.clone() };
                let _ = cx.update(|cx| view.update(cx, |app, cx| app.on_event(ev, cx)));
                let (ms, r) = draw(&view, window, cx);
                p.frames.push(ms);
                p.render.push(r);
                let left = 33.3 - ms;
                if left > 0.5 {
                    timer(left as u64).await;
                }
            }
            p.extra.push(("chars", json!(text.len())));
            p
        })
        .await;
        report["stream"] = stream.json();
        eprintln!("perf: stream {}", report["stream"]);

        report["rss_mb"] = json!(rss_mb());
        print_table(&report);
        if let Ok(out) = std::env::var("CODIBY_PERF_OUT") {
            let _ = std::fs::write(&out, serde_json::to_string_pretty(&report).unwrap_or_default());
            eprintln!("perf: wrote {out}");
        }
        // Leave the session as the user had it; the bridge only saw a subscribe.
        let _ = cx.update(|cx| cx.quit());
    })
    .detach();
}

fn print_table(r: &Value) {
    eprintln!(
        "perf: {} msgs | first frame {:.1} ms (select→frame {:.0} ms) | RSS {:.0} MB",
        r["messages"], r["first_frame"]["draw_ms"].as_f64().unwrap_or(0.), r["first_frame"]["select_to_frame_ms"].as_f64().unwrap_or(0.),
        r["rss_mb"].as_f64().unwrap_or(0.)
    );
    eprintln!("perf: {:<7} {:>7} {:>7} {:>7} {:>9} {:>7}", "phase", "p50", "p95", "max", "render50", "cpu%");
    for k in ["idle", "scroll", "stream"] {
        let p = &r[k];
        let f = |x: &str| p[x].as_f64().unwrap_or(0.);
        eprintln!(
            "perf: {:<7} {:>7.2} {:>7.2} {:>7.2} {:>9.2} {:>7.1}",
            k,
            f("p50_ms"),
            f("p95_ms"),
            f("max_ms"),
            f("render_p50_ms"),
            f("cpu_pct")
        );
    }
}

/// The open session with the longest history on disk (read-only: counts
/// lines of `~/.codiby/ui-sessions/<id>/messages.jsonl`).
fn longest_open_session(app: &CodibyApp) -> Option<String> {
    let home = std::env::var("HOME").ok()?;
    app.sessions
        .iter()
        .filter(|s| s.status != "archived" && s.remote_id.is_none())
        .map(|s| {
            let path = format!("{home}/.codiby/ui-sessions/{}/messages.jsonl", s.id);
            let n = std::fs::read(&path).map(|b| b.iter().filter(|c| **c == b'\n').count()).unwrap_or(0);
            (n, s.id.clone())
        })
        .max()
        .map(|(_, id)| id)
}

/// Pages older messages in, newest page first, until `want` are gathered.
fn fetch_older(session: &str, have: &[ChatMessage], want: usize) -> Vec<ChatMessage> {
    let port = api::server_port();
    let first_seq = |v: &[Value]| v.iter().filter_map(|m| m.get("seq").and_then(Value::as_f64)).fold(f64::INFINITY, f64::min);
    // The loaded page carries no seq in our struct; ask for the page ending
    // at the newest message and walk back from there.
    let mut before = 1e15;
    let mut out: Vec<ChatMessage> = Vec::new();
    let known: std::collections::HashSet<&str> = have.iter().map(|m| m.id.as_str()).collect();
    while out.len() < want {
        let Ok(v) = api::get_json(port, &format!("/sessions/{session}/messages?before_seq={before}&limit=500")) else { break };
        let page = v.get("messages").and_then(Value::as_array).cloned().unwrap_or_default();
        if page.is_empty() {
            break;
        }
        before = first_seq(&page);
        let mut msgs: Vec<ChatMessage> =
            page.into_iter().filter_map(|m| serde_json::from_value::<ChatMessage>(m).ok()).filter(|m| !known.contains(m.id.as_str())).collect();
        msgs.append(&mut out);
        out = msgs;
        if v.get("hasMore").and_then(Value::as_bool) != Some(true) || !before.is_finite() {
            break;
        }
    }
    let skip = out.len().saturating_sub(want);
    out.split_off(skip)
}

fn msg(v: Value) -> ChatMessage {
    serde_json::from_value(v).expect("synthetic message")
}

const PROSE: &str = "The watcher asks the kernel for a notification per folder, so a large repository ends up holding **thousands** of handles. Each change walks the `SKIP` list and the glob filter before the bridge sees it, and the filter is where the time goes: [micromatch](https://github.com/micromatch/micromatch) compiles its pattern again for every entry.";

const RUST: &str = "use std::collections::HashMap;\n\n/// Counts words, case-insensitively.\npub fn count(text: &str) -> HashMap<String, usize> {\n    let mut out = HashMap::new();\n    for w in text.split_whitespace() {\n        let w = w.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();\n        if w.is_empty() {\n            continue;\n        }\n        *out.entry(w).or_insert(0) += 1;\n    }\n    out\n}\n";

const TS: &str = "export async function walk(dir: string, skip: Set<string>): Promise<string[]> {\n  const out: string[] = []\n  for (const e of await readdir(dir, { withFileTypes: true })) {\n    if (skip.has(e.name)) continue\n    const p = join(dir, e.name)\n    if (e.isDirectory()) out.push(...(await walk(p, skip)))\n    else out.push(p)\n  }\n  return out\n}\n";

const TABLE: &str = "| Stage | Before | After | Note |\n|:--|--:|--:|:--|\n| Glob filter | 63% | 2% | compiled once |\n| Walk | 21% | 9% | skip set |\n| Reload | 4% | 4% | unchanged |\n| **Total** | 88% | 15% | `-73` |";

const DIFFDOC: &str = "```diffdoc\nfile packages/core/session/watcher.ts\n@@ 28\n import { watch } from 'node:fs'\n+const SKIP = new Set(['node_modules', '.git'])\n\n> A `Set` rather than a glob.\n@@ 44 46\n async function walk(dir: string) {\n-  watch(dir, { recursive: true })\n+  watch(dir, { recursive: false })\n```";

/// A thread of `n` entries shaped like a long coding session: prompts,
/// answers in long markdown with code and tables, figures, thinking, and
/// tool calls with their results.
pub fn synthetic(n: usize) -> Vec<ChatMessage> {
    let mut out = Vec::with_capacity(n);
    let mut i = 0;
    while out.len() < n {
        let id = |k: &str| format!("syn-{i}-{k}");
        match i % 10 {
            0 => out.push(msg(json!({"id": id("u"), "role": "user", "content": format!("Step {i}: why is the watcher slow on big repos? Check `watcher.ts` and fix it.")}))),
            1 => out.push(msg(json!({"id": id("t"), "role": "assistant", "isThinking": true, "content": "Looking at how the watcher walks the tree.\nThe glob filter runs per entry."}))),
            2 | 5 | 7 => {
                let tool = ["Read", "Bash", "Edit", "Grep"][(i / 3) % 4];
                let input = match tool {
                    "Read" => json!({"file_path": format!("/repo/packages/core/session/watcher-{i}.ts")}),
                    "Bash" => json!({"command": format!("rg -n 'watch\\(' packages/core | head -{}", 20 + i % 30), "description": "Find watch calls"}),
                    "Edit" => json!({"file_path": "/repo/packages/core/session/watcher.ts", "old_string": TS, "new_string": TS.replace("skip.has", "SKIP.has")}),
                    _ => json!({"pattern": "micromatch", "path": "/repo"}),
                };
                out.push(msg(json!({"id": id("tool"), "role": "assistant", "toolName": tool, "toolInput": input, "content": ""})));
                let result = format!("{}\n", TS).repeat(1 + i % 6);
                out.push(msg(json!({"id": id("res"), "role": "user", "isToolResult": true, "toolUseId": id("tool"), "content": result})));
            }
            3 => out.push(msg(json!({"id": id("a"), "role": "assistant", "content": format!(
                "## What the watcher does\n\n{PROSE}\n\n{PROSE}\n\n- One watch per folder\n- A glob test per entry\n  - compiled every time\n- A reload per batch\n\n```rust\n{RUST}```\n\n{PROSE}\n\n{TABLE}\n\n> Measured on a 40k-file checkout.\n\n1. Skip the heavy folders\n2. Compile the glob once\n3. Batch the reloads"
            )}))),
            4 => out.push(msg(json!({"id": id("a"), "role": "assistant", "content": format!("Here is the change:\n\n{DIFFDOC}\n\n{PROSE}")}))),
            6 => out.push(msg(json!({"id": id("a"), "role": "assistant", "content": format!(
                "{PROSE}\n\n```ts\n{TS}{TS}{TS}{TS}```\n\nThat is {} lines, clipped past 30.\n\n### Notes\n\n{PROSE} {PROSE}",
                TS.lines().count() * 4
            )}))),
            8 if i % 250 == 8 => out.push(msg(json!({"id": id("a"), "role": "assistant", "content": "```ui\n<cx-callout tone=\"info\">A visual.</cx-callout>\n<cx-html><div style=\"padding:10px;border:1px solid var(--border);border-radius:8px\"><b>Free HTML</b> block.</div></cx-html>\n```"}))),
            8 => out.push(msg(json!({"id": id("a"), "role": "assistant", "content": "```ui\n<cx-callout tone=\"warn\">The glob filter owns <b>63%</b> of CPU.</cx-callout>\n<cx-stats label=\"Result\">\n  <stat label=\"CPU\" value=\"1.1%\" delta=\"−36.9\" good/>\n  <stat label=\"Watches\" value=\"12\" delta=\"−2,388\" good/>\n</cx-stats>\n```"}))),
            _ => out.push(msg(json!({"id": id("a"), "role": "assistant", "content": format!("Done. {PROSE}")}))),
        }
        i += 1;
    }
    out.truncate(n);
    out
}

/// A reply about the size of a real one, in ~4-character tokens.
fn stream_tokens() -> Vec<String> {
    let text = format!(
        "## Streaming answer\n\n{PROSE}\n\n```rust\n{RUST}```\n\n{TABLE}\n\n- first point with `code`\n- second point\n\n{PROSE}\n\n{PROSE}"
    );
    let chars: Vec<char> = text.chars().collect();
    chars.chunks(4).map(|c| c.iter().collect()).collect()
}
