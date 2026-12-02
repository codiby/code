//! Codiby Code, native shell. Talks to the same bridge server the Electron
//! app embeds (`server.js` on port 3111) and redraws its UI with GPUI.

mod api;
mod app;
mod chat;
mod composer;
mod format;
mod sidebar;
mod statusbar;
mod titlebar;
mod workspace;
mod model;
mod theme;
mod tree;
mod ui;
mod views;
#[cfg(all(feature = "snapshot", target_os = "macos"))]
mod webview_spike;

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

fn main() {
    gpui_kit::application().with_assets(gpui_kit::assets::AllAssets).run(|cx| {
        gpui_kit::init(cx);
        cx.text_system()
            .add_fonts(FONTS.iter().map(|b| Cow::Borrowed(*b)).collect())
            .expect("embedded fonts");
        Theme::change(ThemeMode::Dark, None, cx);

        let bounds = Bounds::centered(None, size(px(1440.), px(900.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitleBar::title_bar_options()),
            window_min_size: Some(size(px(900.), px(560.))),
            ..Default::default()
        };
        let (_window, _view) =
            gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| app::CodibyApp::new(window, cx)))
                .expect("open main window");
        cx.activate(true);
        #[cfg(feature = "snapshot")]
        snapshot::schedule(_window, _view, cx);
    });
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
        if std::env::var("CODIBY_BENCH_OPEN_ALL").is_ok() {
            return bench_open_all(view, cx);
        }
        let Ok(path) = std::env::var("CODIBY_SNAPSHOT") else { return };
        let session = std::env::var("CODIBY_SNAPSHOT_SESSION").ok();
        // `CODIBY_SNAPSHOT_NAV=<view>` opens a nav view before the shot.
        let nav = std::env::var("CODIBY_SNAPSHOT_NAV").ok();
        let nav_view = match nav.as_deref() {
            Some("board" | "board-list" | "board-drawer") => Some(crate::model::NavView::Board),
            Some("automations" | "automations-drawer") => Some(crate::model::NavView::Automations),
            Some("agent") => Some(crate::model::NavView::Agent),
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
        cx.spawn(async move |cx| {
            cx.background_executor().timer(Duration::from_millis(if nav_view.is_some() { 5000 } else { 2500 })).await;
            if let Some(id) = session {
                let _ = cx.update(|cx| view.update(cx, |v, cx| v.open_session(id, cx)));
                cx.background_executor().timer(Duration::from_millis(2500)).await;
            }
            let _ = cx.update_window(window, |_, window, _| window.refresh());
            cx.background_executor().timer(Duration::from_millis(300)).await;
            let res = cx.update_window(window, |_, window, _| window.render_to_image());
            match res {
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
