//! Nav views that replace the workspace pane, plus the per-session activity
//! the sidebar and the Overview read (status, permissions, finished turns).

pub(crate) mod activity;
pub(crate) mod archived;
pub(crate) mod overview;
pub mod agent;
pub mod automations;
pub mod board;

use gpui_kit::*;
use serde_json::Value;

use crate::app::CodibyApp;
use crate::model::NavView;

impl CodibyApp {
    /// Hook for `on_event`'s `Connected`: (re)load what the views fetch over REST.
    pub(crate) fn views_on_connected(&mut self, cx: &mut Context<Self>) {
        if self.nav == NavView::Overview {
            self.overview_load(cx);
        }
    }

    /// Frames the views claim (`on_raw_frame` forwards everything here).
    pub(crate) fn views_raw_frame(&mut self, kind: &str, frame: &Value, cx: &mut Context<Self>) {
        self.activity_raw_frame(kind, frame, cx);
    }

    /// Called at the end of every server event and after nav changes: keeps
    /// the selection and the subscriptions the views need in step with data.
    pub(crate) fn views_sync(&mut self) {
        self.track_open_sessions();
    }

    /// Opens a nav view by name (`CODIBY_SNAPSHOT_NAV`).
    #[allow(dead_code)]
    pub fn open_nav(&mut self, name: &str, cx: &mut Context<Self>) {
        let view = match name {
            "overview" => NavView::Overview,
            "board" => NavView::Board,
            "automations" => NavView::Automations,
            "agent" => NavView::Agent,
            "archived" => NavView::Archived,
            _ => NavView::Sessions,
        };
        self.nav = view;
        self.views_on_nav(view, cx);
        cx.notify();
    }

    /// The sidebar switched views.
    pub(crate) fn views_on_nav(&mut self, view: NavView, cx: &mut Context<Self>) {
        match view {
            NavView::Overview => self.overview_load(cx),
            _ => {}
        }
    }
}

/// `age` in `Overview.tsx`: now, 5m, 3h, 2d.
pub(crate) fn ago(ts: f64, now: f64) -> String {
    let s = ((now - ts) / 1000.).max(0.);
    if s < 60. {
        "now".into()
    } else if s < 3600. {
        format!("{}m", (s / 60.) as i64)
    } else if s < 86400. {
        format!("{}h", (s / 3600.) as i64)
    } else {
        format!("{}d", (s / 86400.) as i64)
    }
}

/// `modelLabel` in `Overview.tsx`: `claude-opus-5-5` → `Opus 5.5`,
/// `sonnet[1m]` → `Sonnet 1M`, `gpt-5.2-codex` → `GPT-5.2 Codex`.
pub(crate) fn model_label(id: Option<&str>) -> String {
    let Some(id) = id.filter(|s| !s.is_empty()) else { return "—".into() };
    let cap = |s: &str| {
        let lower = s.to_lowercase();
        let mut c = lower.chars();
        c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
    };
    let lower = id.to_lowercase();
    for fam in ["opus", "sonnet", "haiku", "fable"] {
        if lower == fam {
            return cap(fam);
        }
        if lower == format!("{fam}[1m]") {
            return format!("{} 1M", cap(fam));
        }
        if let Some(rest) = lower.strip_prefix(&format!("claude-{fam}-")) {
            let mut parts = rest.split(|c: char| !c.is_ascii_digit());
            let major = parts.next().unwrap_or("");
            if !major.is_empty() {
                let after = &rest[major.len()..];
                let minor = after.strip_prefix('-').map(|r| r.chars().take_while(char::is_ascii_digit).collect::<String>()).unwrap_or_default();
                return if minor.is_empty() { format!("{} {major}", cap(fam)) } else { format!("{} {major}.{minor}", cap(fam)) };
            }
        }
    }
    let mut out = id.to_owned();
    if lower.starts_with("gpt") {
        out = format!("GPT{}", &out[3..]);
    }
    if out.to_lowercase().ends_with("-codex") {
        out = format!("{} Codex", &out[..out.len() - 6]);
    }
    let mut c = out.chars();
    match c.next() {
        Some(f) if f.is_ascii_lowercase() => f.to_ascii_uppercase().to_string() + c.as_str(),
        _ => out,
    }
}

/// Broken-down local time (no tz crate: `localtime_r` does the work).
pub(crate) struct LocalTime {
    pub month: i32,
    pub mday: i32,
    pub wday: i32,
    pub hour: i32,
    pub min: i32,
}

pub(crate) fn local_time(secs: i64) -> LocalTime {
    #[repr(C)]
    struct Tm {
        tm_sec: i32,
        tm_min: i32,
        tm_hour: i32,
        tm_mday: i32,
        tm_mon: i32,
        tm_year: i32,
        tm_wday: i32,
        tm_yday: i32,
        tm_isdst: i32,
        tm_gmtoff: std::ffi::c_long,
        tm_zone: *const std::ffi::c_char,
    }
    unsafe extern "C" {
        fn localtime_r(t: *const i64, out: *mut Tm) -> *mut Tm;
    }
    // SAFETY: `Tm` matches `struct tm` on macOS/Linux; localtime_r fills it.
    let mut tm: Tm = unsafe { std::mem::zeroed() };
    unsafe { localtime_r(&secs, &mut tm) };
    LocalTime { month: tm.tm_mon, mday: tm.tm_mday, wday: tm.tm_wday, hour: tm.tm_hour, min: tm.tm_min }
}

pub(crate) const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

#[cfg(test)]
mod tests {
    use super::model_label;

    #[test]
    fn labels() {
        assert_eq!(model_label(Some("claude-opus-5-5")), "Opus 5.5");
        assert_eq!(model_label(Some("claude-sonnet-4-20250514")), "Sonnet 4.20250514");
        assert_eq!(model_label(Some("opus[1m]")), "Opus 1M");
        assert_eq!(model_label(Some("gpt-5.2-codex")), "GPT-5.2 Codex");
        assert_eq!(model_label(None), "—");
    }
}
