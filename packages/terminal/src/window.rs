//! Detaching: a [`Terminal`] shown in a window of its own. The window gets a
//! fresh [`TerminalView`] that claims the grid size, so the window's size
//! drives the PTY while it is open. Docking back (the header button or
//! closing the window) emits an event; the host then shows the terminal in
//! its own view again and calls [`TerminalView::claim`] there.

use std::rc::Rc;

use gpui_kit::assets::IconName;
use gpui_kit::component::{Icon, TitleBar};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::model::Terminal;
use crate::theme::TerminalTheme;
use crate::view::TerminalView;

#[derive(Clone, Debug, PartialEq)]
pub enum TerminalWindowEvent {
    /// The dock button: the window is closing and the terminal goes back.
    Dock,
    /// The window was closed from the titlebar or ⌘W; also a dock.
    Closed,
    /// The kill button. The host ends the process; the window stays until
    /// the host closes it.
    Kill,
}

pub struct WindowSpec {
    /// Window and header title (e.g. the terminal's name).
    pub title: SharedString,
    /// Second line of context in the header (e.g. what it belongs to).
    pub subtitle: SharedString,
    pub size: Size<Pixels>,
    /// Show a kill button next to "Dock".
    pub kill_button: bool,
}

pub struct TerminalWindow {
    view: Entity<TerminalView>,
    title: SharedString,
    subtitle: SharedString,
    theme: Rc<TerminalTheme>,
    kill_button: bool,
    _subs: Vec<Subscription>,
}

impl EventEmitter<TerminalWindowEvent> for TerminalWindow {}

impl TerminalWindow {
    /// Opens `terminal` in a new window. Returns the window and its root
    /// view; subscribe to the latter for [`TerminalWindowEvent`]s.
    pub fn open(
        terminal: Entity<Terminal>,
        spec: WindowSpec,
        theme: TerminalTheme,
        cx: &mut App,
    ) -> Result<(AnyWindowHandle, Entity<TerminalWindow>)> {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, spec.size, cx))),
            titlebar: Some(TitlebarOptions { title: Some(spec.title.clone()), ..TitleBar::title_bar_options() }),
            window_min_size: Some(size(px(360.), px(200.))),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, move |window, cx| {
            cx.new(|cx| {
                let view = cx.new(|cx| TerminalView::new(terminal.clone(), theme.clone(), cx));
                view.update(cx, |v, cx| v.claim(cx));
                window.focus(&view.focus_handle(cx), cx);
                let this = cx.weak_entity();
                window.on_window_should_close(cx, move |_, cx| {
                    let _ = this.update(cx, |_, cx| cx.emit(TerminalWindowEvent::Closed));
                    true
                });
                let observe = cx.observe(&terminal, |_, _, cx| cx.notify());
                Self {
                    view,
                    title: spec.title,
                    subtitle: spec.subtitle,
                    theme: Rc::new(theme),
                    kill_button: spec.kill_button,
                    _subs: vec![observe],
                }
            })
        })
    }

    /// Closes a terminal window from the host side (no event is emitted).
    pub fn close(window: AnyWindowHandle, cx: &mut App) {
        let _ = window.update(cx, |_, window, _| window.remove_window());
    }

    /// Brings a terminal window to the front.
    pub fn activate(window: AnyWindowHandle, cx: &mut App) {
        let _ = window.update(cx, |_, window, _| window.activate_window());
    }

    pub fn view(&self) -> &Entity<TerminalView> {
        &self.view
    }

    pub fn set_title(&mut self, title: SharedString, subtitle: SharedString, window: &mut Window, cx: &mut Context<Self>) {
        if title != self.title {
            window.set_window_title(&title);
        }
        self.title = title;
        self.subtitle = subtitle;
        cx.notify();
    }

    pub fn set_theme(&mut self, theme: TerminalTheme, cx: &mut Context<Self>) {
        self.theme = Rc::new(theme.clone());
        self.view.update(cx, |v, cx| v.set_theme(theme, cx));
        cx.notify();
    }

    fn header(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = &self.theme.chrome;
        let exit = self.view.read(cx).terminal().read(cx).exit_code();
        let focused = self.view.focus_handle(cx).contains_focused(window, cx);
        let button = |id: &'static str, icon: IconName, label: &'static str| {
            div()
                .id(id)
                .h(px(24.))
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(5.))
                .rounded(px(5.))
                .text_size(px(11.5))
                .text_color(c.text)
                .cursor_pointer()
                .hover(|s| s.bg(c.hover))
                .child(Icon::new(icon).size(px(13.)).text_color(c.muted))
                .child(label)
        };
        div()
            .id("terminal-window-header")
            .h(px(38.))
            .flex_none()
            .flex()
            .items_center()
            .pl(px(80.))
            .pr(px(8.))
            .gap(px(8.))
            .border_b_1()
            .border_color(if focused { c.focus_ring } else { c.border })
            .bg(c.surface)
            .font_family(c.font_family.clone())
            .on_mouse_down(MouseButton::Left, |ev, window, _| {
                if ev.click_count == 2 {
                    window.titlebar_double_click();
                } else {
                    window.start_window_move();
                }
            })
            .child(Icon::new(IconName::SquareTerminal).size(px(14.)).text_color(c.muted))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_baseline()
                    .gap(px(8.))
                    .child(div().flex_none().max_w(px(320.)).truncate().text_size(px(12.5)).font_weight(FontWeight::MEDIUM).text_color(c.text).child(self.title.clone()))
                    .child(div().min_w_0().truncate().text_size(px(11.5)).text_color(c.muted).child(self.subtitle.clone()))
                    .when_some(exit, |d, code| {
                        d.child(
                            div()
                                .flex_none()
                                .text_size(px(11.))
                                .text_color(if code == 0 { c.muted } else { c.danger })
                                .child(format!("exited {code}")),
                        )
                    }),
            )
            .child(
                button("terminal-window-dock", IconName::ArrowDownToLine, "Dock")
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|_, _, window, cx| {
                        cx.emit(TerminalWindowEvent::Dock);
                        window.remove_window();
                    })),
            )
            .when(self.kill_button && exit.is_none(), |d| {
                d.child(
                    button("terminal-window-kill", IconName::X, "Kill")
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(|_, _, _, cx| cx.emit(TerminalWindowEvent::Kill))),
                )
            })
    }
}

impl Render for TerminalWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(crate::theme::hsla(self.theme.palette.background))
            .child(self.header(window, cx))
            .child(div().flex_1().min_h_0().child(self.view.clone()))
    }
}
