//! Keyboard shortcuts of the desktop app (`lib/keybindings.ts`, the window
//! keydown handlers in `ChatApp.tsx`, the composer's keys, Electron's menu).

/// Logs `action` when `CODIBY_LOG_ACTIONS` is set, so a simulated key run
/// can tell which action a keystroke reached.
pub(crate) fn fired(action: &str) {
    if std::env::var_os("CODIBY_LOG_ACTIONS").is_some() {
        eprintln!("action: {action}");
    }
}

use gpui_kit::*;
use serde_json::Value;

use crate::app::CodibyApp;
use crate::overlays::settings::COMMANDS;
use crate::palette::{TogglePalette, ToggleSidebar};

actions!(
    codiby,
    [
        FileSwitcher,
        ToggleExplorer,
        ToggleTerminals,
        NewTerminal,
        FindInTerminal,
        FindInChat,
        FocusChatInput,
        SearchFiles,
        OpenFile,
        SaveFile,
        NewFile,
        ToggleMarkdownPreview,
        CloseTab,
        NewSession,
        NewSplitSession,
        ClearChat,
        ArchiveSession,
        ShowExplorerCard,
        ShowChangesCard,
        ShowToolsCard,
        ShowProcessesCard,
        OpenSettings,
        NextSession,
        PreviousSession,
        SpaceAll,
        Space1,
        Space2,
        Space3,
        Space4,
        Space5,
        Space6,
        Space7,
        Space8,
        Space9,
        NextSpace,
        PrevSpace,
        CyclePermissionMode,
        QueueMessage,
        WrapInlineCode,
        WrapCodeBlock,
        Quit,
        Hide,
        HideOthers,
        ShowAll,
        Minimize,
        Zoom,
        ToggleFullScreen,
        AboutCodiby,
        CheckForUpdates,
        OpenHelp,
        OpenLogsFolder,
        ZoomIn,
        ZoomOut,
        ZoomReset,
    ]
);

/// The composer's key context: keys that act on the draft.
pub(crate) const COMPOSER: &str = "Composer";
/// Composer keys match at the text field itself, so they outrank the
/// window-wide commands bound to the same chord (⌘⇧E).
const IN_COMPOSER: &str = "Composer > Input";

/// Primary platform modifier for GPUI keystroke strings: `cmd` on macOS, `ctrl` on Windows/Linux.
pub(crate) const PRIMARY_MOD: &str = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };

/// A chord of `lib/keybindings.ts` (`mod+shift+b`) as a GPUI keystroke
/// (`cmd-shift-b` on macOS, `ctrl-shift-b` on Windows/Linux); `None` for an empty one.
/// A key GPUI can't parse is skipped when it is bound.
pub(crate) fn gpui_chord(chord: &str) -> Option<String> {
    let parts: Vec<String> = chord
        .split('+')
        .map(|seg| match seg {
            "mod" => PRIMARY_MOD.to_owned(),
            "arrowup" => "up".to_owned(),
            "arrowdown" => "down".to_owned(),
            "arrowleft" => "left".to_owned(),
            "arrowright" => "right".to_owned(),
            k => k.to_owned(),
        })
        .collect();
    let out = parts.join("-");
    (!out.is_empty() && !out.ends_with('-')).then_some(out)
}

/// The action a `COMMANDS` id runs, and the key context it is gated on
/// (`when` in keybindings.ts: `terminalsFocused` is the terminal's own context).
fn command_action(id: &str) -> Option<(Box<dyn Action>, Option<&'static str>)> {
    Some(match id {
        "command-palette" => (Box::new(TogglePalette), None),
        "file-switcher" => (Box::new(FileSwitcher), None),
        "toggle-sidebar" => (Box::new(ToggleSidebar), None),
        "toggle-explorer" => (Box::new(ToggleExplorer), None),
        "toggle-terminals" => (Box::new(ToggleTerminals), None),
        "new-terminal" => (Box::new(NewTerminal), Some("Terminal")),
        "find-in-terminal" => (Box::new(FindInTerminal), Some("Terminal")),
        "focus-chat-input" => (Box::new(FocusChatInput), None),
        "find-in-chat" => (Box::new(FindInChat), None),
        "search-files" => (Box::new(SearchFiles), None),
        "open-file" => (Box::new(OpenFile), None),
        "save-file" => (Box::new(SaveFile), None),
        "new-file" => (Box::new(NewFile), None),
        "close-tab" => (Box::new(CloseTab), None),
        "toggle-markdown-preview" => (Box::new(ToggleMarkdownPreview), None),
        "new-session" => (Box::new(NewSession), None),
        "clear-chat" => (Box::new(ClearChat), None),
        "archive-session" => (Box::new(ArchiveSession), None),
        "sidebar-files" => (Box::new(ShowExplorerCard), None),
        "sidebar-changes" => (Box::new(ShowChangesCard), None),
        "sidebar-toolsmcp" => (Box::new(ShowToolsCard), None),
        "sidebar-processes" => (Box::new(ShowProcessesCard), None),
        _ => return None,
    })
}

/// The chord each command is bound to: its default unless
/// `~/.codiby/keybindings.json` overrides it (`null` unbinds).
pub(crate) fn effective_chords(overrides: &serde_json::Map<String, Value>) -> Vec<(&'static str, String)> {
    COMMANDS
        .iter()
        .filter_map(|(id, _, _, default)| {
            let chord = match overrides.get(*id) {
                Some(Value::String(c)) => Some(c.as_str()),
                Some(Value::Null) => None,
                _ => *default,
            }?;
            Some((*id, gpui_chord(chord)?))
        })
        .collect()
}

pub(crate) fn bind_keys(cx: &mut App) {
    // The user's overrides, read once from the local bridge if it is up.
    let overrides = crate::api::get_json(crate::api::server_port(), "/keybindings")
        .ok()
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    apply_command_keybindings(&overrides, cx);
    bind_static_keys(cx);
    cx.on_action(|_: &Quit, cx| {
        fired("Quit");
        cx.quit();
    });
    cx.on_action(|_: &Hide, cx| {
        fired("Hide");
        cx.hide();
    });
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    set_menus(cx);
}

/// Re-binds all command shortcuts from a live `keybindings` frame without restarting.
pub(crate) fn reload_keybindings(overrides: &serde_json::Map<String, Value>, cx: &mut App) {
    cx.clear_key_bindings();
    apply_command_keybindings(overrides, cx);
    bind_static_keys(cx);
    crate::quote_ui::bind_keys(cx);
}

fn apply_command_keybindings(overrides: &serde_json::Map<String, Value>, cx: &mut App) {
    let mut bindings: Vec<KeyBinding> = Vec::new();
    for (id, chord) in effective_chords(overrides) {
        if let Some((action, context)) = command_action(id) {
            match KeyBinding::load(&chord, action, context.map(|c| KeyBindingContextPredicate::parse(c).unwrap().into()), false, None, cx) {
                Ok(b) => bindings.push(b),
                Err(e) => eprintln!("codiby: keybinding {id} = {chord}: {e}"),
            }
        }
    }
    cx.bind_keys(bindings);
}

fn bind_static_keys(cx: &mut App) {
    cx.bind_keys([
        // The session switcher keys (`ChatApp.tsx`); the real Ctrl, not Cmd.
        KeyBinding::new("ctrl-tab", NextSession, None),
        KeyBinding::new("ctrl-shift-tab", PreviousSession, None),
        // Spaces / project scope shortcuts (Ctrl + key left of `1` across ANSI/ISO layouts;
        // `⌃1`–`⌃9` = Space N).
        KeyBinding::new("ctrl-`", SpaceAll, None),
        KeyBinding::new("ctrl-º", SpaceAll, None),
        KeyBinding::new("ctrl-°", SpaceAll, None),
        KeyBinding::new("ctrl-§", SpaceAll, None),
        KeyBinding::new("ctrl-|", SpaceAll, None),
        KeyBinding::new("ctrl-1", Space1, None),
        KeyBinding::new("ctrl-2", Space2, None),
        KeyBinding::new("ctrl-3", Space3, None),
        KeyBinding::new("ctrl-4", Space4, None),
        KeyBinding::new("ctrl-5", Space5, None),
        KeyBinding::new("ctrl-6", Space6, None),
        KeyBinding::new("ctrl-7", Space7, None),
        KeyBinding::new("ctrl-8", Space8, None),
        KeyBinding::new("ctrl-9", Space9, None),
        // Shift+Tab cycles permission mode globally in a session (and in composer).
        KeyBinding::new("shift-tab", CyclePermissionMode, None),
        KeyBinding::new("alt-enter", QueueMessage, Some(IN_COMPOSER)),
    ]);

    #[cfg(target_os = "macos")]
    cx.bind_keys([
        KeyBinding::new("ctrl-0", SpaceAll, None),
        KeyBinding::new("ctrl-cmd-right", NextSpace, None),
        KeyBinding::new("ctrl-cmd-left", PrevSpace, None),
        // Terminal clipboard & selection actions.
        KeyBinding::new("cmd-c", gpui_kit::component::input::Copy, Some("Terminal")),
        KeyBinding::new("cmd-v", gpui_kit::component::input::Paste, Some("Terminal")),
        KeyBinding::new("cmd-a", gpui_kit::component::input::SelectAll, Some("Terminal")),
        // Cmd+T opens a split agent beside the active chat when not focused in a Terminal
        // (inside a Terminal, `new-terminal` in the `Terminal` context takes precedence).
        KeyBinding::new("cmd-t", NewSplitSession, Some("!Terminal")),
        // Composer keys (`ChatComposer.tsx` handleChatKeyDown).
        KeyBinding::new("cmd-enter", QueueMessage, Some(IN_COMPOSER)),
        KeyBinding::new("cmd-e", WrapInlineCode, Some(IN_COMPOSER)),
        KeyBinding::new("cmd-shift-e", WrapCodeBlock, Some(IN_COMPOSER)),
        // macOS standard Settings & menu shortcuts.
        KeyBinding::new("cmd-,", OpenSettings, None),
        KeyBinding::new("cmd-q", Quit, None),
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("cmd-alt-h", HideOthers, None),
        KeyBinding::new("cmd-m", Minimize, None),
        KeyBinding::new("ctrl-cmd-f", ToggleFullScreen, None),
        KeyBinding::new("cmd-=", ZoomIn, None),
        KeyBinding::new("cmd--", ZoomOut, None),
        KeyBinding::new("cmd-0", ZoomReset, None),
    ]);

    #[cfg(not(target_os = "macos"))]
    cx.bind_keys([
        // Terminal clipboard & selection actions.
        KeyBinding::new("ctrl-shift-c", gpui_kit::component::input::Copy, Some("Terminal")),
        KeyBinding::new("ctrl-shift-v", gpui_kit::component::input::Paste, Some("Terminal")),
        KeyBinding::new("ctrl-shift-a", gpui_kit::component::input::SelectAll, Some("Terminal")),
        // Ctrl+0 is ZoomReset on Windows/Linux, so the Inbox uses Ctrl+` or Ctrl+Shift+0.
        KeyBinding::new("ctrl-shift-0", SpaceAll, None),
        KeyBinding::new("ctrl-alt-right", NextSpace, None),
        KeyBinding::new("ctrl-alt-left", PrevSpace, None),
        KeyBinding::new("ctrl-t", NewSplitSession, Some("!Terminal")),
        KeyBinding::new("ctrl-enter", QueueMessage, Some(IN_COMPOSER)),
        KeyBinding::new("ctrl-e", WrapInlineCode, Some(IN_COMPOSER)),
        KeyBinding::new("ctrl-shift-e", WrapCodeBlock, Some(IN_COMPOSER)),
        KeyBinding::new("ctrl-,", OpenSettings, None),
        KeyBinding::new("ctrl-q", Quit, None),
        KeyBinding::new("alt-f4", Quit, None),
        KeyBinding::new("f11", ToggleFullScreen, None),
        KeyBinding::new("ctrl-=", ZoomIn, None),
        KeyBinding::new("ctrl-+", ZoomIn, None),
        KeyBinding::new("ctrl--", ZoomOut, None),
        KeyBinding::new("ctrl-0", ZoomReset, None),
    ]);
}

/// The menu bar Electron's default template gives the web app, with this
/// app's own commands under View.
fn set_menus(cx: &mut App) {
    use gpui_kit::component::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};
    cx.set_menus([
        Menu::new("Codiby Code").items([
            MenuItem::action("About Codiby Code", AboutCodiby),
            MenuItem::action("Check for Updates…", CheckForUpdates),
            MenuItem::separator(),
            MenuItem::action("Settings…", OpenSettings),
            MenuItem::separator(),
            MenuItem::os_submenu("Services", SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action("Hide Codiby Code", Hide),
            MenuItem::action("Hide Others", HideOthers),
            MenuItem::action("Show All", ShowAll),
            MenuItem::separator(),
            MenuItem::action("Quit Codiby Code", Quit),
        ]),
        Menu::new("File").items([
            MenuItem::action("New Session", NewSession),
            MenuItem::action("New File…", NewFile),
            MenuItem::action("Open File…", OpenFile),
            MenuItem::action("Save", SaveFile),
            MenuItem::separator(),
            MenuItem::action("Close Tab", CloseTab),
            MenuItem::action("Archive Session", ArchiveSession),
            MenuItem::action("Clear Chat", ClearChat),
        ]),
        Menu::new("Edit").items([
            MenuItem::os_action("Undo", Undo, OsAction::Undo),
            MenuItem::os_action("Redo", Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action("Cut", Cut, OsAction::Cut),
            MenuItem::os_action("Copy", Copy, OsAction::Copy),
            MenuItem::os_action("Paste", Paste, OsAction::Paste),
            MenuItem::os_action("Select All", SelectAll, OsAction::SelectAll),
            MenuItem::separator(),
            MenuItem::action("Find in Chat", FindInChat),
        ]),
        Menu::new("View").items([
            MenuItem::action("Command Palette", TogglePalette),
            MenuItem::action("Go to File…", FileSwitcher),
            MenuItem::separator(),
            MenuItem::action("Toggle Sessions Sidebar", ToggleSidebar),
            MenuItem::action("Toggle File Explorer", ToggleExplorer),
            MenuItem::action("Toggle Terminals", ToggleTerminals),
            MenuItem::action("Toggle Markdown Preview", ToggleMarkdownPreview),
            MenuItem::action("Search Files", SearchFiles),
            MenuItem::separator(),
            MenuItem::action("Zoom In", ZoomIn),
            MenuItem::action("Zoom Out", ZoomOut),
            MenuItem::action("Actual Size", ZoomReset),
            MenuItem::separator(),
            MenuItem::action("Focus Chat Input", FocusChatInput),
            MenuItem::separator(),
            MenuItem::action("Toggle Full Screen", ToggleFullScreen),
        ]),
        Menu::new("Window").items([
            MenuItem::action("Minimize", Minimize),
            MenuItem::action("Zoom", Zoom),
            MenuItem::separator(),
            MenuItem::action("Next Session", NextSession),
            MenuItem::action("Previous Session", PreviousSession),
            MenuItem::separator(),
            MenuItem::action("Inbox", SpaceAll),
            MenuItem::action("Next Space", NextSpace),
            MenuItem::action("Previous Space", PrevSpace),
        ]),
        Menu::new("Help").items([
            MenuItem::action("Codiby Code Documentation", OpenHelp),
            MenuItem::action("Open Logs Folder", OpenLogsFolder),
        ]),
    ]);
}

/// `ESC_WINDOW_MS` in ChatComposer.tsx: the second Escape must follow the
/// first within this long to interrupt.
const ESC_WINDOW: std::time::Duration = std::time::Duration::from_millis(1500);

impl CodibyApp {
    /// Escape in the composer: drops the last waiting quote; while a turn
    /// runs, the first press arms and a second one in time interrupts.
    /// Returns whether it was handled.
    pub(crate) fn composer_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.composer_target() else { return false };
        if let Some(n) = self.quotes.pending.get(&id).map(Vec::len).filter(|n| *n > 0) {
            fired("RemoveLastQuote");
            self.remove_pending_reply(&id, n - 1, window, cx);
            return true;
        }
        if !self.chats.get(&id).is_some_and(|c| c.streaming) {
            self.esc_armed = None;
            return false;
        }
        match self.esc_armed.take() {
            Some(at) if at.elapsed() < ESC_WINDOW => {
                fired("InterruptTurn");
                self.client_for(&id).interrupt(&id);
            }
            _ => {
                fired("ArmInterrupt");
                self.esc_armed = Some(std::time::Instant::now());
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(ESC_WINDOW).await;
                    let _ = this.update(cx, |this, cx| {
                        if this.esc_armed.is_some_and(|t| t.elapsed() >= ESC_WINDOW) {
                            this.esc_armed = None;
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
        }
        cx.notify();
        true
    }
}

impl CodibyApp {
    /// The handlers of the window-wide shortcuts, on the root element.
    pub(crate) fn shortcut_handlers(&self, root: Div, cx: &mut Context<Self>) -> Div {
        root.key_context("Workspace")
            .on_action(cx.listener(|this, _: &FileSwitcher, window, cx| {
                fired("FileSwitcher");
                this.close_space_popovers();
                this.toggle_file_switcher(window, cx);
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleExplorer, _, cx| {
                fired("ToggleExplorer");
                this.toggle_right_panel(cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleTerminals, window, cx| {
                fired("ToggleTerminals");
                this.toggle_terminals(window, cx);
            }))
            .on_action(cx.listener(|this, _: &NewTerminal, window, cx| {
                fired("NewTerminal");
                if !this.active.as_deref().is_some_and(is_fixture) {
                    this.spawn_terminal(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &FindInTerminal, window, cx| {
                fired("FindInTerminal");
                if let Some(l) = this.active_terminal().and_then(|(_, pid)| this.live_terminal(&pid).map(|l| l.view.clone())) {
                    l.update(cx, |v, cx| v.open_find(window, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &FindInChat, window, cx| {
                fired("FindInChat");
                if this.nav == crate::model::NavView::Sessions && this.active.is_some() {
                    this.open_chat_find(window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &FocusChatInput, window, cx| {
                fired("FocusChatInput");
                this.composer.update(cx, |s, cx| s.focus(window, cx));
            }))
            .on_action(cx.listener(|this, _: &SearchFiles, window, cx| {
                fired("SearchFiles");
                this.right.collapsed = false;
                this.right.search_active = true;
                if let Some(input) = this.right.search_input.clone() {
                    input.update(cx, |s, cx| s.focus(window, cx));
                }
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ShowExplorerCard, _, cx| this.show_card(crate::right_panel::Card::Files, "ShowExplorerCard", cx)))
            .on_action(cx.listener(|this, _: &ShowChangesCard, _, cx| this.show_card(crate::right_panel::Card::Changes, "ShowChangesCard", cx)))
            .on_action(cx.listener(|this, _: &ShowToolsCard, _, cx| this.show_card(crate::right_panel::Card::ToolsMcp, "ShowToolsCard", cx)))
            .on_action(cx.listener(|this, _: &ShowProcessesCard, _, cx| {
                fired("ShowProcessesCard");
                if this.nav == crate::model::NavView::Sessions && this.active.is_some() {
                    this.right.drawer = match this.right.drawer {
                        Some(crate::right_panel::Drawer::Agents) => None,
                        _ => Some(crate::right_panel::Drawer::Agents),
                    };
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &OpenFile, _, cx| {
                fired("OpenFile");
                this.prompt_open_file(cx);
            }))
            .on_action(cx.listener(|this, _: &SaveFile, window, cx| {
                fired("SaveFile");
                this.save_active(window, cx);
            }))
            .on_action(cx.listener(|this, _: &NewFile, _, cx| {
                fired("NewFile");
                this.prompt_new_file(cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleMarkdownPreview, _, cx| {
                fired("ToggleMarkdownPreview");
                if let Some(p) = &mut this.right.preview {
                    p.markdown_preview = !p.markdown_preview;
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &CloseTab, window, cx| this.close_tab(window, cx)))
            .on_action(cx.listener(|this, _: &NewSession, window, cx| {
                fired("NewSession");
                this.run_action(crate::palette::Run::NewSession, window, cx);
            }))
            .on_action(cx.listener(|this, _: &NewSplitSession, window, cx| {
                fired("NewSplitSession");
                this.create_split_session(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ClearChat, _, cx| {
                fired("ClearChat");
                this.clear_active_chat(cx);
            }))
            .on_action(cx.listener(|this, _: &ArchiveSession, _, cx| {
                fired("ArchiveSession");
                if let Some(id) = this.active.clone() {
                    this.archive_session(&id, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &OpenSettings, window, cx| {
                fired("OpenSettings");
                this.close_space_popovers();
                this.open_modal(crate::overlays::Modal::Settings, window, cx);
            }))
            .on_action(cx.listener(|this, _: &CyclePermissionMode, _, cx| {
                fired("CyclePermissionMode");
                this.cycle_permission_mode(cx);
            }))
            .on_action(cx.listener(|this, _: &NextSession, _, cx| this.step_session(1, cx)))
            .on_action(cx.listener(|this, _: &PreviousSession, _, cx| this.step_session(-1, cx)))
            .on_action(cx.listener(|this, _: &SpaceAll, _, cx| {
                fired("SpaceAll");
                this.select_space_index(0, cx);
            }))
            .on_action(cx.listener(|this, _: &Space1, _, cx| {
                fired("Space1");
                this.select_space_index(1, cx);
            }))
            .on_action(cx.listener(|this, _: &Space2, _, cx| {
                fired("Space2");
                this.select_space_index(2, cx);
            }))
            .on_action(cx.listener(|this, _: &Space3, _, cx| {
                fired("Space3");
                this.select_space_index(3, cx);
            }))
            .on_action(cx.listener(|this, _: &Space4, _, cx| {
                fired("Space4");
                this.select_space_index(4, cx);
            }))
            .on_action(cx.listener(|this, _: &Space5, _, cx| {
                fired("Space5");
                this.select_space_index(5, cx);
            }))
            .on_action(cx.listener(|this, _: &Space6, _, cx| {
                fired("Space6");
                this.select_space_index(6, cx);
            }))
            .on_action(cx.listener(|this, _: &Space7, _, cx| {
                fired("Space7");
                this.select_space_index(7, cx);
            }))
            .on_action(cx.listener(|this, _: &Space8, _, cx| {
                fired("Space8");
                this.select_space_index(8, cx);
            }))
            .on_action(cx.listener(|this, _: &Space9, _, cx| {
                fired("Space9");
                this.select_space_index(9, cx);
            }))
            .on_action(cx.listener(|this, _: &NextSpace, _, cx| {
                fired("NextSpace");
                this.step_space(1, cx);
            }))
            .on_action(cx.listener(|this, _: &PrevSpace, _, cx| {
                fired("PrevSpace");
                this.step_space(-1, cx);
            }))
            .on_action(cx.listener(|_, _: &Minimize, window, _| {
                fired("Minimize");
                window.minimize_window();
            }))
            .on_action(cx.listener(|_, _: &Zoom, window, _| window.zoom_window()))
            .on_action(cx.listener(|_, _: &ToggleFullScreen, window, _| {
                fired("ToggleFullScreen");
                window.toggle_fullscreen();
            }))
            .on_action(cx.listener(|this, _: &AboutCodiby, window, cx| {
                this.close_space_popovers();
                this.open_modal(crate::overlays::Modal::Settings, window, cx);
                this.overlays.settings.section = crate::overlays::settings::Section::About;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &CheckForUpdates, _, cx| {
                this.check_for_updates(true, cx);
            }))
            .on_action(cx.listener(|_, _: &OpenHelp, _, cx| {
                cx.open_url("https://github.com/codiby/code");
            }))
            .on_action(cx.listener(|_, _: &OpenLogsFolder, _, _| {
                let dir = crate::shell::logs_dir();
                let _ = std::fs::create_dir_all(&dir);
                #[cfg(target_os = "macos")]
                let _ = std::process::Command::new("open").arg(&dir).status();
                #[cfg(target_os = "windows")]
                let _ = std::process::Command::new("explorer").arg(&dir).status();
            }))
            .on_action(cx.listener(|this, _: &ZoomIn, window, cx| {
                this.adjust_zoom(0.1, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ZoomOut, window, cx| {
                this.adjust_zoom(-0.1, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ZoomReset, window, cx| {
                this.set_zoom(1.0, window, cx);
            }))
    }

    /// The composer's own keys, on the element around its text field.
    pub(crate) fn composer_handlers(&self, el: Div, cx: &mut Context<Self>) -> Div {
        use gpui_kit::component::input::{MoveDown, MoveUp};
        el.key_context(COMPOSER)
            .on_action(cx.listener(|this, _: &QueueMessage, window, cx| {
                fired("QueueMessage");
                this.submit_with(true, window, cx);
            }))
            .on_action(cx.listener(|this, _: &WrapInlineCode, window, cx| {
                fired("WrapInlineCode");
                this.wrap_composer(false, window, cx);
            }))
            .on_action(cx.listener(|this, _: &WrapCodeBlock, window, cx| {
                fired("WrapCodeBlock");
                this.wrap_composer(true, window, cx);
            }))
            .capture_action(cx.listener(|this, _: &MoveUp, window, cx| {
                if this.composer_picker_step(-1, cx) || this.composer_history(true, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, window, cx| {
                if this.composer_picker_step(1, cx) || this.composer_history(false, window, cx) {
                    cx.stop_propagation();
                }
            }))
            // Picker navigation, code-fence Tab, and backtick-over-selection wrapping.
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if this.composer_extras_key_down(ev, window, cx) {
                    cx.stop_propagation();
                    return;
                }
                let m = ev.keystroke.modifiers;
                if ev.keystroke.key == "`" && !m.platform && !m.control && !m.alt && !this.composer.read(cx).selected_range().is_empty() {
                    this.wrap_composer(false, window, cx);
                    cx.stop_propagation();
                }
            }))
    }

    fn show_card(&mut self, card: crate::right_panel::Card, name: &str, cx: &mut Context<Self>) {
        fired(name);
        self.right.collapsed = false;
        self.right.search_active = false;
        self.right.tab = card;
        cx.notify();
    }

    /// ⌘J: shows the terminal bottom sheet (a new shell when the session has none)
    /// and focuses it, or hides it and goes back to the composer.
    pub(crate) fn toggle_terminals(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(sid) = self.active.clone() else { return };
        if self.dock.mode == crate::dock::PanelMode::Hidden {
            self.reveal_panel(cx);
            if self.has_panel_cards(&sid) {
                if self.terminals.open.contains(&sid) {
                    self.focus_terminal(window, cx);
                }
                cx.notify();
                return;
            }
        }
        if self.terminals.open.remove(&sid) {
            self.composer.update(cx, |s, cx| s.focus(window, cx));
        } else {
            if self.active_split_group().is_some() {
                self.right.drawer = None;
            }
            if let Some(pid) = self.terminals.active.get(&sid).cloned().or_else(|| self.terminals.lists.get(&sid).and_then(|l| l.first()).map(|t| t.proc_id.clone())) {
                self.show_terminal(&sid, &pid, cx);
                self.focus_terminal(window, cx);
            } else if !is_fixture(&sid) {
                self.spawn_terminal(window, cx);
            } else {
                self.terminals.open.insert(sid);
            }
        }
        cx.notify();
    }

    /// ⌘O: a native open panel, then the file in the preview.
    fn prompt_open_file(&mut self, cx: &mut Context<Self>) {
        let rx = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Open".into()) });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = rx.await else { return };
            let Some(path) = paths.into_iter().next() else { return };
            let _ = this.update(cx, |this, cx| {
                this.right.collapsed = false;
                this.open_file(path.to_string_lossy().into_owned(), cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// ⌘N: native save panel in the active session's folder, creates and opens
    /// the file (via bridge `POST /files` on remote hosts, local fs otherwise) and
    /// refreshes the Explorer cache.
    fn prompt_new_file(&mut self, cx: &mut Context<Self>) {
        let is_remote = self.active_session().is_some_and(|s| s.remote_id.is_some());
        let port = self.active_port();
        let dir = self
            .active_session()
            .map(|s| s.cwd.clone())
            .filter(|c| !c.is_empty())
            .or_else(|| std::env::var("HOME").ok())
            .unwrap_or_else(|| "/tmp".into());
        let rx = cx.prompt_for_new_path(std::path::Path::new(&dir), Some("untitled.txt"));
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = rx.await else { return };
            let path_str = path.to_string_lossy().into_owned();
            if is_remote {
                let p_req = path_str.clone();
                let _ = cx
                    .background_executor()
                    .spawn(async move { crate::api::send_json(port, "POST", "/files", &serde_json::json!({ "path": p_req })) })
                    .await;
            } else if !path.exists() {
                let _ = std::fs::write(&path, "");
            }
            let _ = this.update(cx, |this, cx| {
                this.right.collapsed = false;
                this.right.dirs.clear();
                this.open_file(path_str, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Native "Save As…" dialog for downloading / exporting bytes (files, images).
    #[allow(dead_code)]
    pub(crate) fn save_file_as(&mut self, suggested_name: &str, bytes: Vec<u8>, cx: &mut Context<Self>) {
        let dir = crate::shell::home_dir().join("Downloads");
        let rx = cx.prompt_for_new_path(&dir, Some(suggested_name));
        cx.spawn(async move |_, _| {
            if let Ok(Ok(Some(path))) = rx.await {
                let _ = std::fs::write(path, bytes);
            }
        })
        .detach();
    }

    /// ⌘S: saves whichever editor is active (Memory, Skills, or Session Notes).
    fn save_active(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match self.overlays.modal {
            Some(crate::overlays::Modal::Memory) => self.memory_save(window, cx),
            Some(crate::overlays::Modal::Skills) => self.skills_save(window, cx),
            _ => {
                if self.right.notes.is_some() {
                    self.save_notes(cx);
                }
            }
        }
    }

    /// `clearSession` in `ChatApp.tsx`: creates a fresh session in the same folder
    /// with the same name/provider/model/mode, renames & archives the old one.
    pub(crate) fn clear_active_chat(&mut self, cx: &mut Context<Self>) {
        let Some(old) = self.active_session().cloned() else { return };
        if is_fixture(&old.id) {
            return;
        }
        let port = self.port_for(&old.id);
        let old_id = old.id.clone();
        let old_name = old.name.clone();
        let cwd = if old.cwd.is_empty() { "/".to_owned() } else { old.cwd.clone() };
        let body = serde_json::json!({
            "cwd": cwd,
            "name": old_name,
            "model": old.model,
            "permissionMode": if old.permission_mode.is_empty() { "default" } else { &old.permission_mode },
            "provider": if old.provider.is_empty() { "claude" } else { &old.provider },
            "ungrouped": true,
        });
        cx.spawn(async move |this, cx| {
            let created = cx.background_executor().spawn(async move {
                let fresh = crate::api::create_session(port, &body).ok()?;
                let new_id = fresh.get("id").and_then(Value::as_str)?.to_owned();
                let _ = crate::api::send_json(
                    port,
                    "POST",
                    &format!("/sessions/{old_id}/update"),
                    &serde_json::json!({"name": format!("Cleared: {old_name}"), "status": "archived"}),
                );
                Some(new_id)
            }).await;
            if let Some(new_id) = created {
                let _ = this.update(cx, |this, cx| {
                    this.open_session(new_id, cx);
                });
            }
        })
        .detach();
    }

    /// ⌘W (`close-tab`): find bar first, then open file, then terminal pane,
    /// then the session itself, as the web closes its tab.
    fn close_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.chat_find.is_some() {
            fired("CloseTab: find");
            self.close_chat_find(window, cx);
            return;
        }
        // Context-aware close based on which panel currently holds keyboard focus:
        // Terminal → close focused terminal tab; Preview → close preview;
        // Browser → close browser tab; Tool Search → close tool drawer; Chat → close active chat.
        if let Some((sid, pid, _slot)) = self.focused_terminal(window, cx) {
            fired("CloseTab: terminal");
            self.kill_terminal(&sid, &pid, cx);
            return;
        }
        if self.right.preview.as_ref().and_then(|p| p.editor.as_ref()).is_some_and(|ed| ed.focus_handle(cx).contains_focused(window, cx)) {
            fired("CloseTab: file");
            self.right.preview = None;
            self.composer.update(cx, |s, cx| s.focus(window, cx));
            cx.notify();
            return;
        }
        #[cfg(target_os = "macos")]
        if let Some((sid, name)) = self.focused_browser_tab(window, cx) {
            fired("CloseTab: browser");
            let frame = serde_json::json!({"sessionId": sid, "name": name});
            self.on_browser_frame("close_browser", &frame, cx);
            self.composer.update(cx, |s, cx| s.focus(window, cx));
            cx.notify();
            return;
        }
        if self.dock.tool.is_some()
            && self.right.search_input.as_ref().is_some_and(|i| i.read(cx).focus_handle(cx).is_focused(window))
        {
            fired("CloseTab: tool");
            self.close_tool(cx);
            self.composer.update(cx, |s, cx| s.focus(window, cx));
            return;
        }
        if let Some(id) = self.active.clone() {
            fired("CloseTab: session");
            let sibling = self.active_split_group().and_then(|g| g.into_iter().find(|x| x != &id));
            self.close_session_with_undo(&id, cx);
            if let Some(next) = sibling {
                self.select_session(next, cx);
            }
            self.composer.update(cx, |s, cx| s.focus(window, cx));
        }
        cx.notify();
    }

    /// `handleCloseTab`: the session leaves the open tabs (archived).
    fn archive_session(&mut self, id: &str, cx: &mut Context<Self>) {
        if is_fixture(id) {
            return;
        }
        let port = self.port_for(id);
        let id = id.to_owned();
        cx.background_executor()
            .spawn(async move {
                if let Err(e) = crate::api::send_json(port, "POST", &format!("/sessions/{id}/update"), &serde_json::json!({"status": "archived"})) {
                    eprintln!("codiby: archive: {e}");
                }
            })
            .detach();
    }

    /// Ctrl+Tab / Ctrl+⇧Tab: the next or previous open session, most
    /// recently used first, as the switcher steps.
    fn step_session(&mut self, dir: isize, cx: &mut Context<Self>) {
        fired(if dir > 0 { "NextSession" } else { "PreviousSession" });
        let ids = self.open_session_ids();
        if ids.len() < 2 {
            return;
        }
        let at = self.active.as_ref().and_then(|a| ids.iter().position(|i| i == a)).unwrap_or(0) as isize;
        let next = (at + dir).rem_euclid(ids.len() as isize) as usize;
        self.open_session(ids[next].clone(), cx);
    }

    /// Shift+Tab in the composer: default → acceptEdits → plan → bypass.
    fn cycle_permission_mode(&mut self, cx: &mut Context<Self>) {
        let next = next_mode(&self.current_mode()).to_owned();
        self.apply_pick(crate::menus::Pick::Mode(next), cx);
        cx.notify();
    }

    /// ⌘E: `` `code` `` around the selection; ⌘⇧E: a fenced block.
    fn wrap_composer(&mut self, block: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.composer.update(cx, |s, cx| {
            let text = s.value().to_string();
            let r = s.selected_range();
            let (wrapped, caret) = wrap_text(&text[r.clone()], block);
            s.replace(wrapped.clone(), window, cx);
            let at = r.start + caret;
            s.set_selected_range(at..at, cx);
        });
    }

    /// ↑ on the draft's first line walks back through this session's
    /// messages, ↓ on its last line walks forward and then restores the draft.
    fn composer_history(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(sid) = self.composer_target() else { return false };
        let (text, range) = {
            let s = self.composer.read(cx);
            (s.value().to_string(), s.selected_range())
        };
        // The web needs the caret at the very start (end), where a first ↑
        // (↓) on the first (last) line puts it; here one press on that line does.
        let at_edge = range.is_empty() && if back { !text[..range.start].contains('\n') } else { !text[range.end..].contains('\n') };
        if !at_edge {
            return false;
        }
        let sent: Vec<String> = self
            .chats
            .get(&sid)
            .map(|c| {
                c.messages
                    .iter()
                    .rev()
                    .filter(|m| m.role == "user" && !m.is_terminal)
                    .map(|m| crate::reply::read_replies(&m.text()).0)
                    .filter(|t| !t.trim().is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let (idx, draft) = self.history.clone().unwrap_or((-1, String::new()));
        let next = if back { idx + 1 } else { idx - 1 };
        if back && next as usize >= sent.len() {
            return false;
        }
        if !back && idx < 0 {
            return false;
        }
        fired(if back { "HistoryBack" } else { "HistoryForward" });
        let draft = if idx < 0 { text } else { draft };
        let value = if next < 0 { draft.clone() } else { sent[next as usize].clone() };
        self.history = if next < 0 { None } else { Some((next, draft)) };
        self.composer.update(cx, |s, cx| {
            s.set_value(value.clone(), window, cx);
            let at = if back { 0 } else { value.len() };
            s.set_selected_range(at..at, cx);
        });
        self.retokenize_composer(cx);
        true
    }
}

/// The mode after `cur` in the Shift+Tab cycle.
pub(crate) fn next_mode(cur: &str) -> &'static str {
    let modes = crate::menus::MODES;
    let i = modes.iter().position(|(id, _)| *id == cur).unwrap_or(modes.len() - 1);
    modes[(i + 1) % modes.len()].0
}

/// The fixture thread of snapshot runs, which no bridge knows about.
pub(crate) fn is_fixture(session_id: &str) -> bool {
    cfg!(feature = "snapshot") && session_id == "thread-fixture"
}

/// `wrapSelection` / `wrapCodeBlock`: the selection wrapped, and where the
/// caret goes inside the result (after it, or inside an empty pair).
pub(crate) fn wrap_text(sel: &str, block: bool) -> (String, usize) {
    if block {
        let body = sel.trim_end_matches('\n');
        let out = format!("```\n{body}\n```");
        let caret = if body.is_empty() { 4 } else { out.len() };
        (out, caret)
    } else {
        let out = format!("`{sel}`");
        let caret = if sel.is_empty() { 1 } else { out.len() };
        (out, caret)
    }
}

/// `CODIBY_SNAPSHOT_THREAD=keys`: presses every shortcut on the fixture
/// thread, from the thread or from the composer, and logs what fired.
#[cfg(feature = "snapshot")]
pub(crate) mod snapshot {
    use std::time::Duration;

    use gpui_kit::*;

    use crate::app::CodibyApp;

    const STEPS: &[(&str, &str)] = &[
        ("thread", "cmd-b"),
        ("thread", "cmd-b"),
        ("thread", "cmd-shift-b"),
        ("thread", "cmd-shift-b"),
        ("thread", "cmd-shift-f"),
        ("thread", "cmd-shift-e"),
        ("thread", "cmd-shift-g"),
        ("thread", "cmd-j"),
        ("thread", "cmd-j"),
        ("thread", "cmd-w"),
        ("thread", "cmd-k"),
        ("thread", "cmd-k"),
        ("thread", "cmd-l"),
        ("composer", "shift-tab"),
        ("composer", "cmd-e"),
        ("composer", "cmd-shift-e"),
        ("composer", "up"),
        ("composer", "up"),
        ("composer", "down"),
        ("composer", "down"),
        ("composer", "cmd-enter"),
        ("composer", "escape"),
        ("thread", "r"),
        ("thread", "escape"),
    ];

    pub(crate) async fn run(view: Entity<CodibyApp>, window: AnyWindowHandle, cx: &mut AsyncApp) {
        for (target, key) in STEPS {
            let _ = cx.update_window(window, |_, window, cx| {
                view.update(cx, |app, _| {
                    if !app.sessions.iter().any(|s| s.id == crate::thread_fixture::SESSION) {
                        app.sessions.push(serde_json::from_value(serde_json::json!({"id": crate::thread_fixture::SESSION, "name": "Sticky header", "cwd": "/tmp", "permission_mode": "default"})).unwrap());
                    }
                });
                view.update(cx, |app, cx| match *target {
                    "composer" => {
                        if app.composer.read(cx).value().is_empty() {
                            app.composer.update(cx, |s, cx| s.set_value("draft", window, cx));
                        }
                        app.composer.update(cx, |s, cx| s.focus(window, cx));
                    }
                    _ => app.thread_focus.focus(window, cx),
                });
            });
            let _ = cx.update_window(window, |_, window, cx| {
                let _ = crate::snapshot_frame(window, cx);
            });
            eprintln!("keys: {target}: {key}");
            let ks = Keystroke::parse(key).unwrap();
            let _ = cx.update_window(window, move |_, window, cx| window.dispatch_keystroke(ks, cx));
            cx.background_executor().timer(Duration::from_millis(80)).await;
            let _ = cx.update_window(window, |_, window, cx| {
                let app = view.read(cx);
                let s = app.composer.read(cx);
                eprintln!(
                    "keys:   sidebar_collapsed={} right_collapsed={} search={} tab={:?} palette={} composer={:?} mode={}",
                    app.layout.sidebar_collapsed,
                    app.right.collapsed,
                    app.right.search_active,
                    app.right.tab,
                    app.palette.is_some(),
                    s.value(),
                    app.current_mode(),
                );
                let _ = window;
            });
        }
        let _ = cx.update_window(window, |_, window, _| {
            use super::*;
            for (name, action) in [
                ("Quit", Box::new(Quit) as Box<dyn Action>),
                ("Hide", Box::new(Hide)),
                ("HideOthers", Box::new(HideOthers)),
                ("Minimize", Box::new(Minimize)),
                ("ToggleFullScreen", Box::new(ToggleFullScreen)),
                ("NewTerminal", Box::new(NewTerminal)),
                ("FindInTerminal", Box::new(FindInTerminal)),
                ("NextSession", Box::new(NextSession)),
                ("ArchiveSession", Box::new(ArchiveSession)),
                ("OpenFile", Box::new(OpenFile)),
                ("NewSession", Box::new(NewSession)),
                ("NewSplitSession", Box::new(NewSplitSession)),
                ("NewFile", Box::new(NewFile)),
            ] {
                let keys: Vec<String> = window
                    .bindings_for_action(action.as_ref())
                    .iter()
                    .map(|b| b.keystrokes().iter().map(|k| k.inner().unparse(OperatingSystem::Mac)).collect::<Vec<_>>().join(" "))
                    .collect();
                eprintln!("keys: bound {name} -> {keys:?}");
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::prelude::v1::test;

    #[test]
    fn chords_become_gpui_keystrokes() {
        assert_eq!(gpui_chord("mod+shift+b").as_deref(), Some(format!("{PRIMARY_MOD}-shift-b").as_str()));
        assert_eq!(gpui_chord("mod+shift+enter").as_deref(), Some(format!("{PRIMARY_MOD}-shift-enter").as_str()));
        assert_eq!(gpui_chord("mod+alt+arrowup").as_deref(), Some(format!("{PRIMARY_MOD}-alt-up").as_str()));
    }

    #[test]
    fn overrides_replace_or_unbind_defaults() {
        let o = serde_json::json!({"toggle-sidebar": "mod+alt+s", "command-palette": null});
        let chords = effective_chords(o.as_object().unwrap());
        assert!(chords.contains(&("toggle-sidebar", format!("{PRIMARY_MOD}-alt-s"))));
        assert!(!chords.iter().any(|(id, _)| *id == "command-palette"));
        assert!(chords.contains(&("toggle-terminals", format!("{PRIMARY_MOD}-j"))));
        // Mod+N is a new standalone session; New File moved to Alt+Mod+N.
        assert!(chords.contains(&("new-session", format!("{PRIMARY_MOD}-n"))));
        assert!(chords.contains(&("new-file", format!("{PRIMARY_MOD}-alt-n"))));
        // Unbound by default and not overridden: no chord.
        assert!(!chords.iter().any(|(id, _)| *id == "clear-chat"));
    }

    #[test]
    fn every_bound_default_has_an_action_or_is_listed_as_missing() {
        for (id, ..) in COMMANDS {
            assert!(command_action(id).is_some(), "missing action for {id}");
        }
    }

    #[test]
    fn shift_tab_cycles_permission_modes() {
        assert_eq!(next_mode("default"), "acceptEdits");
        assert_eq!(next_mode("acceptEdits"), "plan");
        assert_eq!(next_mode("plan"), "bypassPermissions");
        assert_eq!(next_mode("bypassPermissions"), "default");
    }

    #[test]
    fn wraps_selections() {
        assert_eq!(wrap_text("x", false), ("`x`".into(), 3));
        assert_eq!(wrap_text("", false), ("``".into(), 1));
        assert_eq!(wrap_text("a\nb\n", true), ("```\na\nb\n```".into(), 11));
        assert_eq!(wrap_text("", true), ("```\n\n```".into(), 4));
    }

    #[test]
    fn space_all_iso_and_ansi_chords_parse() {
        for chord in ["ctrl-`", "ctrl-º", "ctrl-°", "ctrl-§", "ctrl-|", "ctrl-0"] {
            let ks = Keystroke::parse(chord).unwrap_or_else(|e| panic!("{chord}: {e}"));
            assert!(ks.modifiers.control, "{chord} must require control");
        }
    }
}
