//! Native desktop shell services (`packages/desktop/{bridge_server,cli_installer,diagnostics,plugin_oauth}.ts`):
//! - Embedded Bun bridge sidecar lifecycle (discovery, `/health`, spawn, supervision, clean reap)
//! - Single-instance lock (`flock`)
//! - Persistent `main.log`, panic crash dumps, sleep/wake & memory diagnostics
//! - Native macOS notifications (`permission_request`)
//! - `~/.local/bin/codiby` CLI installer & Finder "Open With" / argv file opening
//! - Partitioned WebView Plugin OAuth flow (`plugin_oauth_login`)

use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Deserialize;
use serde_json::Value;

use crate::api;

/// Resolved bridge port for this app lifetime (discovered or spawned sidecar).
static RESOLVED_PORT: AtomicU16 = AtomicU16::new(0);
/// Handle to any sidecar process spawned by this app, reaped on exit.
static SIDECAR_CHILD: OnceLock<Mutex<Option<Child>>> = OnceLock::new();
/// Held exclusive lock file for single-instance enforcement.
static INSTANCE_LOCK: OnceLock<Mutex<Option<File>>> = OnceLock::new();
/// Pending files passed via CLI argv or macOS `open-file` / `file://` URLs.
static PENDING_OPEN_FILES: OnceLock<Mutex<Vec<PathBuf>>> = OnceLock::new();
/// Tracks notified permission request IDs so we never spam duplicate alerts.
static NOTIFIED_PERMS: OnceLock<Mutex<std::collections::HashSet<String>>> = OnceLock::new();

pub(crate) fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
}

pub fn codiby_dir() -> PathBuf {
    home_dir().join(".codiby")
}

pub fn logs_dir() -> PathBuf {
    #[cfg(target_os = "macos")]
    {
        home_dir().join("Library/Logs/Codiby Code")
    }
    #[cfg(not(target_os = "macos"))]
    {
        codiby_dir().join("logs")
    }
}

/// Appends a timestamped line to `~/Library/Logs/Codiby Code/main.log`.
pub fn log_main(msg: &str) {
    let dir = logs_dir();
    let _ = fs::create_dir_all(&dir);
    let path = dir.join("main.log");
    let ts = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "[{ts}] {msg}");
    }
}

/// Redirects stdout (fd 1) and stderr (fd 2) to `~/Library/Logs/Codiby Code/stdio.log`
/// (falling back to `/dev/null`) for interactive GUI launches.
///
/// Without this, launching the binary from a terminal or background daemon whose
/// controlling PTY later closes causes macOS to return `EIO` (`os error 5`) on
/// writes to fd 2, which makes Rust's `eprintln!` panic and crash the whole app.
#[cfg(unix)]
fn redirect_stdio_to_log() {
    if std::env::var_os("CODIBY_SNAPSHOT").is_some()
        || std::env::var_os("CODIBY_LOG_ACTIONS").is_some()
        || std::env::var_os("CODIBY_STDIO_CONSOLE").is_some()
    {
        return;
    }
    let dir = logs_dir();
    let _ = fs::create_dir_all(&dir);
    let target = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("stdio.log"))
        .or_else(|_| OpenOptions::new().write(true).open("/dev/null"));
    if let Ok(file) = target {
        use std::os::unix::io::AsRawFd;
        let fd = file.as_raw_fd();
        unsafe {
            dup2(fd, 1);
            dup2(fd, 2);
        }
    }
}

/// Installs the crash-dump panic hook and starts background memory + sleep/wake diagnostics.
pub fn init_diagnostics() {
    #[cfg(unix)]
    redirect_stdio_to_log();
    log_main(&format!("Codiby native starting (version {})", env!("CARGO_PKG_VERSION")));
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let ts = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let bt = std::backtrace::Backtrace::force_capture();
        let report = format!("PANIC at {ts}: {info}\n\nBacktrace:\n{bt}\n");
        log_main(&format!("PANIC: {info}"));
        let dir = logs_dir();
        let _ = fs::create_dir_all(&dir);
        let _ = fs::write(dir.join(format!("crash-{ts}.log")), &report);
        prev(info);
    }));

    // Background diagnostics: 60s memory watermark check + wall-clock sleep/wake detector.
    if std::env::var_os("CODIBY_SNAPSHOT").is_none() {
        std::thread::Builder::new()
            .name("codiby-diag".into())
            .spawn(|| {
                let mut last_wall = SystemTime::now();
                let mut last_warn_mb = 0u64;
                loop {
                    std::thread::sleep(Duration::from_secs(60));
                    let now_wall = SystemTime::now();
                    if let Ok(delta) = now_wall.duration_since(last_wall) {
                        if delta > Duration::from_secs(105) {
                            log_main(&format!("power resume detected (wall jump {}s)", delta.as_secs()));
                        }
                    }
                    last_wall = now_wall;
                    if let Some(rss_mb) = sample_rss_mb() {
                        for threshold in [1500u64, 2048, 3072, 4096] {
                            if rss_mb >= threshold && last_warn_mb < threshold {
                                log_main(&format!("memory warning: RSS reached {rss_mb} MB (threshold {threshold} MB)"));
                                last_warn_mb = threshold;
                            }
                        }
                    }
                }
            })
            .ok();
    }
}

#[cfg(unix)]
fn sample_rss_mb() -> Option<u64> {
    let pid = std::process::id().to_string();
    let out = Command::new("ps").args(["-o", "rss=", "-p", &pid]).output().ok()?;
    let kb: u64 = String::from_utf8_lossy(&out.stdout).trim().parse().ok()?;
    Some(kb / 1024)
}

#[cfg(not(unix))]
fn sample_rss_mb() -> Option<u64> {
    None
}

// ── Single-instance lock ─────────────────────────────────────────────────────

/// Ensures only one interactive native window runs at a time (skipped during
/// snapshot runs). Returns `false` if another live instance owns the lock.
pub fn acquire_single_instance() -> bool {
    if std::env::var_os("CODIBY_SNAPSHOT").is_some() || std::env::var_os("CODIBY_ALLOW_MULTI").is_some() {
        return true;
    }
    let dir = codiby_dir();
    let _ = fs::create_dir_all(&dir);
    let lock_path = dir.join("native-app.lock");
    let Ok(file) = OpenOptions::new().create(true).read(true).write(true).open(&lock_path) else {
        return true;
    };
    #[cfg(unix)]
    {
        use std::os::unix::io::AsRawFd;
        // LOCK_EX | LOCK_NB = 2 | 4 = 6 on macOS & Linux.
        let rc = unsafe { flock(file.as_raw_fd(), 6) };
        if rc != 0 {
            log_main("second instance detected; activating existing window");
            #[cfg(target_os = "macos")]
            {
                let _ = Command::new("osascript")
                    .args(["-e", "tell application \"Codiby Code\" to activate"])
                    .status();
            }
            return false;
        }
    }
    let slot = INSTANCE_LOCK.get_or_init(|| Mutex::new(None));
    if let Ok(mut g) = slot.lock() {
        *g = Some(file);
    }
    true
}

#[cfg(unix)]
unsafe extern "C" {
    fn flock(fd: std::ffi::c_int, operation: std::ffi::c_int) -> std::ffi::c_int;
    fn dup2(oldfd: std::ffi::c_int, newfd: std::ffi::c_int) -> std::ffi::c_int;
}

// ── Embedded Bun sidecar lifecycle ───────────────────────────────────────────

pub fn resolved_port() -> u16 {
    RESOLVED_PORT.load(Ordering::Relaxed)
}

fn read_port_file(path: &Path) -> Option<u16> {
    fs::read_to_string(path).ok()?.trim().parse().ok().filter(|&p| p > 0)
}

fn health_check(port: u16) -> bool {
    if port == 0 {
        return false;
    }
    api::get_json_within(port, "/health", 800).is_ok()
}

/// Locates bundled `(bun_path, server_js_path, resources_dir)` inside `.app/Contents/Resources/`
/// or a repo build directory when no external bridge is running.
fn locate_sidecar_bundle() -> Option<(PathBuf, PathBuf, PathBuf)> {
    let exe = std::env::current_exe().ok()?;
    let exe_dir = exe.parent()?;
    // 1. Inside macOS `.app`: Contents/MacOS/codiby -> Contents/Resources/
    let res_dir = exe_dir.parent().map(|p| p.join("Resources"));
    if let Some(res) = res_dir {
        let bun = res.join("bun");
        let srv = res.join("server.js");
        if bun.is_file() && srv.is_file() {
            return Some((bun, srv, res));
        }
    }
    // 2. Installed LaunchAgent copy at ~/.codiby/
    let home_res = codiby_dir();
    let srv = home_res.join("server.js");
    if srv.is_file() {
        if let Some(bun) = find_bun_binary() {
            return Some((bun, srv, home_res));
        }
    }
    None
}

fn find_bun_binary() -> Option<PathBuf> {
    for cand in [
        home_dir().join(".bun/bin/bun"),
        PathBuf::from("/opt/homebrew/bin/bun"),
        PathBuf::from("/usr/local/bin/bun"),
    ] {
        if cand.is_file() {
            return Some(cand);
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn wsl_base_port() -> Option<u16> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    let path = PathBuf::from(local).join("codiby-base").join("config.json");
    let raw = fs::read_to_string(path).ok()?;
    let v: Value = serde_json::from_str(&raw).ok()?;
    if v.get("base").and_then(Value::as_str) != Some("WSL") {
        return None;
    }
    let port = v.get("port").and_then(Value::as_u64)?;
    u16::try_from(port).ok().filter(|&p| p > 0)
}

#[cfg(not(target_os = "windows"))]
fn wsl_base_port() -> Option<u16> {
    None
}

/// Resolves an existing healthy bridge port (`CODIBY_PORT` → `server.port` →
/// `app-server.port` → WSL base port → `3111`), or spawns the embedded Bun sidecar if bundled.
pub fn resolve_or_spawn_bridge() -> u16 {
    // 1. Explicit env override
    if let Some(p) = std::env::var("CODIBY_BRIDGE_PORT_OVERRIDE")
        .ok()
        .or_else(|| std::env::var("CODIBY_PORT").ok())
        .and_then(|s| s.trim().parse::<u16>().ok())
        .filter(|&p| p > 0)
    {
        RESOLVED_PORT.store(p, Ordering::Relaxed);
        return p;
    }

    // 2. Service port file (~/.codiby/server.port), app port file, WSL base port, then default 3111
    let dir = codiby_dir();
    for cand in [
        read_port_file(&dir.join("server.port")),
        read_port_file(&dir.join("app-server.port")),
        wsl_base_port(),
        Some(3111u16),
    ]
    .into_iter()
    .flatten()
    {
        if health_check(cand) {
            RESOLVED_PORT.store(cand, Ordering::Relaxed);
            log_main(&format!("connected to existing bridge on port {cand}"));
            return cand;
        }
    }

    // 3. Spawn bundled sidecar if present
    if let Some(port) = spawn_sidecar() {
        RESOLVED_PORT.store(port, Ordering::Relaxed);
        start_sidecar_supervisor();
        return port;
    }

    // Fallback to configured port file, WSL base port, or 3111 (WS loop will keep retrying).
    let fallback = read_port_file(&dir.join("server.port"))
        .or_else(wsl_base_port)
        .unwrap_or(3111);
    RESOLVED_PORT.store(fallback, Ordering::Relaxed);
    fallback
}

fn spawn_sidecar() -> Option<u16> {
    let (bun, server_js, res_dir) = locate_sidecar_bundle()?;
    kill_sidecar();
    let app_port_file = codiby_dir().join("app-server.port");
    let _ = fs::create_dir_all(codiby_dir());
    let mut cmd = Command::new(&bun);
    cmd.arg(&server_js)
        .arg("--spawned-by=app")
        .env("CODIBY_CODE_PORT_FILE", &app_port_file)
        .env("CLAUDE_UI_PORT", "3111")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let rg = res_dir.join("rg");
    if rg.is_file() {
        cmd.env("CODIBY_RG_PATH", &rg);
    }
    let swagger = res_dir.join("swagger-ui-dist");
    if swagger.is_dir() {
        cmd.env("CODIBY_SWAGGER_DIST", &swagger);
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            log_main(&format!("failed to spawn sidecar {}: {e}", server_js.display()));
            return None;
        }
    };
    log_main(&format!("spawned embedded sidecar pid={} ({})", child.id(), server_js.display()));

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    if let Some(err) = stderr {
        std::thread::spawn(move || {
            for line in BufReader::new(err).lines().map_while(Result::ok) {
                log_main(&format!("[sidecar stderr] {line}"));
            }
        });
    }
    let (tx, rx) = std::sync::mpsc::channel::<u16>();
    if let Some(out) = stdout {
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if let Some(rest) = line.strip_prefix("BRIDGE_SERVER_PORT:") {
                    if let Ok(p) = rest.trim().parse::<u16>() {
                        let _ = tx.send(p);
                    }
                }
            }
        });
    }

    let slot = SIDECAR_CHILD.get_or_init(|| Mutex::new(None));
    if let Ok(mut g) = slot.lock() {
        *g = Some(child);
    }

    let port = rx.recv_timeout(Duration::from_secs(15)).ok().or_else(|| read_port_file(&app_port_file))?;
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if health_check(port) {
            log_main(&format!("embedded sidecar ready on port {port}"));
            return Some(port);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Some(port)
}

/// Supervisor checks before a live but unresponsive bridge is replaced. One
/// slow `/health` is normal: a session start walks the tree, loads MCP config
/// and spawns the provider on the bridge's only thread, and killing it then
/// took every running turn and the just-created session down with it.
const SUPERVISOR_MAX_MISSES: u32 = 3;
const SUPERVISOR_HEALTH_MS: u64 = 3_000;

/// One supervisor tick: whether to respawn. `alive` is `Some` only for a
/// sidecar this app spawned; a dead process is replaced right away.
fn supervise_step(misses: &mut u32, alive: Option<bool>, healthy: bool) -> bool {
    if alive == Some(false) {
        *misses = 0;
        return true;
    }
    if healthy {
        *misses = 0;
        return false;
    }
    *misses += 1;
    if *misses >= SUPERVISOR_MAX_MISSES {
        *misses = 0;
        return true;
    }
    false
}

/// `Some(alive)` for the sidecar this app spawned, `None` when it uses a
/// bridge someone else runs.
fn sidecar_alive() -> Option<bool> {
    let slot = SIDECAR_CHILD.get()?;
    let mut g = slot.lock().ok()?;
    let child = g.as_mut()?;
    Some(matches!(child.try_wait(), Ok(None)))
}

fn start_sidecar_supervisor() {
    std::thread::Builder::new()
        .name("codiby-sidecar-sup".into())
        .spawn(|| {
            let mut misses = 0;
            loop {
                std::thread::sleep(Duration::from_secs(15));
                let p = RESOLVED_PORT.load(Ordering::Relaxed);
                if p == 0 {
                    continue;
                }
                let alive = sidecar_alive();
                let healthy = alive != Some(false) && api::get_json_within(p, "/health", SUPERVISOR_HEALTH_MS).is_ok();
                if !healthy && alive != Some(false) {
                    log_main(&format!("bridge on port {p} slow to answer /health ({}/{SUPERVISOR_MAX_MISSES})", misses + 1));
                }
                if supervise_step(&mut misses, alive, healthy) {
                    log_main(&format!(
                        "embedded sidecar port {p} {}; respawning",
                        if alive == Some(false) { "exited" } else { "unresponsive" }
                    ));
                    if let Some(next) = spawn_sidecar() {
                        RESOLVED_PORT.store(next, Ordering::Relaxed);
                    }
                }
            }
        })
        .ok();
}

/// Terminates any sidecar spawned by this app and removes `~/.codiby/app-server.port`.
pub fn kill_sidecar() {
    if let Some(slot) = SIDECAR_CHILD.get() {
        if let Ok(mut g) = slot.lock() {
            if let Some(mut child) = g.take() {
                log_main(&format!("stopping embedded sidecar pid={}", child.id()));
                let _ = child.kill();
                let _ = child.wait();
                let _ = fs::remove_file(codiby_dir().join("app-server.port"));
            }
        }
    }
}

// ── CLI installer (`~/.local/bin/codiby`) ────────────────────────────────────

/// Installs or updates `~/.local/bin/codiby` when the bundled `scripts/codiby`
/// launcher is present, matching `packages/desktop/cli_installer.ts`.
pub fn install_cli_script() {
    if std::env::var_os("CODIBY_SNAPSHOT").is_some() {
        return;
    }
    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(_) => return,
    };
    let mut candidates = Vec::new();
    if let Some(res) = exe.parent().and_then(Path::parent).map(|p| p.join("Resources/scripts/codiby")) {
        candidates.push(res);
    }
    if let Some(repo_script) = exe
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .and_then(Path::parent)
        .and_then(Path::parent)
        .map(|p| p.join("scripts/codiby"))
    {
        candidates.push(repo_script);
    }
    let Some(src) = candidates.into_iter().find(|p| p.is_file()) else { return };
    let dst_dir = home_dir().join(".local/bin");
    let dst = dst_dir.join("codiby");
    let Ok(src_bytes) = fs::read(&src) else { return };
    if fs::read(&dst).ok().as_deref() == Some(src_bytes.as_slice()) {
        return;
    }
    if fs::create_dir_all(&dst_dir).is_ok() && fs::write(&dst, src_bytes).is_ok() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&dst, fs::Permissions::from_mode(0o755));
        }
        log_main(&format!("installed CLI helper to {}", dst.display()));
    }
}

// ── Finder "Open With" / CLI argv files ──────────────────────────────────────

/// Extracts local file paths passed on CLI arguments (skipping flags).
pub fn collect_argv_files() {
    let mut paths = Vec::new();
    for arg in std::env::args().skip(1) {
        if arg.starts_with('-') {
            continue;
        }
        let p = PathBuf::from(&arg);
        if p.is_file() {
            paths.push(p);
        }
    }
    enqueue_open_files(paths);
}

pub fn enqueue_open_urls(urls: &[String]) {
    let mut paths = Vec::new();
    for u in urls {
        if let Some(raw) = u.strip_prefix("file://") {
            let decoded = percent_decode(raw);
            let p = PathBuf::from(decoded);
            if p.is_file() {
                paths.push(p);
            }
        }
    }
    enqueue_open_files(paths);
}

pub fn enqueue_open_files(paths: Vec<PathBuf>) {
    if paths.is_empty() {
        return;
    }
    let q = PENDING_OPEN_FILES.get_or_init(|| Mutex::new(Vec::new()));
    if let Ok(mut g) = q.lock() {
        g.extend(paths);
    }
}

pub fn take_pending_open_files() -> Vec<PathBuf> {
    let Some(q) = PENDING_OPEN_FILES.get() else { return Vec::new() };
    q.lock().map(|mut g| std::mem::take(&mut *g)).unwrap_or_default()
}

pub(crate) fn percent_decode(s: &str) -> String {
    let mut out = Vec::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

// ── Native macOS Notifications ───────────────────────────────────────────────

/// Fires a native macOS notification when a permission request needs approval.
pub fn notify_permission_request(request_id: &str, session_name: &str, tool_name: &str) {
    if std::env::var_os("CODIBY_SNAPSHOT").is_some() {
        return;
    }
    let seen = NOTIFIED_PERMS.get_or_init(|| Mutex::new(std::collections::HashSet::new()));
    if let Ok(mut g) = seen.lock() {
        if !g.insert(request_id.to_owned()) {
            return;
        }
        if g.len() > 256 {
            g.clear();
            g.insert(request_id.to_owned());
        }
    }
    let body = format!("{session_name} wants to run {tool_name}");
    #[cfg(target_os = "macos")]
    {
        post_macos_notification(request_id, "Codiby Code", "Approval required", &body);
    }
}

/// Posts a native macOS UserNotification attributed to this `.app` bundle so
/// clicking it activates Codiby Code (never Script Editor). When running as a
/// bare binary outside a `.app` bundle (`bundleIdentifier == None`), avoids
/// `UNUserNotificationCenter` (which throws an Obj-C exception without a bundle)
/// and falls back to a Dock bounce + sound instead of `osascript`.
#[cfg(target_os = "macos")]
fn post_macos_notification(id: &str, title: &str, subtitle: &str, body: &str) {
    use block2::RcBlock;
    use objc2::runtime::Bool;
    use objc2_app_kit::{NSApplication, NSRequestUserAttentionType};
    use objc2_foundation::{MainThreadMarker, NSBundle, NSError, NSString};
    use objc2_user_notifications::{
        UNAuthorizationOptions, UNMutableNotificationContent, UNNotificationRequest, UNNotificationSound,
        UNUserNotificationCenter,
    };

    let has_bundle = NSBundle::mainBundle().bundleIdentifier().is_some();
    if !has_bundle {
        if let Some(mtm) = MainThreadMarker::new() {
            let app = NSApplication::sharedApplication(mtm);
            app.requestUserAttention(NSRequestUserAttentionType::InformationalRequest);
        }
        std::thread::spawn(|| {
            let _ = Command::new("afplay").arg("/System/Library/Sounds/Glass.aiff").status();
        });
        return;
    }

    static AUTH_ONCE: OnceLock<()> = OnceLock::new();
    let center = UNUserNotificationCenter::currentNotificationCenter();
    AUTH_ONCE.get_or_init(|| {
        let opts = UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound | UNAuthorizationOptions::Badge;
        let handler = RcBlock::new(|_granted: Bool, _err: *mut NSError| {});
        center.requestAuthorizationWithOptions_completionHandler(opts, &handler);
    });

    let content = UNMutableNotificationContent::new();
    content.setTitle(&NSString::from_str(title));
    content.setSubtitle(&NSString::from_str(subtitle));
    content.setBody(&NSString::from_str(body));
    content.setSound(Some(&UNNotificationSound::defaultSound()));

    let req = UNNotificationRequest::requestWithIdentifier_content_trigger(
        &NSString::from_str(id),
        &content,
        None,
    );
    center.addNotificationRequest_withCompletionHandler(&req, None);
}

// ── Plugin OAuth (`plugin_oauth_login`) ──────────────────────────────────────

#[derive(Clone, Debug, Deserialize)]
pub struct PluginOAuthSpec {
    pub plugin_id: String,
    pub login_url: String,
    pub success_path_match: Vec<String>,
    pub cookie_domain: String,
    pub cookie_names: Vec<String>,
    pub credentials_endpoint: String,
    #[serde(default)]
    pub window_title: Option<String>,
    #[serde(default)]
    pub width: Option<f32>,
    #[serde(default)]
    pub height: Option<f32>,
}

impl PluginOAuthSpec {
    pub fn validate(&self) -> Result<(), String> {
        let valid_id = !self.plugin_id.is_empty()
            && self.plugin_id.len() <= 31
            && self.plugin_id.bytes().enumerate().all(|(i, b)| {
                let alnum = b.is_ascii_lowercase() || b.is_ascii_digit();
                if i == 0 { alnum } else { alnum || b == b'-' }
            });
        if !valid_id {
            return Err("plugin_id must match [a-z0-9][a-z0-9-]{0,30}".into());
        }
        if !self.credentials_endpoint.starts_with('/') {
            return Err("credentials_endpoint must start with '/'".into());
        }
        if self.cookie_names.is_empty() || self.success_path_match.is_empty() {
            return Err("cookie_names and success_path_match must not be empty".into());
        }
        Ok(())
    }
}

/// Parses cookie key=value pairs from `document.cookie` matching `wanted`.
pub fn filter_cookie_header(raw: &str, wanted: &[String]) -> serde_json::Map<String, Value> {
    let mut out = serde_json::Map::new();
    for part in raw.split(';') {
        if let Some((k, v)) = part.trim().split_once('=') {
            let key = k.trim();
            if wanted.iter().any(|w| w == key) {
                out.insert(key.to_owned(), Value::String(v.trim().to_owned()));
            }
        }
    }
    out
}

/// Opens a partitioned `WKWebView` OAuth window on macOS for a sideloaded plugin,
/// watches navigation for `success_path_match`, harvests configured cookies, and
/// delivers them to `PUT http://localhost:<port>/plugins/<id><endpoint>`.
#[cfg(target_os = "macos")]
pub fn open_plugin_oauth_window(spec: PluginOAuthSpec, cx: &mut gpui_kit::App) {
    use gpui_kit::*;
    if let Err(e) = spec.validate() {
        log_main(&format!("plugin_oauth_login invalid spec: {e}"));
        return;
    }
    let w = spec.width.unwrap_or(500.).clamp(360., 1200.);
    let h = spec.height.unwrap_or(700.).clamp(400., 1000.);
    let title = spec.window_title.clone().unwrap_or_else(|| format!("Sign in ({})", spec.plugin_id));
    let bounds = Bounds::centered(None, size(px(w), px(h)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions { title: Some(title.into()), ..Default::default() }),
        ..Default::default()
    };
    let _ = cx.open_window(options, move |window, cx| {
        cx.new(|cx| PluginOAuthView::new(spec, window, cx))
    });
}

#[cfg(target_os = "macos")]
struct PluginOAuthView {
    spec: PluginOAuthSpec,
    webview: Option<codiby_webview::WebView>,
    status: String,
    _poll: gpui_kit::Task<()>,
}

#[cfg(target_os = "macos")]
impl PluginOAuthView {
    fn new(spec: PluginOAuthSpec, window: &mut gpui_kit::Window, cx: &mut gpui_kit::Context<Self>) -> Self {
        use gpui_kit::AppContext as _;
        let parent = crate::browser::content_view(window);
        let sz = window.viewport_size();
        let rect = codiby_webview::Rect { x: 0., y: 0., width: f32::from(sz.width) as f64, height: f32::from(sz.height) as f64 };
        let jar = format!("plugin-{}", spec.plugin_id);
        let wv = parent.and_then(|p| unsafe { codiby_webview::WebView::with_jar(p, rect, Some(&jar)) }.ok());
        if let Some(ref w) = wv {
            let _ = w.navigate(&spec.login_url);
        }
        let wh = window.window_handle();
        let poll = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(350)).await;
            let eval_fut: Option<(PluginOAuthSpec, std::pin::Pin<Box<dyn std::future::Future<Output = codiby_webview::Result<Value>>>>)> = this
                .update(cx, |v, _| {
                    let wv = v.webview.as_ref()?;
                    let url = wv.url()?;
                    if v.spec.success_path_match.iter().any(|m| url.contains(m)) {
                        let fut: std::pin::Pin<Box<dyn std::future::Future<Output = codiby_webview::Result<Value>>>> =
                            Box::pin(wv.evaluate("return document.cookie"));
                        Some((v.spec.clone(), fut))
                    } else {
                        None
                    }
                })
                .ok()
                .flatten();
            if let Some((spec, fut)) = eval_fut {
                cx.background_executor().timer(Duration::from_millis(400)).await;
                let cookie_str = fut
                    .await
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_owned))
                    .unwrap_or_default();
                let captured = filter_cookie_header(&cookie_str, &spec.cookie_names);
                let port = api::server_port();
                let endpoint = format!("/plugins/{}{}", spec.plugin_id, spec.credentials_endpoint);
                let body = Value::Object(captured);
                let res = cx
                    .background_executor()
                    .spawn(async move { api::send_json(port, "PUT", &endpoint, &body) })
                    .await;
                if let Err(e) = res {
                    log_main(&format!("plugin_oauth_login deliver failed: {e}"));
                }
                let _ = cx.update_window(wh, |_, win, _| win.remove_window());
                break;
            }
        });
        Self { spec, webview: wv, status: "Sign in to continue…".into(), _poll: poll }
    }
}

#[cfg(target_os = "macos")]
impl gpui_kit::Render for PluginOAuthView {
    fn render(&mut self, window: &mut gpui_kit::Window, _: &mut gpui_kit::Context<Self>) -> impl gpui_kit::IntoElement {
        use gpui_kit::*;
        if let Some(wv) = &self.webview {
            let sz = window.viewport_size();
            let rect = codiby_webview::Rect { x: 0., y: 0., width: f32::from(sz.width) as f64, height: f32::from(sz.height) as f64 };
            wv.set_frame(rect);
            wv.set_visible(true);
        }
        div().size_full().bg(crate::theme::surface()).flex().items_center().justify_center().child(
            div().text_size(px(12.)).text_color(crate::theme::zinc_400()).child(format!("{} — {}", self.spec.plugin_id, self.status)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn supervisor_tolerates_slow_health_but_replaces_a_dead_or_hung_bridge() {
        let mut misses = 0;
        // Two slow answers in a row, then a good one: never respawned.
        assert!(!supervise_step(&mut misses, Some(true), false));
        assert!(!supervise_step(&mut misses, Some(true), false));
        assert!(!supervise_step(&mut misses, Some(true), true));
        assert_eq!(misses, 0);
        // Three in a row: hung, respawn.
        assert!(!supervise_step(&mut misses, Some(true), false));
        assert!(!supervise_step(&mut misses, Some(true), false));
        assert!(supervise_step(&mut misses, Some(true), false));
        // The process exited: respawn at once.
        assert!(supervise_step(&mut misses, Some(false), false));
        // Someone else's bridge (no child): same three-strike rule.
        assert!(!supervise_step(&mut misses, None, false));
    }

    #[::core::prelude::v1::test]
    fn validates_plugin_oauth_spec() {
        let mut s = PluginOAuthSpec {
            plugin_id: "my-plugin".into(),
            login_url: "https://example.com/login".into(),
            success_path_match: vec!["/dashboard".into()],
            cookie_domain: "example.com".into(),
            cookie_names: vec!["sid".into()],
            credentials_endpoint: "/creds".into(),
            window_title: None,
            width: None,
            height: None,
        };
        assert!(s.validate().is_ok());
        s.plugin_id = "BAD_ID".into();
        assert!(s.validate().is_err());
    }

    #[::core::prelude::v1::test]
    fn filters_cookie_header_by_allowed_names() {
        let map = filter_cookie_header("a=1; sid=xyz123; theme=dark", &["sid".into(), "missing".into()]);
        assert_eq!(map.len(), 1);
        assert_eq!(map["sid"], "xyz123");
    }

    #[::core::prelude::v1::test]
    fn percent_decodes_file_urls() {
        assert_eq!(percent_decode("/Users/me/My%20File%20(1).rs"), "/Users/me/My File (1).rs");
    }
}
