//! Settings modal: the global General toggles, session defaults (model,
//! permission mode), Appearance, Keyboard Shortcuts, and About. Every write is
//! a `POST /preferences/update` patch, as the web store's `persistPrefs` does.

use std::collections::HashMap;

use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};

use super::tokens;
use crate::api;
use crate::app::CodibyApp;
use crate::menus::MODES;
use crate::theme;
use crate::ui::icon;

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub(crate) enum Section {
    #[default]
    General,
    Appearance,
    Keyboard,
    About,
}

#[derive(Default)]
pub(crate) struct SettingsState {
    pub section: Section,
    /// `/keybindings` overrides: command id → chord (`None` unbinds).
    pub keybindings: Option<HashMap<String, Option<String>>>,
}

/// The General toggles: (pref key, default, title, hint).
pub(crate) const TOGGLES: &[(&str, bool, &str, &str)] = &[
    (
        "autoFocusBrowserOnAction",
        true,
        "Bring browser preview to front on agent actions",
        "When the agent clicks, types, scrolls, or navigates in a browser preview that isn't the active tab, switch to it so you see what's happening. Observational tools (snapshot, screenshot, evaluate, network/console reads) never trigger this.",
    ),
    (
        "interruptOnSend",
        true,
        "Interrupt the agent when sending a new message",
        if cfg!(target_os = "macos") {
            "If the agent is still working when you hit Enter, cancel the current turn and send your message right away. Off: the message waits in a queue and ships once the current turn finishes. Press ⌘↵ or Option+↵ anytime to queue without interrupting."
        } else {
            "If the agent is still working when you hit Enter, cancel the current turn and send your message right away. Off: the message waits in a queue and ships once the current turn finishes. Press Ctrl+Enter or Alt+Enter anytime to queue without interrupting."
        },
    ),
    (
        "disposableOpenOnFirstReply",
        true,
        "Open disposable bubbles on their first reply",
        "A disposable started from the bubbles launcher lands as a closed bubble and opens by itself once its first turn completes, so you can keep working meanwhile. Off: its chat opens right away.",
    ),
];

const COLOR_CHAT: (&str, bool, &str, &str) = (
    "colorChatBySession",
    true,
    "Color chat by session",
    "Give each session an accent color that tints its chat (message cards + background) in both the standard and Chat Focus layouts. Sessions inherit their group's color; set a per-session or per-group override from the right-click menu (or a pane header in focus mode).",
);
const TINT_BG: (&str, bool, &str, &str) =
    ("tintChatBackground", false, "Also tint the chat background", "Wash the whole chat area with the accent, not just the message cards.");

/// `COMMANDS` in `lib/keybindings.ts`: (id, title, category, default chord).
pub(crate) const COMMANDS: &[(&str, &str, &str, Option<&str>)] = &[
    ("command-palette", "Command Palette", "Navigation", Some("mod+k")),
    ("file-switcher", "Go to File", "Navigation", Some("mod+p")),
    ("toggle-sidebar", "Toggle Sessions Sidebar", "Navigation", Some("mod+b")),
    ("toggle-explorer", "Toggle File Explorer", "Navigation", Some("mod+shift+b")),
    ("toggle-terminals", "Toggle Terminals", "Navigation", Some("mod+j")),
    ("new-terminal", "New Terminal", "Terminal", Some("mod+t")),
    ("find-in-terminal", "Find in Terminal", "Terminal", Some("mod+f")),
    ("focus-chat-input", "Focus Chat Input", "Navigation", Some("mod+l")),
    ("find-in-chat", "Find in Chat", "Chat", Some("mod+f")),
    ("search-files", "Search Files", "Navigation", Some("mod+shift+f")),
    ("open-file", "Open File…", "Editor", Some("mod+o")),
    ("save-file", "Save File", "Editor", Some("mod+s")),
    ("new-file", "New File", "Editor", Some("mod+alt+n")),
    ("close-tab", "Close Editor / Tab", "Navigation", Some("mod+w")),
    ("toggle-markdown-preview", "Toggle Markdown Preview", "Editor", Some("mod+shift+v")),
    // ⌘N opens a standalone session; ⌘T is the one that joins the split.
    ("new-session", "New Session", "Sessions", Some("mod+n")),
    ("clear-chat", "Clear Chat", "Session", None),
    ("archive-session", "Archive Session", "Sessions", Some("mod+shift+enter")),
    ("sidebar-files", "Show Explorer Card", "Sidebar", Some("mod+shift+e")),
    ("sidebar-changes", "Show Changes Card", "Sidebar", Some("mod+shift+g")),
    ("sidebar-toolsmcp", "Show Tools & MCP Card", "Sidebar", None),
    ("sidebar-processes", "Show Processes Card", "Sidebar", None),
];

/// `mod+shift+k` → `⌘⇧K` on macOS, `Ctrl+Shift+K` on Windows/Linux.
pub(crate) fn chord_label(chord: &str) -> String {
    if cfg!(target_os = "macos") {
        chord
            .split('+')
            .map(|seg| match seg {
                "mod" => "⌘".to_string(),
                "alt" => "⌥".to_string(),
                "shift" => "⇧".to_string(),
                "ctrl" => "⌃".to_string(),
                "enter" => "↵".to_string(),
                "escape" => "Esc".to_string(),
                k if k.chars().count() == 1 => k.to_uppercase(),
                k => {
                    let mut c = k.chars();
                    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
                }
            })
            .collect()
    } else {
        chord
            .split('+')
            .map(|seg| match seg {
                "mod" | "ctrl" => "Ctrl".to_string(),
                "alt" => "Alt".to_string(),
                "shift" => "Shift".to_string(),
                "enter" => "Enter".to_string(),
                "escape" => "Esc".to_string(),
                k if k.chars().count() == 1 => k.to_uppercase(),
                k => {
                    let mut c = k.chars();
                    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
                }
            })
            .collect::<Vec<_>>()
            .join("+")
    }
}

impl CodibyApp {
    pub(crate) fn settings_open(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let port = api::server_port();
        cx.spawn(async move |this, cx| {
            let res = cx.background_executor().spawn(async move { api::get_json(port, "/keybindings") }).await;
            let _ = this.update(cx, |this, cx| {
                let map = res
                    .ok()
                    .and_then(|v| v.as_object().cloned())
                    .map(|o| o.into_iter().map(|(k, v)| (k, v.as_str().map(str::to_owned))).collect())
                    .unwrap_or_default();
                this.overlays.settings.keybindings = Some(map);
                cx.notify();
            });
        })
        .detach();
    }

    fn pref_bool(&self, key: &str, default: bool) -> bool {
        self.overlays.prefs.get(key).and_then(Value::as_bool).unwrap_or(default)
    }

    fn pref_str(&self, key: &str) -> Option<&str> {
        self.overlays.prefs.get(key).and_then(Value::as_str)
    }

    fn set_default_model(&mut self, id: &str, cx: &mut Context<Self>) {
        let mut next = self.overlays.prefs.get("defaultModels").and_then(Value::as_object).cloned().unwrap_or_default();
        next.insert("claude".into(), json!(id));
        self.default_models.insert("claude".into(), id.to_owned());
        self.put_prefs(json!({ "defaultModels": next }), cx);
    }

    fn set_default_mode(&mut self, id: &str, cx: &mut Context<Self>) {
        self.default_permission_mode = Some(id.to_owned());
        self.put_prefs(json!({ "defaultPermissionMode": id }), cx);
    }

    pub(crate) fn render_settings(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let section = self.overlays.settings.section.clone();
        let crumb = match &section {
            Section::General => "General",
            Section::Appearance => "Appearance",
            Section::Keyboard => "Keyboard Shortcuts",
            Section::About => "About",
        };

        let titlebar = div()
            .h(px(44.))
            .flex_none()
            .px(px(16.))
            .flex()
            .items_center()
            .justify_between()
            .border_b_1()
            .border_color(theme::border())
            .bg(linear_gradient(180., linear_color_stop(hsla(0., 0., 1., 0.02), 0.), linear_color_stop(hsla(0., 0., 1., 0.), 1.)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme::zinc_100())
                    .child(icon(IconName::Settings, 14., theme::zinc_400()))
                    .child("Settings")
                    .child(div().mx(px(4.)).font_weight(FontWeight::NORMAL).text_color(theme::zinc_600()).child("/"))
                    .child(div().font_weight(FontWeight::MEDIUM).text_color(theme::zinc_300()).child(crumb)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .text_size(px(11.))
                            .text_color(theme::zinc_500())
                            .child("Press")
                            .child(
                                div()
                                    .px(px(6.))
                                    .rounded(px(4.))
                                    .bg(theme::surface_lighter())
                                    .border_1()
                                    .border_b_2()
                                    .border_color(theme::border())
                                    .font_family(theme::FONT_MONO)
                                    .text_size(px(10.5))
                                    .text_color(theme::zinc_400())
                                    .child("Esc"),
                            )
                            .child("to close"),
                    )
                    .child(super::close_button("settings-close").on_click(cx.listener(|this, _, window, cx| this.close_modal(window, cx)))),
            );

        // Sidebar nav.
        let nav_item = |id: &'static str, glyph: IconName, label: &'static str, target: Section| {
            let active = section == target;
            div()
                .id(id)
                .w_full()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(10.))
                .py(px(6.))
                .my(px(1.))
                .rounded(px(6.))
                .border_1()
                .text_size(px(12.5))
                .cursor_pointer()
                .map(|d| {
                    if active {
                        d.bg(theme::surface_lighter()).text_color(theme::zinc_100()).border_color(theme::border_light())
                    } else {
                        d.text_color(theme::zinc_400()).border_color(transparent_black()).hover(|s| s.text_color(theme::zinc_200()).bg(theme::surface_light()))
                    }
                })
                .child(icon(glyph, 14., if active { theme::zinc_300() } else { theme::zinc_500() }))
                .child(div().flex_1().truncate().child(label))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.overlays.settings.section = target.clone();
                    cx.notify();
                }))
        };
        let aside = div()
            .id("settings-nav")
            .w(px(240.))
            .flex_none()
            .h_full()
            .bg(theme::base())
            .border_r_1()
            .border_color(theme::border())
            .overflow_y_scroll()
            .py(px(8.))
            .px(px(8.))
            .flex()
            .flex_col()
            .child(nav_label("Global"))
            .child(nav_item("set-general", IconName::Settings, "General", Section::General))
            .child(nav_item("set-appearance", IconName::Palette, "Appearance", Section::Appearance))
            .child(nav_item("set-keyboard", IconName::Keyboard, "Keyboard Shortcuts", Section::Keyboard))
            .child(nav_label("Other"))
            .child(nav_item("set-about", IconName::ExternalLink, "About", Section::About));

        let content: AnyElement = match &section {
            Section::General => self.render_settings_general(cx).into_any_element(),
            Section::Appearance => self.render_settings_appearance(cx).into_any_element(),
            Section::Keyboard => self.render_settings_keyboard().into_any_element(),
            Section::About => div()
                .child(section_header("About", None))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .text_size(px(12.5))
                        .text_color(theme::zinc_400())
                        .child("Codiby Code · native shell")
                        .child(div().text_color(theme::zinc_500()).child(format!("Built with GPUI. Version {}.", env!("CARGO_PKG_VERSION")))),
                )
                .into_any_element(),
        };
        let main = div()
            .id("settings-main")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .bg(theme::surface())
            .child(div().px(px(32.)).pt(px(24.)).pb(px(32.)).child(content));

        let footer = div()
            .h(px(52.))
            .flex_none()
            .px(px(24.))
            .flex()
            .items_center()
            .justify_between()
            .bg(theme::base())
            .border_t_1()
            .border_color(theme::border())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .text_size(px(11.5))
                    .text_color(theme::zinc_500())
                    .child(icon(IconName::Check, 12., theme::emerald_400()))
                    .child("All changes saved"),
            )
            .child(
                div()
                    .id("settings-done")
                    .px(px(16.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .bg(tokens::violet_600())
                    .border_1()
                    .border_color(tokens::violet_600())
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(white())
                    .hover(|s| s.bg(tokens::violet_500()))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, window, cx| this.close_modal(window, cx)))
                    .child("Done"),
            );

        super::modal_frame()
            .child(titlebar)
            .child(div().flex_1().min_h_0().flex().child(aside).child(main))
            .child(footer)
    }

    fn render_settings_general(&self, cx: &mut Context<Self>) -> Div {
        let mut col = div().flex().flex_col().gap(px(12.));
        for &(key, default, title, hint) in TOGGLES {
            col = col.child(self.switch_card(key, default, title, hint, cx));
        }
        let color_on = self.pref_bool(COLOR_CHAT.0, COLOR_CHAT.1);
        let tint_on = self.pref_bool(TINT_BG.0, TINT_BG.1);
        let mut color_card = div()
            .rounded(px(6.))
            .bg(theme::surface_light())
            .border_1()
            .border_color(theme::border())
            .child(switch_row("toggle-colorChatBySession", COLOR_CHAT.2, COLOR_CHAT.3, color_on, false).on_click(cx.listener(move |this, _, _, cx| {
                this.put_prefs(json!({ "colorChatBySession": !color_on }), cx);
            })));
        if color_on {
            color_card = color_card.child(
                switch_row("toggle-tintChatBackground", TINT_BG.2, TINT_BG.3, tint_on, true).border_t_1().border_color(theme::border()).on_click(cx.listener(move |this, _, _, cx| {
                    this.put_prefs(json!({ "tintChatBackground": !tint_on }), cx);
                })),
            );
        }
        color_card = color_card.child(
            div()
                .px(px(12.))
                .pb(px(12.))
                .pt(px(8.))
                .child(div().mb(px(6.)).text_size(px(10.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::zinc_500()).child("PREVIEW"))
                .child(chat_preview(color_on.then(|| rgb(0x7c5cff)), tint_on)),
        );
        col = col.child(color_card);

        // Session defaults: what new sessions start with (the composer's
        // "New sessions: …" choices).
        let current_model = self.overlays.prefs.get("defaultModels").and_then(|m| m["claude"].as_str()).map(str::to_owned);
        let mut models = div().flex().flex_wrap().gap(px(6.));
        let mut choices: Vec<(String, String)> = self.model_choices.iter().map(|m| (m.id.clone(), m.label.clone())).collect();
        if let Some(cur) = &current_model {
            if !choices.iter().any(|(id, _)| id == cur) {
                choices.insert(0, (cur.clone(), self.model_label(cur)));
            }
        }
        if choices.is_empty() {
            models = models.child(div().text_size(px(12.)).text_color(theme::zinc_500()).child("No models reported yet — start a Claude session once."));
        }
        for (i, (id, label)) in choices.into_iter().enumerate() {
            let active = current_model.as_deref() == Some(id.as_str());
            models = models.child(option_pill(("set-model", i), &label, active).on_click(cx.listener(move |this, _, _, cx| this.set_default_model(&id, cx))));
        }
        let mode = self.pref_str("defaultPermissionMode").unwrap_or("default").to_owned();
        let mut modes = div().flex().flex_wrap().gap(px(6.));
        for (i, (id, label)) in MODES.iter().enumerate() {
            let active = mode == *id;
            modes = modes.child(option_pill(("set-mode", i), label, active).on_click(cx.listener(move |this, _, _, cx| this.set_default_mode(id, cx))));
        }

        div()
            .child(section_header("General", Some("App-wide behavior. Per-project overrides live under each project in the sidebar to the left.")))
            .child(col)
            .child(div().mt(px(32.)).child(section_header("Session defaults", Some("Applied when you start a new session."))))
            .child(field("Default model", Some("Claude model new sessions start with."), models))
            .child(field("Default permission mode", Some("The mode new sessions start in."), modes).border_t_1().border_color(theme::border()).pt(px(14.)))
    }

    fn switch_card(&self, key: &'static str, default: bool, title: &str, hint: &str, cx: &mut Context<Self>) -> Stateful<Div> {
        let on = self.pref_bool(key, default);
        switch_row(SharedString::from(format!("toggle-{key}")), title, hint, on, false)
            .rounded(px(6.))
            .bg(theme::surface_light())
            .border_1()
            .border_color(theme::border())
            .hover(|s| s.border_color(theme::border_light()))
            .on_click(cx.listener(move |this, _, _, cx| this.put_prefs(json!({ key: !on }), cx)))
    }

    fn render_settings_appearance(&self, cx: &mut Context<Self>) -> Div {
        let light = self.pref_str("theme") == Some("light");
        let mut themes = div().flex().gap(px(6.));
        for (i, (id, label, glyph)) in [("dark", "Dark", IconName::Moon), ("light", "Light", IconName::Sun)].into_iter().enumerate() {
            let active = (id == "light") == light;
            themes = themes.child(option_pill(("set-theme", i), label, active).child(icon(glyph, 13., if active { tokens::violet_300() } else { theme::zinc_500() })).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.put_prefs(json!({ "theme": id }), cx);
                    this.apply_theme(id == "light", cx);
                },
            )));
        }
        let width = self.pref_str("chatWidth").unwrap_or("standard").to_owned();
        let mut widths = div().flex().gap(px(6.));
        for (i, (id, label)) in [("compact", "Compact"), ("standard", "Standard"), ("full", "Full width")].into_iter().enumerate() {
            widths = widths.child(option_pill(("set-width", i), label, width == id).on_click(cx.listener(move |this, _, _, cx| this.put_prefs(json!({ "chatWidth": id }), cx))));
        }
        div()
            .child(section_header("Appearance", Some("How the app looks. Shared with the web and desktop apps on this machine.")))
            .child(field("Theme", Some("Light or dark appearance."), themes))
            .child(field("Chat width", Some("How wide the chat column (messages + composer) may grow."), widths).border_t_1().border_color(theme::border()).pt(px(14.)))
    }

    fn render_settings_keyboard(&self) -> Div {
        let overrides = self.overlays.settings.keybindings.clone().unwrap_or_default();
        let mut rows = div().rounded(px(6.)).border_1().border_color(theme::border()).overflow_hidden().child(
            div()
                .flex()
                .px(px(12.))
                .py(px(8.))
                .bg(theme::surface_light())
                .text_size(px(10.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::zinc_500())
                .child(div().flex_1().child("ACTION"))
                .child(div().w(px(140.)).child("SHORTCUT")),
        );
        for (id, title, category, default) in COMMANDS {
            let chord = match overrides.get(*id) {
                Some(v) => v.clone(),
                None => default.map(str::to_owned),
            };
            let custom = overrides.contains_key(*id);
            rows = rows.child(
                div()
                    .flex()
                    .items_center()
                    .px(px(12.))
                    .py(px(7.))
                    .border_t_1()
                    .border_color(theme::border())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_size(px(12.5)).text_color(theme::zinc_200()).child(title.to_string()))
                            .child(div().text_size(px(10.5)).text_color(theme::zinc_600()).child(category.to_string())),
                    )
                    .child(
                        div()
                            .w(px(140.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(match &chord {
                                Some(c) => crate::ui::kbd(chord_label(c)).text_size(px(11.)).h(px(20.)).px(px(6.)).font_family(theme::FONT_MONO).into_any_element(),
                                None => div().text_size(px(11.)).text_color(theme::zinc_600()).child("—").into_any_element(),
                            })
                            .when(custom, |d| d.child(div().text_size(px(10.)).text_color(tokens::violet_300()).child("custom"))),
                    ),
            );
        }
        div()
            .child(section_header("Keyboard shortcuts", Some("Global commands and their chords, including your overrides from ~/.codiby/keybindings.json. Rebind them from the web app.")))
            .child(rows)
    }

}

// ── Building blocks ────────────────────────────────────────────────────────

fn nav_label(text: &str) -> Div {
    div().px(px(10.)).pt(px(12.)).pb(px(6.)).text_size(px(10.)).text_color(theme::zinc_500()).child(text.to_uppercase())
}

fn section_header(title: &str, subtitle: Option<&str>) -> Div {
    div()
        .mb(px(16.))
        .child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::zinc_200()).child(title.to_owned()))
        .when_some(subtitle, |d, s| d.child(div().mt(px(4.)).max_w(px(560.)).text_size(px(12.)).text_color(theme::zinc_500()).child(s.to_owned())))
}

/// `Field`: 220px label column, control on the right.
fn field(label: &str, hint: Option<&str>, control: impl IntoElement) -> Div {
    div()
        .flex()
        .items_start()
        .gap(px(24.))
        .pb(px(14.))
        .child(
            div()
                .w(px(220.))
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(4.))
                .text_size(px(12.5))
                .text_color(theme::zinc_200())
                .child(label.to_owned())
                .when_some(hint, |d, h| d.child(div().text_size(px(11.5)).line_height(relative(1.375)).text_color(theme::zinc_500()).child(h.to_owned()))),
        )
        .child(div().flex_1().min_w_0().child(control))
}

fn option_pill(id: impl Into<ElementId>, label: &str, active: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(6.))
        .px(px(12.))
        .py(px(6.))
        .rounded(px(6.))
        .border_1()
        .text_size(px(12.5))
        .cursor_pointer()
        .map(|d| {
            if active {
                d.bg(theme::alpha(tokens::violet_500(), 0.12)).border_color(theme::alpha(tokens::violet_500(), 0.5)).text_color(theme::zinc_100())
            } else {
                d.bg(theme::surface_light()).border_color(theme::border()).text_color(theme::zinc_400()).hover(|s| s.border_color(theme::border_light()).text_color(theme::zinc_200()))
            }
        })
        .child(label.to_owned())
}

/// HeroUI `Switch` row: title, hint, and the track on the right.
fn switch_row(id: impl Into<ElementId>, title: &str, hint: &str, on: bool, nested: bool) -> Stateful<Div> {
    div()
        .id(id)
        .w_full()
        .flex()
        .items_center()
        .gap(px(12.))
        .px(px(12.))
        .py(px(if nested { 8. } else { 10. }))
        .cursor_pointer()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().text_size(px(if nested { 12. } else { 12.5 })).text_color(if nested { theme::zinc_200() } else { theme::zinc_100() }).child(title.to_owned()))
                .child(div().mt(px(2.)).text_size(px(11.)).text_color(theme::zinc_500()).child(hint.to_owned())),
        )
        .child(switch_track(on))
}

fn switch_track(on: bool) -> Div {
    div()
        .relative()
        .flex_none()
        .w(px(40.))
        .h(px(24.))
        .rounded_full()
        .bg(if on { tokens::violet_500() } else { theme::zinc_700() })
        .child(div().absolute().top(px(3.)).left(px(if on { 19. } else { 3. })).size(px(18.)).rounded_full().bg(white()).shadow_sm())
}

/// `ChatColorPreview`: a two-message mock of a tinted pane.
fn chat_preview(accent: Option<Rgba>, tint: bool) -> Div {
    let frame = div().rounded(px(8.)).border_1().overflow_hidden().map(|d| match accent {
        Some(a) => d.border_color(theme::alpha(a, 0x55 as f32 / 255.)),
        None => d.border_color(theme::border()).bg(theme::base()),
    });
    frame
        .when_some(accent, |d, a| d.child(div().h(px(2.)).bg(a)))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(10.))
                .h(px(28.))
                .border_b_1()
                .border_color(theme::alpha(theme::border(), 0.6))
                .when_some(accent, |d, a| d.child(div().size(px(8.)).rounded_full().bg(a)))
                .child(div().text_size(px(11.)).font_weight(FontWeight::MEDIUM).text_color(theme::zinc_300()).child("Partner-mapping"))
                .child(div().ml_auto().text_size(px(10.)).font_family(theme::FONT_MONO).text_color(theme::zinc_600()).child("~/src/up")),
        )
        .child(
            div()
                .px(px(12.))
                .py(px(10.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .when_some(accent.filter(|_| tint), |d, a| d.bg(theme::alpha(a, 0x0d as f32 / 255.)))
                .child(div().text_size(px(12.)).text_color(theme::zinc_300()).child("Sure — I’ll wire up the mapping sync now."))
                .child(
                    div().flex().justify_end().child(
                        div()
                            .max_w(relative(0.8))
                            .rounded(px(16.))
                            .px(px(12.))
                            .py(px(6.))
                            .bg(match accent {
                                Some(a) => theme::alpha(a, 0x26 as f32 / 255.),
                                None => theme::alpha(rgb(0x155dfc), 0.15),
                            })
                            .text_size(px(12.))
                            .text_color(theme::zinc_200())
                            .child("Perfect, go ahead."),
                    ),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::chord_label;

    #[test]
    fn chords_render_mac_style() {
        if cfg!(target_os = "macos") {
            assert_eq!(chord_label("mod+k"), "⌘K");
            assert_eq!(chord_label("mod+shift+enter"), "⌘⇧↵");
            assert_eq!(chord_label("alt+f"), "⌥F");
        } else {
            assert_eq!(chord_label("mod+k"), "Ctrl+K");
            assert_eq!(chord_label("mod+shift+enter"), "Ctrl+Shift+Enter");
            assert_eq!(chord_label("alt+f"), "Alt+F");
        }
    }
}
