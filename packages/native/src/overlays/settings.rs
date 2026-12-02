//! Settings modal (`ProjectSettingsModal.tsx`): the global General toggles,
//! session defaults (model, permission mode), Appearance, a read-only list
//! of keyboard shortcuts, and per-project pages (identity, default model,
//! member sessions). Every write is a `PUT /preferences` patch, as the web
//! store's `persistPrefs` does.

use std::collections::HashMap;

use gpui_kit::assets::IconName;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use serde_json::{Value, json};

use super::{apply_theme, tokens};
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
    TabGroups,
    About,
    Project(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(crate) enum ProjectTab {
    #[default]
    General,
    Defaults,
    Sessions,
}

#[derive(Default)]
pub(crate) struct SettingsState {
    pub section: Section,
    pub project_tab: ProjectTab,
    /// `/keybindings` overrides: command id → chord (`None` unbinds).
    pub keybindings: Option<HashMap<String, Option<String>>>,
}

/// The General toggles: (pref key, default, title, hint).
pub(crate) const TOGGLES: &[(&str, bool, &str, &str)] = &[
    ("autoGroupSessions", false, "Auto-group new sessions", "Bucket new sessions into a tab group named after the project folder."),
    (
        "groupSessionsByWorktree",
        true,
        "Auto-group new sessions by branch",
        "When a new session opens in a worktree that already holds another one, both move into a subgroup of the project named after the branch. It's an ordinary group from then on — rename it, move it, or drag sessions out and they stay out. Sessions in the repo itself stay directly in the project group.",
    ),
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
        "If the agent is still working when you hit Enter, cancel the current turn and send your message right away. Off: the message waits in a queue and ships once the current turn finishes. Press ⌘↵ or Option+↵ anytime to queue without interrupting.",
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
    ("new-file", "New File", "Editor", Some("mod+n")),
    ("close-tab", "Close Editor / Tab", "Navigation", Some("mod+w")),
    ("toggle-markdown-preview", "Toggle Markdown Preview", "Editor", Some("mod+shift+v")),
    ("new-session", "New Session", "Sessions", None),
    ("clear-chat", "Clear Chat", "Session", None),
    ("archive-session", "Archive Session", "Sessions", Some("mod+shift+enter")),
    ("sidebar-files", "Show Explorer Card", "Sidebar", Some("mod+shift+e")),
    ("sidebar-changes", "Show Changes Card", "Sidebar", Some("mod+shift+g")),
    ("sidebar-toolsmcp", "Show Tools & MCP Card", "Sidebar", None),
    ("sidebar-processes", "Show Processes Card", "Sidebar", None),
    ("sidebar-prs", "Show Pull Requests Card", "Sidebar", None),
];

/// `mod+shift+k` → `⌘⇧K`, the way the web editor shows chords on macOS.
pub(crate) fn chord_label(chord: &str) -> String {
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
}

/// A group patch merged the way `handlePatchGroup` does: `None` deletes the key.
pub(crate) fn patch_group(groups: &Value, id: &str, key: &str, value: Option<Value>) -> Option<Value> {
    let mut all = groups.as_object()?.clone();
    let g = all.get_mut(id)?.as_object_mut()?;
    match value {
        Some(v) if v != json!("") => {
            g.insert(key.into(), v);
        }
        _ => {
            g.remove(key);
        }
    }
    Some(Value::Object(all))
}

fn group_hex(color: Option<&str>) -> Rgba {
    color.and_then(crate::tree::group_hex).map(rgb).unwrap_or(rgb(0xa78bfa))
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

    fn tab_groups(&self) -> Vec<(String, Value)> {
        self.overlays.prefs.get("tabGroups").and_then(Value::as_object).map(|o| o.iter().map(|(k, v)| (k.clone(), v.clone())).collect()).unwrap_or_default()
    }

    fn member_counts(&self) -> HashMap<String, usize> {
        let mut m = HashMap::new();
        if let Some(map) = self.overlays.prefs.get("tabGroupMap").and_then(Value::as_object) {
            for gid in map.values().filter_map(Value::as_str) {
                *m.entry(gid.to_owned()).or_insert(0) += 1;
            }
        }
        m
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

    fn patch_project(&mut self, gid: &str, key: &str, value: Option<Value>, cx: &mut Context<Self>) {
        let Some(groups) = self.overlays.prefs.get("tabGroups") else { return };
        if let Some(next) = patch_group(groups, gid, key, value) {
            self.put_prefs(json!({ "tabGroups": next }), cx);
        }
    }

    pub(crate) fn render_settings(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let section = self.overlays.settings.section.clone();
        let groups = self.tab_groups();
        let counts = self.member_counts();
        let project = match &section {
            Section::Project(id) => groups.iter().find(|(g, _)| g == id).map(|(_, v)| v.clone()),
            _ => None,
        };
        let crumb = match &section {
            Section::Project(_) => project.as_ref().and_then(|p| p["name"].as_str()).unwrap_or("Project").to_owned(),
            _ => "Global".into(),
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
        let mut aside = div()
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
            .child(nav_label("Projects"));
        if groups.is_empty() {
            aside = aside.child(div().px(px(10.)).py(px(8.)).text_size(px(11.5)).text_color(theme::zinc_500()).child("No projects yet. Drag tabs together in the sidebar to create one."));
        }
        for (i, (gid, g)) in groups.iter().enumerate() {
            let active = section == Section::Project(gid.clone());
            let target = gid.clone();
            aside = aside.child(
                div()
                    .id(("set-proj", i))
                    .w_full()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(10.))
                    .py(px(6.))
                    .my(px(1.))
                    .rounded(px(6.))
                    .border_1()
                    .cursor_pointer()
                    .map(|d| {
                        if active {
                            d.bg(theme::alpha(tokens::violet_500(), 0.1)).border_color(theme::alpha(tokens::violet_500(), 0.3))
                        } else {
                            d.border_color(transparent_black()).hover(|s| s.bg(theme::surface_light()))
                        }
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.overlays.settings.section = Section::Project(target.clone());
                        this.overlays.settings.project_tab = ProjectTab::General;
                        cx.notify();
                    }))
                    .child(div().w(px(14.)).flex_none().flex().justify_center().child(div().size(px(8.)).rounded_full().bg(group_hex(g["color"].as_str()))))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().truncate().text_size(px(12.5)).text_color(if active { theme::zinc_100() } else { theme::zinc_200() }).child(g["name"].as_str().unwrap_or("").to_owned()))
                            .child(div().truncate().text_size(px(10.)).font_family(theme::FONT_MONO).text_color(theme::zinc_500()).child(g["cwd"].as_str().unwrap_or("—").to_owned())),
                    )
                    .child(
                        div()
                            .flex_none()
                            .px(px(6.))
                            .py(px(2.))
                            .rounded(px(4.))
                            .bg(theme::surface_lighter())
                            .text_size(px(9.5))
                            .text_color(theme::zinc_400())
                            .child(counts.get(gid).copied().unwrap_or(0).to_string()),
                    ),
            );
        }
        aside = aside
            .child(nav_label("Other"))
            .child(nav_item("set-tabgroups", IconName::Folder, "Tab Groups", Section::TabGroups))
            .child(nav_item("set-about", IconName::ExternalLink, "About", Section::About));

        let content: AnyElement = match &section {
            Section::General => self.render_settings_general(cx).into_any_element(),
            Section::Appearance => self.render_settings_appearance(cx).into_any_element(),
            Section::Keyboard => self.render_settings_keyboard().into_any_element(),
            Section::TabGroups => self.render_settings_tab_groups(&groups, &counts, cx).into_any_element(),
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
            Section::Project(gid) => match &project {
                Some(p) => self.render_settings_project(gid, p, counts.get(gid).copied().unwrap_or(0), cx).into_any_element(),
                None => div().child(section_header("Project", Some("This project no longer exists."))).into_any_element(),
            },
        };
        let padded = !matches!(section, Section::Project(_));
        let main = div()
            .id("settings-main")
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_y_scroll()
            .bg(theme::surface())
            .child(div().when(padded, |d| d.px(px(32.)).pt(px(24.)).pb(px(32.))).child(content));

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
            .child(div().mt(px(32.)).child(section_header("Session defaults", Some("Applied when you start a new session. Projects can override the model."))))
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
                    apply_theme(id == "light");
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

    fn render_settings_tab_groups(&self, groups: &[(String, Value)], counts: &HashMap<String, usize>, cx: &mut Context<Self>) -> Div {
        let mut list = div().flex().flex_col().gap(px(6.));
        if groups.is_empty() {
            list = list.child(
                div()
                    .px(px(12.))
                    .py(px(12.))
                    .rounded(px(6.))
                    .bg(theme::surface_light())
                    .border_1()
                    .border_color(theme::border())
                    .text_size(px(12.))
                    .text_color(theme::zinc_500())
                    .child("No tab groups yet. Drag a tab onto another in the sidebar to create one."),
            );
        }
        for (i, (gid, g)) in groups.iter().enumerate() {
            let n = counts.get(gid).copied().unwrap_or(0);
            let target = gid.clone();
            list = list.child(
                div()
                    .id(("tg-row", i))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(10.))
                    .py(px(8.))
                    .rounded(px(6.))
                    .bg(theme::surface_light())
                    .border_1()
                    .border_color(theme::border())
                    .hover(|s| s.border_color(theme::border_light()))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.overlays.settings.section = Section::Project(target.clone());
                        this.overlays.settings.project_tab = ProjectTab::General;
                        cx.notify();
                    }))
                    .child(div().size(px(10.)).flex_none().rounded_full().bg(group_hex(g["color"].as_str())))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().text_size(px(12.5)).text_color(theme::zinc_100()).child(g["name"].as_str().unwrap_or("").to_owned()))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(10.5))
                                    .font_family(theme::FONT_MONO)
                                    .text_color(theme::zinc_500())
                                    .child(format!("{} · {n} session{}", g["cwd"].as_str().unwrap_or("—"), if n == 1 { "" } else { "s" })),
                            ),
                    ),
            );
        }
        div()
            .child(section_header("Tab groups", Some("All projects shown in the sidebar. Open one to edit its settings.")))
            .child(list)
    }

    fn render_settings_project(&self, gid: &str, g: &Value, count: usize, cx: &mut Context<Self>) -> Div {
        let hex = group_hex(g["color"].as_str());
        let name = g["name"].as_str().unwrap_or("").to_owned();
        let cwd = g["cwd"].as_str().unwrap_or("—").to_owned();
        let tab = self.overlays.settings.project_tab;
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(16.))
            .pb(px(16.))
            .border_b_1()
            .border_color(theme::border())
            .mb(px(20.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .min_w_0()
                    .child(
                        div()
                            .size(px(32.))
                            .flex_none()
                            .rounded(px(8.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .bg(linear_gradient(135., linear_color_stop(hex, 0.), linear_color_stop(shade(hex, -0.3), 1.)))
                            .child(icon(IconName::Folder, 16., white())),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .child(div().truncate().text_size(px(18.)).font_weight(FontWeight::SEMIBOLD).text_color(theme::zinc_100()).child(name.clone()))
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(12.))
                                    .font_family(theme::FONT_MONO)
                                    .text_color(theme::zinc_500())
                                    .child(format!("{cwd} · {count} session{}", if count == 1 { "" } else { "s" })),
                            ),
                    ),
            );
        let mut tabs = div().flex().gap(px(2.)).border_b_1().border_color(theme::border()).mb(px(20.)).mt(px(-4.));
        for (t, label) in [(ProjectTab::General, "General"), (ProjectTab::Defaults, "Defaults"), (ProjectTab::Sessions, "Sessions")] {
            let active = tab == t;
            tabs = tabs.child(
                div()
                    .id(SharedString::from(format!("ptab-{label}")))
                    .px(px(12.))
                    .py(px(8.))
                    .mb(px(-1.))
                    .border_b_2()
                    .text_size(px(12.5))
                    .cursor_pointer()
                    .map(|d| if active { d.text_color(theme::zinc_100()).border_color(tokens::violet_500()) } else { d.text_color(theme::zinc_500()).border_color(transparent_black()).hover(|s| s.text_color(theme::zinc_300())) })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.overlays.settings.project_tab = t;
                        cx.notify();
                    }))
                    .child(label),
            );
        }
        let pane: Div = match tab {
            ProjectTab::General => {
                let color = g["color"].as_str().unwrap_or("default").to_owned();
                div()
                    .child(section_header("Project identity", Some("How this project appears in the sidebar and tab list.")))
                    .child(field("Name", None, value_box(&name)))
                    .child(
                        field("Color", None, div().flex().items_center().gap(px(8.)).child(div().size(px(12.)).rounded_full().bg(hex)).child(div().text_size(px(12.5)).text_color(theme::zinc_300()).child(color)))
                            .border_t_1()
                            .border_color(theme::border())
                            .pt(px(14.)),
                    )
                    .child(field("Working directory", Some("New sessions in this project start here."), value_box(&cwd).font_family(theme::FONT_MONO)).border_t_1().border_color(theme::border()).pt(px(14.)))
            }
            ProjectTab::Defaults => {
                let current = g["defaultModel"].as_str().map(str::to_owned);
                let global = self.overlays.prefs.get("defaultModels").and_then(|m| m["claude"].as_str()).map(|id| self.model_label(id)).unwrap_or_else(|| "global default".into());
                let mut opts = div().flex().flex_wrap().gap(px(6.));
                let mut choices: Vec<(Option<String>, String)> = vec![(None, "— Use global default —".into())];
                if let Some(cur) = &current {
                    if !self.model_choices.iter().any(|m| &m.id == cur) {
                        choices.push((Some(cur.clone()), cur.clone()));
                    }
                }
                choices.extend(self.model_choices.iter().map(|m| (Some(m.id.clone()), m.label.clone())));
                for (i, (id, label)) in choices.into_iter().enumerate() {
                    let active = current == id;
                    let gid = gid.to_owned();
                    opts = opts.child(option_pill(("pmodel", i), &label, active).on_click(cx.listener(move |this, _, _, cx| {
                        this.patch_project(&gid, "defaultModel", id.clone().map(Value::String), cx);
                    })));
                }
                let note = if current.is_some() { format!("Overrides global {global}") } else { format!("Inherits global: {global}") };
                div()
                    .child(section_header("Session defaults", Some("Applied when new sessions are spawned in this project. Each field overrides the global default.")))
                    .child(field("Model", Some("Default Claude model when starting a new session here."), div().child(opts).child(div().mt(px(6.)).text_size(px(11.)).text_color(theme::zinc_600()).child(note))))
            }
            ProjectTab::Sessions => {
                let members: Vec<String> = self
                    .overlays
                    .prefs
                    .get("tabGroupMap")
                    .and_then(Value::as_object)
                    .map(|m| m.iter().filter(|(_, g)| g.as_str() == Some(gid)).map(|(sid, _)| sid.clone()).collect())
                    .unwrap_or_default();
                let mut list = div().flex().flex_col().gap(px(4.));
                for sid in &members {
                    let label = self.sessions.iter().find(|s| &s.id == sid).map(|s| s.name.clone()).unwrap_or_else(|| sid.clone());
                    list = list.child(
                        div()
                            .px(px(10.))
                            .py(px(6.))
                            .rounded(px(6.))
                            .bg(theme::surface_light())
                            .border_1()
                            .border_color(theme::border())
                            .text_size(px(12.5))
                            .text_color(theme::zinc_200())
                            .truncate()
                            .child(label),
                    );
                }
                div()
                    .child(section_header("Sessions", Some(&format!("{} session{} currently belong to this project.", members.len(), if members.len() == 1 { "" } else { "s" }))))
                    .child(list)
            }
        };
        div().px(px(32.)).pt(px(24.)).pb(px(32.)).child(header).child(tabs).child(pane)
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

fn value_box(text: &str) -> Div {
    div()
        .w_full()
        .px(px(12.))
        .py(px(8.))
        .rounded(px(6.))
        .bg(theme::surface_light())
        .border_1()
        .border_color(theme::border())
        .text_size(px(12.5))
        .text_color(theme::zinc_100())
        .truncate()
        .child(text.to_owned())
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

/// `shade()`: lighten/darken by a fraction of 255 per channel.
fn shade(c: Rgba, amount: f32) -> Rgba {
    let f = |v: f32| (v + amount).clamp(0.0, 1.0);
    Rgba { r: f(c.r), g: f(c.g), b: f(c.b), a: c.a }
}

#[cfg(test)]
mod tests {
    use super::{chord_label, patch_group};
    use serde_json::json;

    #[test]
    fn chords_render_mac_style() {
        assert_eq!(chord_label("mod+k"), "⌘K");
        assert_eq!(chord_label("mod+shift+enter"), "⌘⇧↵");
        assert_eq!(chord_label("alt+f"), "⌥F");
    }

    #[test]
    fn group_patch_sets_and_clears() {
        let groups = json!({"g1": {"name": "a", "defaultModel": "opus"}, "g2": {"name": "b"}});
        let set = patch_group(&groups, "g2", "defaultModel", Some(json!("sonnet"))).unwrap();
        assert_eq!(set["g2"]["defaultModel"], "sonnet");
        assert_eq!(set["g1"]["defaultModel"], "opus");
        let cleared = patch_group(&groups, "g1", "defaultModel", None).unwrap();
        assert!(cleared["g1"].get("defaultModel").is_none());
        assert!(patch_group(&groups, "nope", "x", None).is_none());
    }
}
