//! Window overlays opened from the sidebar footer: Memory (`MemoryModal.tsx`),
//! Skills (`SkillsModal.tsx`), Settings (`ProjectSettingsModal.tsx`) and the
//! Usage popover (`UsagePopover.tsx`). Each renders a scrim over the whole
//! window with an occluding panel, like the command palette.

pub(crate) mod memory;
pub(crate) mod settings;
pub(crate) mod skills;
pub(crate) mod usage;

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::Value;

use crate::api;
use crate::app::CodibyApp;
use crate::theme;
use crate::ui::icon;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Modal {
    Memory,
    Skills,
    Settings,
}

#[derive(Default)]
pub(crate) struct Overlays {
    pub modal: Option<Modal>,
    /// Focus target for the open modal, so Escape reaches it with no input focused.
    pub focus: Option<FocusHandle>,
    /// The last `preferences` frame, verbatim (Settings reads and patches it).
    pub prefs: Value,
    pub memory: memory::MemoryState,
    pub skills: skills::SkillsState,
    pub settings: settings::SettingsState,
    pub usage: usage::UsageState,
}

/// Tailwind v4 accents the overlays use that `theme.rs` does not carry.
pub(crate) mod tokens {
    use gpui_kit::{Rgba, rgb};

    pub fn violet_300() -> Rgba { rgb(0xc4b4ff) }
    pub fn violet_400() -> Rgba { rgb(0xa684ff) }
    pub fn violet_500() -> Rgba { rgb(0x8e51ff) }
    pub fn violet_600() -> Rgba { rgb(0x7f22fe) }
    pub fn violet_700() -> Rgba { rgb(0x7008e7) }
    pub fn teal_300() -> Rgba { rgb(0x46ecd5) }
    pub fn teal_400() -> Rgba { rgb(0x00d5be) }
    pub fn green_400_dot() -> Rgba { rgb(0x4ade80) }
    pub fn claude_mark() -> Rgba { rgb(0xd97757) }
}

/// Hook for the light theme: persisting `theme` already works; the native
/// palette switch lands with the theme rewrite.
pub(crate) fn apply_theme(light: bool) {
    // TODO: call `crate::theme::set_light(light)` once theme.rs exposes it.
    let _ = light;
}

impl CodibyApp {
    pub(crate) fn open_modal(&mut self, modal: Modal, window: &mut Window, cx: &mut Context<Self>) {
        self.overlays.usage.open = false;
        self.overlays.modal = Some(modal);
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        self.overlays.focus = Some(focus);
        match modal {
            Modal::Memory => self.memory_open(window, cx),
            Modal::Skills => self.skills_open(window, cx),
            Modal::Settings => self.settings_open(window, cx),
        }
        cx.notify();
    }

    pub(crate) fn close_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.overlays.modal = None;
        self.overlays.focus = None;
        self.composer.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    /// Hook for `on_event`'s `Connected`.
    pub(crate) fn overlays_on_connected(&mut self, cx: &mut Context<Self>) {
        self.usage_start(cx);
    }

    /// Hook for `on_event`'s `Preferences`.
    pub(crate) fn overlays_on_prefs(&mut self, prefs: &Value) {
        let light = prefs.get("theme").and_then(Value::as_str) == Some("light");
        let was_light = self.overlays.prefs.get("theme").and_then(Value::as_str) == Some("light");
        self.overlays.prefs = prefs.clone();
        if light != was_light {
            apply_theme(light);
        }
    }

    /// Writes a preferences patch (`PUT /preferences`, as `persistPrefs` does)
    /// and applies it locally so the UI does not wait for the broadcast.
    pub(crate) fn put_prefs(&mut self, patch: Value, cx: &mut Context<Self>) {
        if let (Some(obj), Some(p)) = (self.overlays.prefs.as_object_mut(), patch.as_object()) {
            for (k, v) in p {
                obj.insert(k.clone(), v.clone());
            }
        } else if self.overlays.prefs.is_null() {
            self.overlays.prefs = patch.clone();
        }
        let port = api::server_port();
        cx.background_executor()
            .spawn(async move {
                if let Err(e) = api::send_json(port, "PUT", "/preferences", &patch) {
                    eprintln!("codiby: preferences write: {e}");
                }
            })
            .detach();
        cx.notify();
    }

    /// The open modal (plus the Usage popover), over the whole window.
    pub(crate) fn render_overlays(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        if let Some(p) = self.render_usage_popover(cx) {
            out.push(p);
        }
        let Some(modal) = self.overlays.modal else { return out };
        let panel = match modal {
            Modal::Memory => self.render_memory(window, cx).into_any_element(),
            Modal::Skills => self.render_skills(window, cx).into_any_element(),
            Modal::Settings => self.render_settings(window, cx).into_any_element(),
        };
        let focus = self.overlays.focus.clone();
        let wrapper = div()
            .id("modal-panel")
            .occlude()
            .size_full()
            .max_w(px(if modal == Modal::Settings { 1180. } else { 1240. }))
            .max_h(px(if modal == Modal::Settings { 780. } else { 740. }))
            .when_some(focus, |d, f| d.track_focus(&f))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key == "escape" {
                    this.modal_escape(window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(panel);
        out.push(
            div()
                .id("modal-scrim")
                .absolute()
                .inset_0()
                .bg(hsla(0., 0., 0., 0.55))
                .flex()
                .items_center()
                .justify_center()
                .p(px(16.))
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.modal_escape(window, cx)))
                .child(wrapper)
                .into_any_element(),
        );
        out
    }

    /// Escape or a click on the scrim: modals with unsaved edits ask first.
    fn modal_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let ok = match self.overlays.modal {
            Some(Modal::Memory) => self.memory_can_close(cx),
            Some(Modal::Skills) => self.skills_can_close(cx),
            _ => true,
        };
        if ok {
            self.close_modal(window, cx);
        }
        cx.notify();
    }
}

// ── Shared pieces ──────────────────────────────────────────────────────────

/// The `bg-surface border border-border-light rounded-xl shadow-2xl` frame.
pub(crate) fn modal_frame() -> Div {
    div()
        .relative()
        .size_full()
        .flex()
        .flex_col()
        .bg(theme::surface())
        .border_1()
        .border_color(theme::border_light())
        .rounded(px(12.))
        .overflow_hidden()
        .shadow(vec![BoxShadow {
            color: hsla(0., 0., 0., 0.5),
            offset: point(px(0.), px(25.)),
            blur_radius: px(50.),
            spread_radius: px(-12.),
            inset: false,
        }])
}

/// 52px header row: glyph, title, muted count.
pub(crate) fn modal_header(glyph: IconName, title: &str, count: String) -> Div {
    div()
        .h(px(52.))
        .flex_none()
        .px(px(16.))
        .flex()
        .items_center()
        .gap(px(10.))
        .border_b_1()
        .border_color(theme::border())
        .child(icon(glyph, 18., tokens::violet_300()))
        .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::zinc_100()).child(title.to_owned()))
        .child(div().text_size(px(11.)).text_color(theme::zinc_600()).child(count))
}

/// The 28×28 close button.
pub(crate) fn close_button(id: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(28.))
        .flex_none()
        .rounded(px(6.))
        .flex()
        .items_center()
        .justify_center()
        .text_color(theme::zinc_500())
        .hover(|s| s.bg(theme::surface_lighter()).text_color(theme::zinc_200()))
        .cursor_pointer()
        .child(Icon::new(IconName::X).size(px(15.)))
}

/// `text-[10px] uppercase tracking-wider text-zinc-600 font-semibold`.
pub(crate) fn eyebrow(text: &str) -> Div {
    div().text_size(px(10.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::zinc_600()).child(text.to_uppercase())
}

/// The coloured uppercase tag (`text-[9px] … bg-<c>-400/15 text-<c>-300`).
pub(crate) fn tag(text: &str, fg: Rgba, bg: Rgba) -> Div {
    div()
        .flex_none()
        .px(px(6.))
        .py(px(1.))
        .rounded(px(4.))
        .bg(bg)
        .text_size(px(9.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(fg)
        .child(text.to_uppercase())
}

/// Tag colours by name: memory types, providers, skill sources.
pub(crate) fn tag_colors(kind: &str) -> (Rgba, Rgba) {
    let (fg, base) = match kind {
        "user" | "codex" => (theme::sky_300(), theme::sky_400()),
        "feedback" | "agent" => (theme::amber_300(), theme::amber_400()),
        "project" | "claude" => (tokens::violet_300(), tokens::violet_400()),
        "reference" | "opencode" => (tokens::teal_300(), tokens::teal_400()),
        _ => return (theme::zinc_400(), theme::surface_lighter()),
    };
    (fg, theme::alpha(base, 0.15))
}

/// The small pill switch (`w-7 h-4`) used in the Memory header.
pub(crate) fn mini_switch(on: bool) -> Div {
    div()
        .relative()
        .flex_none()
        .w(px(28.))
        .h(px(16.))
        .rounded_full()
        .bg(if on { tokens::violet_500() } else { theme::zinc_700() })
        .child(div().absolute().top(px(2.)).left(px(if on { 14. } else { 2. })).size(px(12.)).rounded_full().bg(gpui_kit::white()))
}

/// Filter chip (`text-[11px] px-2.5 py-1 rounded capitalize border`).
pub(crate) fn chip(id: impl Into<ElementId>, label: &str, active: bool, violet: bool) -> Stateful<Div> {
    let mut label_s = label.to_owned();
    if let Some(f) = label_s.get_mut(0..1) {
        f.make_ascii_uppercase();
    }
    div()
        .id(id)
        .px(px(10.))
        .py(px(if violet { 2. } else { 4. }))
        .rounded(px(4.))
        .border_1()
        .text_size(px(11.))
        .cursor_pointer()
        .map(|d| match (active, violet) {
            (true, true) => d.border_color(theme::alpha(tokens::violet_400(), 0.4)).text_color(tokens::violet_300()).bg(theme::alpha(tokens::violet_400(), 0.1)),
            (true, false) => d.border_color(theme::border_light()).text_color(theme::zinc_200()).bg(theme::surface_lighter()),
            (false, true) => d.border_color(theme::border()).text_color(theme::zinc_500()).hover(|s| s.text_color(theme::zinc_300())),
            (false, false) => d.border_color(gpui_kit::transparent_black()).text_color(theme::zinc_500()).hover(|s| s.text_color(theme::zinc_300())),
        })
        .child(label_s)
}

/// Primary (violet) / secondary (outlined) 28px buttons.
pub(crate) fn button(id: impl Into<ElementId>, label: impl Into<SharedString>, primary: bool, enabled: bool) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(28.))
        .px(px(12.))
        .rounded(px(6.))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .map(|d| {
            if primary {
                d.bg(tokens::violet_600()).text_color(gpui_kit::white()).when(enabled, |d| d.hover(|s| s.bg(tokens::violet_700())))
            } else {
                d.border_1().border_color(theme::border_light()).text_color(theme::zinc_300()).when(enabled, |d| d.hover(|s| s.text_color(theme::zinc_100())))
            }
        })
        .when(!enabled, |d| d.opacity(0.4))
        .when(enabled, |d| d.cursor_pointer())
        .child(label.into())
}

/// `bg-base border border-border rounded-md` search box around an input.
pub(crate) fn search_box(input: &Entity<gpui_kit::component::input::InputState>) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .bg(theme::base())
        .border_1()
        .border_color(theme::border())
        .rounded(px(6.))
        .px(px(10.))
        .py(px(5.))
        .child(icon(IconName::Search, 14., theme::zinc_600()))
        .child(
            div().flex_1().min_w_0().child(
                gpui_kit::component::input::Input::new(input).appearance(false).p_0().text_size(px(12.)).text_color(theme::zinc_200()),
            ),
        )
}

/// `ago` in `MemoryModal.tsx`: just now, 5 min ago, 3 h ago, 2 d ago.
pub(crate) fn ago_long(ms: f64, now: f64) -> String {
    if ms <= 0.0 {
        return String::new();
    }
    let s = ((now - ms) / 1000.0).max(0.0);
    if s < 60.0 {
        "just now".into()
    } else if s < 3600.0 {
        format!("{} min ago", (s / 60.0).floor())
    } else if s < 86400.0 {
        format!("{} h ago", (s / 3600.0).floor())
    } else {
        format!("{} d ago", (s / 86400.0).floor())
    }
}

/// Query-string escaping for the REST helpers.
pub(crate) fn qs(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{ago_long, qs};

    #[test]
    fn ago_long_buckets() {
        let now = 10_000_000_000.0;
        assert_eq!(ago_long(0.0, now), "");
        assert_eq!(ago_long(now - 5_000.0, now), "just now");
        assert_eq!(ago_long(now - 5.0 * 60_000.0, now), "5 min ago");
        assert_eq!(ago_long(now - 3.0 * 3_600_000.0, now), "3 h ago");
        assert_eq!(ago_long(now - 2.0 * 86_400_000.0, now), "2 d ago");
    }

    #[test]
    fn qs_escapes() {
        assert_eq!(qs("a b/c=d"), "a%20b%2Fc%3Dd");
    }
}

#[cfg(feature = "snapshot")]
impl CodibyApp {
    /// `CODIBY_SNAPSHOT_MODAL`: opens the overlay named first.
    pub fn snapshot_modal(&mut self, spec: &str, window: &mut Window, cx: &mut Context<Self>) {
        match spec.split(':').next().unwrap_or("") {
            "memory" => self.open_modal(Modal::Memory, window, cx),
            "skills" => self.open_modal(Modal::Skills, window, cx),
            "settings" => self.open_modal(Modal::Settings, window, cx),
            "usage" => {
                self.overlays.usage.open = true;
                self.usage_load(true, cx);
            }
            _ => {}
        }
        cx.notify();
    }

    /// Second step, once the overlay has loaded: picks the row the spec names.
    pub fn snapshot_modal_pick(&mut self, spec: &str, window: &mut Window, cx: &mut Context<Self>) {
        let parts: Vec<&str> = spec.split(':').collect();
        match parts.as_slice() {
            ["settings", "project", n, rest @ ..] => {
                let groups: Vec<String> = self.overlays.prefs.get("tabGroups").and_then(Value::as_object).map(|o| o.keys().cloned().collect()).unwrap_or_default();
                if let Some(g) = n.parse::<usize>().ok().and_then(|i| groups.get(i)) {
                    self.overlays.settings.section = settings::Section::Project(g.clone());
                    self.overlays.settings.project_tab = match rest.first() {
                        Some(&"defaults") => settings::ProjectTab::Defaults,
                        Some(&"sessions") => settings::ProjectTab::Sessions,
                        _ => settings::ProjectTab::General,
                    };
                }
            }
            ["settings", s, ..] => {
                self.overlays.settings.section = match *s {
                    "appearance" => settings::Section::Appearance,
                    "keyboard" => settings::Section::Keyboard,
                    "tab-groups" => settings::Section::TabGroups,
                    "about" => settings::Section::About,
                    _ => settings::Section::General,
                }
            }
            ["memory", n, rest @ ..] => {
                let key = self.overlays.memory.memory.as_ref().and_then(|m| n.parse::<usize>().ok().and_then(|i| m.projects.get(i)).map(|p| p.key.clone()));
                if let Some(k) = key {
                    self.snapshot_memory_project(k, window, cx);
                }
                self.overlays.memory.editing = rest.first() == Some(&"edit");
            }
            ["skills", n, ..] => self.snapshot_skill(n.parse().unwrap_or(0), window, cx),
            _ => {}
        }
        cx.notify();
    }
}
