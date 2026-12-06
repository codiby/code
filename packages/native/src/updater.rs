//! Native auto-updater (`packages/desktop/updater.ts` + `UpdateBanner.tsx`):
//! polls GitHub Releases (`codiby/code`), compares semver, downloads the
//! arch-matched `.dmg` with live progress, and runs the privileged replace script.

use std::fs::File;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::Value;

use crate::app::CodibyApp;
use crate::shell::log_main;
use crate::theme;
use crate::ui::icon;

const RELEASES_URL: &str = "https://api.github.com/repos/codiby/code/releases/latest";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum UpdateStatus {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available { version: String, url: String, asset_name: String },
    Downloading { version: String, pct: u8 },
    Installing { version: String },
    Error(String),
}

#[derive(Default)]
pub(crate) struct UpdaterState {
    pub status: UpdateStatus,
    pub dismissed_version: Option<String>,
}

/// Parses `v1.2.3` or `1.2.3` into `(major, minor, patch)`.
pub(crate) fn parse_semver(s: &str) -> Option<(u64, u64, u64)> {
    let clean = s.trim().trim_start_matches('v').split('-').next()?;
    let mut parts = clean.split('.');
    let maj = parts.next()?.parse().ok()?;
    let min = parts.next()?.parse().ok()?;
    let pat = parts.next().unwrap_or("0").parse().ok()?;
    Some((maj, min, pat))
}

/// True when `remote` is strictly newer than `current`.
pub(crate) fn semver_gt(remote: &str, current: &str) -> bool {
    match (parse_semver(remote), parse_semver(current)) {
        (Some(r), Some(c)) => r > c,
        _ => false,
    }
}

/// Picks the architecture-matched macOS `.dmg` asset from a GitHub Release JSON payload.
pub(crate) fn pick_dmg_asset(release: &Value, arch: &str) -> Option<(String, String)> {
    let assets = release.get("assets")?.as_array()?;
    let want_arm = arch == "aarch64" || arch == "arm64";
    let mut fallback = None;
    for a in assets {
        let name = a.get("name")?.as_str()?;
        let url = a.get("browser_download_url")?.as_str()?;
        if !name.ends_with(".dmg") {
            continue;
        }
        let low = name.to_ascii_lowercase();
        let is_arm = low.contains("arm64") || low.contains("aarch64");
        let is_x64 = low.contains("x64") || low.contains("x86_64");
        if (want_arm && is_arm) || (!want_arm && is_x64) {
            return Some((name.to_owned(), url.to_owned()));
        }
        if !is_arm && !is_x64 && fallback.is_none() {
            fallback = Some((name.to_owned(), url.to_owned()));
        }
    }
    fallback
}

fn check_latest_release(current: &str) -> Result<Option<(String, String, String)>, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(12)))
        .build()
        .into();
    let mut res = agent
        .get(RELEASES_URL)
        .header("User-Agent", &format!("CodibyCode/{current}"))
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| e.to_string())?;
    let v: Value = res.body_mut().read_json().map_err(|e| e.to_string())?;
    let tag = v.get("tag_name").and_then(Value::as_str).unwrap_or_default().trim_start_matches('v').to_owned();
    if tag.is_empty() || !semver_gt(&tag, current) {
        return Ok(None);
    }
    let Some((name, url)) = pick_dmg_asset(&v, std::env::consts::ARCH) else {
        return Ok(None);
    };
    Ok(Some((tag, url, name)))
}

fn locate_install_script() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let candidates = [
        exe.parent().and_then(|p| p.parent()).map(|p| p.join("Resources/scripts/native-install-update.sh")),
        exe.parent().and_then(|p| p.parent()).map(|p| p.join("Resources/scripts/electron-install-update.sh")),
        exe.parent()
            .and_then(|p| p.parent())
            .and_then(|p| p.parent())
            .and_then(|p| p.parent())
            .and_then(|p| p.parent())
            .map(|p| p.join("scripts/native-install-update.sh")),
    ];
    candidates.into_iter().flatten().find(|p| p.is_file())
}

impl CodibyApp {
    /// Schedules the startup (8s) + periodic (6h) background update checks.
    pub(crate) fn start_update_checks(&mut self, cx: &mut Context<Self>) {
        if std::env::var_os("CODIBY_SNAPSHOT").is_some() {
            return;
        }
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(8)).await;
            loop {
                let _ = this.update(cx, |this, cx| this.check_for_updates(false, cx));
                cx.background_executor().timer(Duration::from_secs(6 * 3600)).await;
            }
        });
        self._tasks.push(task);
    }

    pub(crate) fn check_for_updates(&mut self, manual: bool, cx: &mut Context<Self>) {
        if matches!(self.updater.status, UpdateStatus::Checking | UpdateStatus::Downloading { .. } | UpdateStatus::Installing { .. }) {
            return;
        }
        if manual {
            self.updater.dismissed_version = None;
            self.updater.status = UpdateStatus::Checking;
            cx.notify();
        }
        let current = env!("CARGO_PKG_VERSION").to_owned();
        cx.spawn(async move |this, cx| {
            let res = cx
                .background_executor()
                .spawn(async move { check_latest_release(&current) })
                .await;
            let _ = this.update(cx, |this, cx| {
                match res {
                    Ok(Some((version, url, asset_name))) => {
                        log_main(&format!("update available: v{version} ({asset_name})"));
                        this.updater.status = UpdateStatus::Available { version, url, asset_name };
                    }
                    Ok(None) => {
                        this.updater.status = if manual { UpdateStatus::UpToDate } else { UpdateStatus::Idle };
                    }
                    Err(e) => {
                        if manual {
                            this.updater.status = UpdateStatus::Error(e);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn download_and_install_update(&mut self, cx: &mut Context<Self>) {
        let UpdateStatus::Available { version, url, asset_name } = self.updater.status.clone() else { return };
        self.updater.status = UpdateStatus::Downloading { version: version.clone(), pct: 0 };
        cx.notify();
        let (tx, rx) = async_channel::unbounded::<u8>();
        let ver_dl = version.clone();
        let url_dl = url.clone();
        let dmg_path = PathBuf::from(format!("/tmp/codiby-update-{asset_name}"));
        let dmg_out = dmg_path.clone();

        // Stream progress updates to UI
        cx.spawn(async move |this, cx| {
            while let Ok(pct) = rx.recv().await {
                let _ = this.update(cx, |this, cx| {
                    this.updater.status = UpdateStatus::Downloading { version: ver_dl.clone(), pct };
                    cx.notify();
                });
            }
        })
        .detach();

        cx.spawn(async move |this, cx| {
            let dl_res: Result<PathBuf, String> = cx
                .background_executor()
                .spawn(async move {
                    let agent: ureq::Agent = ureq::Agent::config_builder()
                        .timeout_global(Some(Duration::from_secs(300)))
                        .build()
                        .into();
                    let mut res = agent.get(&url_dl).header("User-Agent", "CodibyCode").call().map_err(|e| e.to_string())?;
                    let total = res
                        .headers()
                        .get("content-length")
                        .and_then(|v| v.to_str().ok())
                        .and_then(|s| s.parse::<u64>().ok())
                        .unwrap_or(0);
                    let mut file = File::create(&dmg_out).map_err(|e| e.to_string())?;
                    let mut reader = res.body_mut().as_reader();
                    let mut buf = [0u8; 64 * 1024];
                    let mut written = 0u64;
                    let mut last_pct = 0u8;
                    loop {
                        let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
                        if n == 0 {
                            break;
                        }
                        file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
                        written += n as u64;
                        if total > 0 {
                            let pct = ((written * 100) / total).min(100) as u8;
                            if pct != last_pct {
                                last_pct = pct;
                                let _ = tx.send_blocking(pct);
                            }
                        }
                    }
                    Ok(dmg_out)
                })
                .await;

            match dl_res {
                Ok(path) => {
                    let _ = this.update(cx, |this, cx| {
                        this.updater.status = UpdateStatus::Installing { version: version.clone() };
                        cx.notify();
                    });
                    let install_res = cx
                        .background_executor()
                        .spawn(async move {
                            let Some(script) = locate_install_script() else {
                                return Err("Install script not found in app bundle.".to_owned());
                            };
                            let cmd_str = format!("bash '{}' '{}'", script.display(), path.display());
                            let apple = format!(
                                "do shell script \"{}\" with administrator privileges",
                                cmd_str.replace('\\', "\\\\").replace('"', "\\\"")
                            );
                            let st = Command::new("osascript").args(["-e", &apple]).status().map_err(|e| e.to_string())?;
                            if st.success() { Ok(()) } else { Err("Update installation cancelled or failed.".to_owned()) }
                        })
                        .await;
                    if let Err(e) = install_res {
                        let _ = this.update(cx, |this, cx| {
                            this.updater.status = UpdateStatus::Error(e);
                            cx.notify();
                        });
                    }
                }
                Err(e) => {
                    let _ = this.update(cx, |this, cx| {
                        this.updater.status = UpdateStatus::Error(e);
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    /// Slim dismissible update banner at the top of the workspace (`UpdateBanner.tsx`).
    pub(crate) fn render_update_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (msg, action_label, show_action, dismiss_ver) = match &self.updater.status {
            UpdateStatus::Idle => return None,
            UpdateStatus::Checking => ("Checking for updates…".to_owned(), None, false, None),
            UpdateStatus::UpToDate => (format!("Codiby Code {} is up to date.", env!("CARGO_PKG_VERSION")), None, false, Some("uptodate".to_owned())),
            UpdateStatus::Available { version, .. } => {
                if self.updater.dismissed_version.as_deref() == Some(version.as_str()) {
                    return None;
                }
                (format!("Update available: v{version}"), Some("Download & Install"), true, Some(version.clone()))
            }
            UpdateStatus::Downloading { version, pct } => (format!("Downloading v{version}… {pct}%"), None, false, None),
            UpdateStatus::Installing { version } => (format!("Installing v{version}…"), None, false, None),
            UpdateStatus::Error(e) => (format!("Update failed: {e}"), None, false, Some("err".to_owned())),
        };
        Some(
            div()
                .id("update-banner")
                .w_full()
                .h(px(32.))
                .px(px(14.))
                .bg(theme::rgba(0x7c5cff1f))
                .border_b_1()
                .border_color(theme::rgba(0x7c5cff44))
                .flex()
                .items_center()
                .gap(px(10.))
                .child(icon(IconName::ArrowDown, 12.5, theme::zinc_200()))
                .child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(theme::zinc_200()).child(msg))
                .when(show_action, |d| {
                    d.child(
                        div()
                            .id("update-install-btn")
                            .h(px(22.))
                            .px(px(9.))
                            .rounded(px(6.))
                            .bg(theme::rgb(0x6d4ee0))
                            .hover(|s| s.bg(theme::rgb(0x7c5cff)))
                            .flex()
                            .items_center()
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(gpui_kit::white())
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| this.download_and_install_update(cx)))
                            .child(action_label.unwrap_or("Install")),
                    )
                })
                .when_some(dismiss_ver, |d, ver| {
                    d.child(
                        div()
                            .id("update-dismiss")
                            .size(px(20.))
                            .rounded(px(4.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .hover(|s| s.bg(theme::surface_lighter()))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if ver == "uptodate" || ver == "err" {
                                    this.updater.status = UpdateStatus::Idle;
                                } else {
                                    this.updater.dismissed_version = Some(ver.clone());
                                }
                                cx.notify();
                            }))
                            .child(icon(IconName::Close, 11., theme::zinc_400())),
                    )
                })
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[::core::prelude::v1::test]
    fn compares_semver_versions() {
        assert!(semver_gt("0.32.0", "0.31.191"));
        assert!(semver_gt("v1.0.0", "0.99.99"));
        assert!(!semver_gt("0.31.191", "0.31.191"));
        assert!(!semver_gt("0.31.190", "0.31.191"));
    }

    #[::core::prelude::v1::test]
    fn picks_arch_matched_dmg_asset() {
        let rel = json!({
            "assets": [
                { "name": "Codiby-Code-0.32.0-x64.dmg", "browser_download_url": "https://ex/x64.dmg" },
                { "name": "Codiby-Code-0.32.0-arm64.dmg", "browser_download_url": "https://ex/arm64.dmg" }
            ]
        });
        assert_eq!(pick_dmg_asset(&rel, "aarch64").unwrap().0, "Codiby-Code-0.32.0-arm64.dmg");
        assert_eq!(pick_dmg_asset(&rel, "x86_64").unwrap().0, "Codiby-Code-0.32.0-x64.dmg");
    }
}
