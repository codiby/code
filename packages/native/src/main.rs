#![cfg_attr(all(target_os = "windows", not(debug_assertions)), windows_subsystem = "windows")]
//! Codiby Code, native shell. Talks to the same bridge server the Electron
//! app embeds (`server.js` on port 3111) and redraws its UI with GPUI.

/// Shadows std's `eprintln!` for the whole crate: std's panics when stderr
/// can't be written (a closed pipe once whoever launched the app is gone),
/// and a log line must never take the app down.
macro_rules! eprintln {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stderr(), $($arg)*);
    }};
}

mod api;
mod app;
#[cfg(target_os = "macos")]
mod browser;
#[cfg(target_os = "macos")]
mod browser_window;
mod chat;
mod chat_state;
mod checklist_ui;
mod diff_view;
mod folder_picker;
mod suggestions_ui;
mod direct;
mod dock;
mod dock_panes;
mod images;
#[cfg(feature = "snapshot")]
mod thread_fixture;
mod composer;
mod composer_extras;
mod dictation;
mod format;
mod groups_ui;
mod layout;
mod markdown;
mod sidebar;
mod sidebar_inbox;
#[allow(dead_code)]
mod statusbar;
mod terminal;
#[allow(dead_code)]
mod titlebar;
mod workspace;
mod menus;
mod new_session;
mod notebook;
mod model;
mod overlays;
mod palette;
mod permission;
mod remotes;
mod quote_ui;
mod reply;
mod selection;
mod shell;
mod shortcuts;
mod right_panel;
mod spaces;
mod theme;
mod tree;
mod ui;
mod updater;
mod views;
#[cfg(all(feature = "snapshot", target_os = "macos"))]
mod webview_spike;
#[cfg(all(feature = "snapshot", target_os = "macos"))]
mod browser_selftest;
#[cfg(all(feature = "snapshot", target_os = "macos"))]
mod typing_selftest;
#[cfg(feature = "snapshot")]
mod perf;

use std::borrow::Cow;

use gpui_kit::component::{Theme, ThemeMode, TitleBar};
use gpui_kit::*;

const FONTS: &[&[u8]] = &[
    include_bytes!("../assets/fonts/Geist-Light.ttf"),
    include_bytes!("../assets/fonts/Geist-Regular.ttf"),
    include_bytes!("../assets/fonts/Geist-Medium.ttf"),
    include_bytes!("../assets/fonts/Geist-SemiBold.ttf"),
    include_bytes!("../assets/fonts/Geist-Bold.ttf"),
    include_bytes!("../assets/fonts/GeistMono-Regular.ttf"),
    include_bytes!("../assets/fonts/GeistMono-Medium.ttf"),
];

fn open_main_window(cx: &mut App) -> (AnyWindowHandle, Entity<app::CodibyApp>) {
    let bounds = Bounds::centered(None, size(px(1440.), px(900.)), cx);
    #[cfg(feature = "snapshot")]
    let window_bounds = if std::env::var("CODIBY_PERF_MAXIMIZED").is_ok() {
        WindowBounds::Maximized(bounds)
    } else {
        WindowBounds::Windowed(bounds)
    };
    #[cfg(not(feature = "snapshot"))]
    let window_bounds = WindowBounds::Windowed(bounds);
    let mut tb = TitleBar::title_bar_options();
    #[cfg(target_os = "macos")]
    {
        tb.traffic_light_position = Some(point(px(14.), px(16.)));
    }
    #[cfg(not(target_os = "macos"))]
    {
        tb.title = Some("Codiby Code".into());
        tb.traffic_light_position = None;
    }
    let options = WindowOptions {
        window_bounds: Some(window_bounds),
        titlebar: Some(tb),
        window_min_size: Some(size(px(500.), px(420.))),
        ..Default::default()
    };
    gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| app::CodibyApp::new(window, cx)))
        .expect("open main window")
}

fn main() {
    shell::init_diagnostics();
    shell::collect_argv_files();
    if !shell::acquire_single_instance() {
        return;
    }
    shell::resolve_or_spawn_bridge();
    shell::install_cli_script();

    let app = gpui_kit::application().with_assets(gpui_kit::assets::AllAssets);
    app.on_open_urls(|urls| {
        shell::enqueue_open_urls(&urls);
    });
    app.on_reopen(|cx| {
        if let Some(w) = cx.windows().first().copied() {
            let _ = w.update(cx, |_, win, _| win.activate_window());
        } else {
            let _ = open_main_window(cx);
        }
        cx.activate(true);
    });
    app.run(|cx| {
        gpui_kit::init(cx);
        notebook::view::init(cx);
        shortcuts::bind_keys(cx);
        quote_ui::bind_keys(cx);
        cx.on_app_quit(|_| async {
            shell::kill_sidecar();
        })
        .detach();
        cx.text_system()
            .add_fonts(FONTS.iter().map(|b| Cow::Borrowed(*b)).collect())
            .expect("embedded fonts");
        Theme::change(ThemeMode::Dark, None, cx);

        let (_window, _view) = open_main_window(cx);
        cx.activate(true);
        #[cfg(feature = "snapshot")]
        snapshot::schedule(_window, _view, cx);
    });
}

/// Draws a fresh frame and returns it as an image. Drawing here instead of
/// taking the last presented frame keeps shots current when macOS throttles
/// an occluded window's display link.
#[cfg(feature = "snapshot")]
pub(crate) fn snapshot_frame(window: &mut Window, cx: &mut App) -> anyhow::Result<image::RgbaImage> {
    window.draw(cx).clear(cx);
    window.render_to_image()
}

/// `CODIBY_SNAPSHOT=/tmp/out.png [CODIBY_SNAPSHOT_SESSION=<id>]` waits for the
/// first data, renders the window offscreen to a PNG and quits. Lets the UI be
/// compared against the web build without screen-recording permission.
#[cfg(feature = "snapshot")]
mod snapshot {
    use std::time::Duration;

    use gpui_kit::*;

    pub fn schedule(window: AnyWindowHandle, view: Entity<crate::app::CodibyApp>, cx: &mut App) {
        #[cfg(target_os = "macos")]
        if std::env::var("CODIBY_WEBVIEW_SPIKE").is_ok() {
            return crate::webview_spike::run(window, cx);
        }
        #[cfg(target_os = "macos")]
        if std::env::var("CODIBY_BROWSER_SELFTEST").is_ok() {
            return crate::browser_selftest::run(view, Some(window), cx);
        }
        #[cfg(target_os = "macos")]
        if std::env::var("CODIBY_SELFTEST_TYPING").is_ok() {
            return crate::typing_selftest::run(view, window, cx);
        }
        if let Ok(target) = std::env::var("CODIBY_PERF") {
            if std::env::var("CODIBY_THEME").as_deref() == Ok("light") {
                view.update(cx, |v, cx| v.apply_theme(true, cx));
            }
            return crate::perf::run(view, window, target, cx);
        }
        if std::env::var("CODIBY_BENCH_OPEN_ALL").is_ok() {
            return bench_open_all(view, cx);
        }
        // `CODIBY_THEME=light` renders the light theme.
        if std::env::var("CODIBY_THEME").as_deref() == Ok("light") {
            view.update(cx, |v, cx| v.apply_theme(true, cx));
        }
        let Ok(path) = std::env::var("CODIBY_SNAPSHOT") else { return };
        if let Ok(spec) = std::env::var("CODIBY_SNAPSHOT_NEWSEND") {
            return crate::new_session::snapshot::run(view, window, path, spec, cx);
        }
        if let Ok(pages) = std::env::var("CODIBY_SNAPSHOT_MD") {
            return markdown_pages(view, window, path, pages.parse().unwrap_or(6), cx);
        }
        if let Ok(scenario) = std::env::var("CODIBY_SNAPSHOT_THREAD") {
            return thread_fixture(view, window, path, scenario, cx);
        }
        let session = std::env::var("CODIBY_SNAPSHOT_SESSION").ok();
        // `CODIBY_SNAPSHOT_NAV=<view>` opens a nav view before the shot.
        let nav = std::env::var("CODIBY_SNAPSHOT_NAV").ok();
        let nav_view = match nav.as_deref() {
            Some("board" | "board-list" | "board-drawer") => Some(crate::model::NavView::Board),
            Some("automations" | "automations-drawer") => Some(crate::model::NavView::Automations),
            Some("archived") => Some(crate::model::NavView::Archived),
            _ => None,
        };
        if let Some(v) = nav_view {
            let list = nav.as_deref() == Some("board-list");
            view.update(cx, |app, cx| {
                app.nav = v;
                app.board.set_list(list);
                if nav.as_deref() == Some("board-drawer") {
                    app.board.open_first();
                }
                if nav.as_deref() == Some("automations-drawer") {
                    app.automations.select_first();
                }
                cx.notify();
            });
        }
        // `overview` goes through the views' own opener.
        let named_nav = nav.clone().filter(|n| n == "overview");
        cx.spawn(async move |cx| {
            cx.background_executor().timer(Duration::from_millis(if nav_view.is_some() { 5000 } else { 2500 })).await;
            if let Some(nav) = named_nav {
                let _ = cx.update(|cx| view.update(cx, |v, cx| v.open_nav(&nav, cx)));
                cx.background_executor().timer(Duration::from_millis(2500)).await;
            }
            // `CODIBY_SNAPSHOT_SPACE=all|<1..9>|<key>[:tint]` selects a Space before the shot.
            if let Ok(spec) = std::env::var("CODIBY_SNAPSHOT_SPACE") {
                let (sel, open_tint) = match spec.strip_suffix(":tint") {
                    Some(s) => (s, true),
                    None => (spec.as_str(), false),
                };
                let _ = cx.update(|cx| {
                    view.update(cx, |v, cx| {
                        if sel == "all" || sel == "0" {
                            v.select_space(None, cx);
                        } else if let Ok(n) = sel.parse::<usize>() {
                            v.select_space_index(n, cx);
                        } else {
                            v.select_space(Some(sel.to_owned()), cx);
                        }
                        if open_tint {
                            v.spaces.tint_popover = true;
                        }
                        cx.notify();
                    })
                });
                cx.background_executor().timer(Duration::from_millis(600)).await;
            }
            // `CODIBY_SNAPSHOT_COLLAPSED=1` collapses the sidebar to 0px before the shot.
            if std::env::var("CODIBY_SNAPSHOT_COLLAPSED").is_ok() {
                let _ = cx.update(|cx| {
                    view.update(cx, |v, cx| {
                        v.layout.set_sidebar_collapsed_immediate(true);
                        cx.notify();
                    })
                });
                cx.background_executor().timer(Duration::from_millis(200)).await;
            }
            // `CODIBY_SNAPSHOT_SPLIT=2|3` groups the first N open sessions in the active Space for visual verification.
            if let Some(n) = std::env::var("CODIBY_SNAPSHOT_SPLIT").ok().and_then(|s| s.parse::<usize>().ok()) {
                let n = n.clamp(2, 3);
                let _ = cx.update(|cx| {
                    view.update(cx, |v, cx| {
                        let ids: Vec<String> = v
                            .active_space_section()
                            .map(|sec| {
                                let (_, today) = crate::spaces::partition_pinned_and_today(&sec.nodes);
                                today.into_iter().map(|s| s.id.clone()).collect::<Vec<_>>()
                            })
                            .unwrap_or_default();
                        let ids = if ids.len() >= n {
                            ids
                        } else {
                            v.sessions.iter().filter(|s| s.status != "archived").take(n).map(|s| s.id.clone()).collect()
                        };
                        if ids.len() >= 2 {
                            let target = ids[0].clone();
                            for src in ids.iter().take(n).skip(1) {
                                v.group_session_into(src, &target, cx);
                            }
                            v.select_session(target, cx);
                        }
                    })
                });
                cx.background_executor().timer(Duration::from_millis(1200)).await;
            }
            // `CODIBY_SNAPSHOT_DRAWER=resources|agents|terminal` opens that panel before the shot.
            if let Ok(d) = std::env::var("CODIBY_SNAPSHOT_DRAWER") {
                let _ = cx.update_window(window, |_, window, cx| {
                    view.update(cx, |v, cx| {
                        match d.as_str() {
                            "resources" => {
                                v.right.drawer = Some(crate::right_panel::Drawer::Resources);
                                if let Some(id) = v.active.clone() {
                                    v.load_resources(&id, cx);
                                }
                            }
                            "agents" => v.right.drawer = Some(crate::right_panel::Drawer::Agents),
                            "terminal" => {
                                if let Some(id) = v.active.clone() {
                                    v.terminals.open.insert(id);
                                }
                            }
                            _ => {}
                        }
                        v.layout.sheet_anim = 1.;
                        let _ = window;
                        cx.notify();
                    })
                });
                cx.background_executor().timer(Duration::from_millis(400)).await;
            }
            if let Some(id) = session {
                let _ = cx.update(|cx| view.update(cx, |v, cx| v.open_session(id.clone(), cx)));
                cx.background_executor().timer(Duration::from_millis(2500)).await;
                // `CODIBY_SNAPSHOT_PERM=<json PermissionRequest>` shows a prompt.
                if let Some(req) = std::env::var("CODIBY_SNAPSHOT_PERM").ok().and_then(|j| serde_json::from_str::<serde_json::Value>(&j).ok()) {
                    let frame = serde_json::json!({"sessionId": id, "request": req});
                    let _ = cx.update(|cx| view.update(cx, |v, cx| {
                        v.on_permission_frame("permission_request", &frame);
                        v.chat_follow();
                        cx.notify();
                    }));
                    cx.background_executor().timer(Duration::from_millis(400)).await;
                }
            }
            // `CODIBY_SNAPSHOT_STAGE_CWD=<folder>` picks the new-session stage's folder.
            if let Ok(cwd) = std::env::var("CODIBY_SNAPSHOT_STAGE_CWD") {
                let _ = cx.update(|cx| view.update(cx, |v, cx| { v.draft.cwd = Some(cwd); v.ensure_stage_git(cx); cx.notify(); }));
                cx.background_executor().timer(Duration::from_millis(1500)).await;
            }
            let created_terminal = crate::terminal::snapshot::run(view.clone(), window, cx).await;
            // `CODIBY_SNAPSHOT_PALETTE=<query>` opens the command palette.
            if let Ok(q) = std::env::var("CODIBY_SNAPSHOT_PALETTE") {
                let _ = cx.update_window(window, |_, window, cx| {
                    view.update(cx, |v, cx| {
                        v.toggle_palette(window, cx);
                        if let Some(p) = &v.palette {
                            p.input.update(cx, |s, cx| s.set_value(q, window, cx));
                        }
                        cx.notify();
                    })
                });
            }
            // `CODIBY_SNAPSHOT_MODAL=memory|skills|settings|usage` opens a sidebar
            // overlay; `settings:<section>` (appearance, keyboard, tab-groups,
            // project:<n>[:defaults|sessions]) and `memory:<project n>[:edit]`
            // or `skills:<row n>` pick something inside it.
            if let Ok(m) = std::env::var("CODIBY_SNAPSHOT_MODAL") {
                let _ = cx.update_window(window, |_, window, cx| view.update(cx, |v, cx| v.snapshot_modal(&m, window, cx)));
                cx.background_executor().timer(Duration::from_millis(1500)).await;
                let _ = cx.update_window(window, |_, window, cx| view.update(cx, |v, cx| v.snapshot_modal_pick(&m, window, cx)));
                cx.background_executor().timer(Duration::from_millis(1500)).await;
            }
            // `CODIBY_SNAPSHOT_MENU=model|effort|mode|folder` opens that select.
            if let Ok(m) = std::env::var("CODIBY_SNAPSHOT_MENU") {
                use crate::menus::Menu;
                let menu = match m.as_str() { "effort" => Menu::Effort, "mode" => Menu::Mode, "folder" => Menu::Folder, "host" => Menu::Host, "provider" => Menu::Provider, _ => Menu::Model };
                let _ = cx.update(|cx| view.update(cx, |v, cx| { v.open_menu = Some(menu); cx.notify(); }));
            }
            if let Some(nav) = nav {
                let _ = cx.update(|cx| view.update(cx, |v, cx| v.open_nav(&nav, cx)));
                cx.background_executor().timer(Duration::from_millis(2500)).await;
            }
            // `CODIBY_SNAPSHOT_DOCK="tool=explorer|search|changes;mode=right|below|max|hidden;below;menu;spotlight[=<query>]"`.
            if let Ok(spec) = std::env::var("CODIBY_SNAPSHOT_DOCK") {
                let _ = cx.update_window(window, |_, window, cx| view.update(cx, |v, cx| v.snapshot_dock(&spec, window, cx)));
                cx.background_executor().timer(Duration::from_millis(800)).await;
                // `CODIBY_SNAPSHOT_DOCK_WAIT=<ms>` leaves time for live changes (a notebook edit) to land.
                if let Some(ms) = std::env::var("CODIBY_SNAPSHOT_DOCK_WAIT").ok().and_then(|v| v.parse().ok()) {
                    cx.background_executor().timer(Duration::from_millis(ms)).await;
                }
                if let Ok(block) = std::env::var("CODIBY_SNAPSHOT_NOTEBOOK_CURSOR") {
                    for target in block.split(',') {
                        let target = target.to_owned();
                        let _ = cx.update(|cx| {
                            view.update(cx, |v, cx| {
                                if let Some(sid) = v.active.clone() {
                                    v.notebook_point(&sid, &target, cx);
                                }
                            })
                        });
                        cx.background_executor().timer(Duration::from_millis(600)).await;
                    }
                }
                if std::env::var_os("CODIBY_SNAPSHOT_NOTEBOOK_AGENT_TYPING").is_some() {
                    let _ = cx.update(|cx| {
                        view.update(cx, |v, cx| {
                            if let Some(sid) = v.active.clone() {
                                v.notebook_selftest_agent_typing(&sid, cx);
                            }
                        })
                    });
                    cx.background_executor().timer(Duration::from_millis(120)).await;
                }
                if std::env::var_os("CODIBY_SNAPSHOT_NOTEBOOK_LINKS").is_some() {
                    let _ = cx.update_window(window, |_, window, cx| {
                        let nb = view.update(cx, |v, _| v.active.clone().and_then(|sid| v.notebook_selftest_links(&sid)));
                        if let Some(nb) = nb {
                            crate::notebook::view::NotebookView::selftest_links(&nb, window, cx);
                        }
                    });
                }
                if let Ok(which) = std::env::var("CODIBY_SNAPSHOT_NOTEBOOK_MENU") {
                    let _ = cx.update(|cx| view.update(cx, |v, cx| {
                        if let Some(sid) = v.active.clone() {
                            v.notebook_selftest_menu(&sid, &which, cx);
                        }
                    }));
                }
                if std::env::var_os("CODIBY_SNAPSHOT_NOTEBOOK_TYPE").is_some() {
                    let _ = cx.update_window(window, |_, window, cx| {
                        view.update(cx, |v, cx| {
                            if let Some(sid) = v.active.clone() {
                                v.notebook_selftest(&sid, window, cx);
                            }
                        })
                    });
                    cx.background_executor().timer(Duration::from_millis(1500)).await;
                }
            }
            crate::layout::snapshot::run(view.clone(), window, cx).await;
            crate::terminal::snapshot::after_drag(view.clone(), window, cx).await;
            let _ = cx.update_window(window, |_, window, _| window.refresh());
            cx.background_executor().timer(Duration::from_millis(300)).await;
            let res = cx.update_window(window, |_, window, cx| crate::snapshot_frame(window, cx));
            match res {
                Ok(Ok(img)) => match img.save(&path) {
                    Ok(()) => eprintln!("snapshot: wrote {path}"),
                    Err(e) => eprintln!("snapshot: save failed: {e}"),
                },
                Ok(Err(e)) | Err(e) => eprintln!("snapshot: render failed: {e}"),
            }
            if let Some((sid, pid)) = created_terminal {
                crate::terminal::snapshot::kill(&sid, &pid);
            }
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    }

    /// `CODIBY_SNAPSHOT_MD=<pages>`: shows the markdown fixture thread and
    /// writes one shot per viewport, scrolling down, as `<stem>-<n>.png`.
    fn markdown_pages(view: Entity<crate::app::CodibyApp>, window: AnyWindowHandle, path: String, pages: usize, cx: &mut App) {
        use crate::markdown::fixture;
        cx.spawn(async move |cx| {
            cx.background_executor().timer(Duration::from_millis(2500)).await;
            let _ = cx.update(|cx| {
                fixture::prime();
                view.update(cx, |app, cx| {
                    // Pages scroll by pixels, so every row needs its height.
                    app.chat_list = crate::chat::new_chat_list().measure_all();
                    app.chats.insert(
                        fixture::SESSION.into(),
                        crate::app::Chat { messages: fixture::messages(), loaded: true, ..Default::default() },
                    );
                    app.active = Some(fixture::SESSION.into());
                    app.nav = crate::model::NavView::Sessions;
                    cx.notify();
                })
            });
            cx.background_executor().timer(Duration::from_millis(1500)).await;
            let stem = path.trim_end_matches(".png").to_owned();
            let mut y = 0.;
            for page in 0..pages {
                let _ = cx.update(|cx| view.update(cx, |app, cx| {
                    app.chat_scroll_to(y, cx);
                    cx.notify();
                }));
                let _ = cx.update_window(window, |_, window, _| window.refresh());
                cx.background_executor().timer(Duration::from_millis(1200)).await;
                let res = cx.update_window(window, |_, window, cx| {
                    let img = crate::snapshot_frame(window, cx);
                    (img, window.scale_factor(), window.viewport_size())
                });
                let Ok((Ok(mut img), scale, viewport)) = res else {
                    eprintln!("snapshot: render failed");
                    break;
                };
                #[cfg(target_os = "macos")]
                for (b, wv) in cx.update(|_| crate::markdown::visible_html_frames()) {
                    if let Ok(png) = wv.screenshot().await {
                        if let Ok(shot) = image::load_from_memory(&png) {
                            let w = (f32::from(b.size.width) * scale) as u32;
                            let h = (f32::from(b.size.height) * scale) as u32;
                            let shot = image::imageops::resize(&shot.to_rgba8(), w, h, image::imageops::FilterType::Triangle);
                            image::imageops::overlay(&mut img, &shot, (f32::from(b.origin.x) * scale) as i64, (f32::from(b.origin.y) * scale) as i64);
                        }
                    }
                }
                let out = format!("{stem}-{page}.png");
                match img.save(&out) {
                    Ok(()) => eprintln!("snapshot: wrote {out}"),
                    Err(e) => eprintln!("snapshot: save failed: {e}"),
                }
                // A viewport minus some overlap, so no row falls between shots.
                y += f32::from(viewport.height) * 0.6;
            }
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    }

    /// `CODIBY_SNAPSHOT_THREAD=done|queued|viewer`: the frames of a turn with
    /// pictures, ended (`done`), running with messages queued (`queued`), or
    /// ended with the picture viewer open (`viewer`).
    fn thread_fixture(view: Entity<crate::app::CodibyApp>, window: AnyWindowHandle, path: String, scenario: String, cx: &mut App) {
        use crate::thread_fixture as fx;
        cx.spawn(async move |cx| {
            cx.background_executor().timer(Duration::from_millis(2500)).await;
            let _ = cx.update(|cx| {
                view.update(cx, |app, cx| {
                    app.chats.insert(fx::SESSION.into(), fx::chat(scenario == "queued"));
                    if scenario.starts_with("selection") || scenario == "keys" {
                        app.sessions.push(serde_json::from_value(serde_json::json!({"id": fx::SESSION, "name": "Sticky header", "cwd": "/tmp"})).expect("fixture session"));
                    }
                    app.active = Some(fx::SESSION.into());
                    app.nav = crate::model::NavView::Sessions;
                    app.chat_follow();
                    cx.notify();
                })
            });
            cx.background_executor().timer(Duration::from_millis(1200)).await;
            if scenario == "viewer" {
                let _ = cx.update_window(window, |_, window, cx| {
                    view.update(cx, |app, cx| app.open_image(fx::SESSION, &crate::images::key("u1", 0), window, cx))
                });
                cx.background_executor().timer(Duration::from_millis(600)).await;
            }
            // Pictures decode off the main thread: draw until they are in.
            for _ in 0..4 {
                let _ = cx.update_window(window, |_, window, cx| {
                    let _ = crate::snapshot_frame(window, cx);
                });
                cx.background_executor().timer(Duration::from_millis(500)).await;
            }
            if scenario.starts_with("selection") {
                crate::quote_ui::snapshot::run(view.clone(), window, &scenario, cx).await;
            }
            if scenario == "keys" {
                crate::shortcuts::snapshot::run(view.clone(), window, cx).await;
            }
            match cx.update_window(window, |_, window, cx| crate::snapshot_frame(window, cx)) {
                Ok(Ok(img)) => match img.save(&path) {
                    Ok(()) => eprintln!("snapshot: wrote {path}"),
                    Err(e) => eprintln!("snapshot: save failed: {e}"),
                },
                Ok(Err(e)) | Err(e) => eprintln!("snapshot: render failed: {e}"),
            }
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    }

    /// Opens every open session in turn, keeping all of them subscribed, then
    /// prints how many messages are held and stays open to be measured.
    fn bench_open_all(view: Entity<crate::app::CodibyApp>, cx: &mut App) {
        cx.spawn(async move |cx| {
            cx.background_executor().timer(Duration::from_millis(2500)).await;
            let ids = cx
                .update(|cx| view.update(cx, |v, _| {
                    v.keep_subscriptions = true;
                    v.open_session_ids()
                }))
                ;
            for id in &ids {
                let _ = cx.update(|cx| view.update(cx, |v, cx| v.open_session(id.clone(), cx)));
                cx.background_executor().timer(Duration::from_millis(600)).await;
            }
            cx.background_executor().timer(Duration::from_millis(2000)).await;
            let n = cx.update(|cx| view.read(cx).loaded_message_count());
            eprintln!("bench: opened {} sessions, {} messages held", ids.len(), n);
        })
        .detach();
    }
}
