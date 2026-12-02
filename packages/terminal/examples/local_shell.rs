//! The library driven by a local shell instead of a server: a PTY from
//! `alacritty_terminal::tty`, its output fed to a `Terminal`, the terminal's
//! `Input` / `Resize` events written back to the PTY.
//!
//! ```sh
//! cargo run --example local_shell
//! ```
//!
//! ⌘D pops the terminal out into its own window (and back), ⌘F finds, drag
//! selects, ⌘C copies.

use std::io::{Read, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use alacritty_terminal::event::{OnResize, WindowSize};
use alacritty_terminal::tty::{self, Options};
use codiby_terminal::{Terminal, TerminalEvent, TerminalTheme, TerminalView, TerminalWindow, TerminalWindowEvent, WindowSpec};
use gpui_kit::*;

actions!(local_shell, [ToggleDetach]);

struct Shell {
    view: Entity<TerminalView>,
    detached: Option<AnyWindowHandle>,
    _subs: Vec<Subscription>,
}

impl Shell {
    fn toggle_detach(&mut self, _: &ToggleDetach, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(w) = self.detached.take() {
            TerminalWindow::close(w, cx);
            self.dock(window, cx);
            return;
        }
        let terminal = self.view.read(cx).terminal().clone();
        let spec = WindowSpec { title: "shell".into(), subtitle: "local".into(), size: size(px(720.), px(440.)), kill_button: false };
        if let Ok((handle, win)) = TerminalWindow::open(terminal, spec, TerminalTheme::default(), cx) {
            let sub = cx.subscribe_in(&win, window, |this, _, ev: &TerminalWindowEvent, window, cx| {
                if matches!(ev, TerminalWindowEvent::Dock | TerminalWindowEvent::Closed) {
                    this.detached = None;
                    this.dock(window, cx);
                }
            });
            self._subs.push(sub);
            self.detached = Some(handle);
        }
        cx.notify();
    }

    fn dock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.view.update(cx, |v, cx| v.claim(cx));
        window.focus(&self.view.focus_handle(cx), cx);
        cx.notify();
    }
}

impl Render for Shell {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match self.detached {
            Some(_) => div().size_full().flex().items_center().justify_center().text_color(rgb(0x71717a)).child("Detached. ⌘D docks it back.").into_any_element(),
            None => self.view.clone().into_any_element(),
        };
        div().size_full().pt(px(28.)).bg(rgb(0x0f1012)).on_action(cx.listener(Self::toggle_detach)).child(body)
    }
}

fn main() {
    gpui_kit::application().run(|cx| {
        gpui_kit::init(cx);
        cx.bind_keys([KeyBinding::new("cmd-d", ToggleDetach, None)]);

        let pty = tty::new(
            &Options { working_directory: std::env::var_os("HOME").map(Into::into), ..Default::default() },
            WindowSize { num_lines: 24, num_cols: 80, cell_width: 8, cell_height: 16 },
            0,
        )
        .expect("spawn shell");
        let mut reader = pty.file().try_clone().expect("pty fd");
        let pty = Arc::new(Mutex::new(pty));

        // The master fd is non-blocking: poll it on a thread, hand chunks over.
        let (tx, rx) = async_channel_like::channel();
        std::thread::spawn(move || {
            let mut buf = [0u8; 8192];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => tx.send(buf[..n].to_vec()),
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(8)),
                    Err(_) => break,
                }
            }
            tx.close();
        });

        let bounds = Bounds::centered(None, size(px(800.), px(500.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions { title: Some("local shell".into()), ..Default::default() }),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| {
            let terminal = cx.new(|_| Terminal::new(80, 24, 10_000));
            let view = cx.new(|cx| TerminalView::new(terminal.clone(), TerminalTheme::default(), cx));
            window.focus(&view.focus_handle(cx), cx);
            cx.new(|cx| {
                let pty_in = pty.clone();
                let events = cx.subscribe(&terminal, move |_, _, ev: &TerminalEvent, _| {
                    let mut pty = pty_in.lock().unwrap();
                    match ev {
                        TerminalEvent::Input(s) => {
                            let _ = pty.file().write_all(s.as_bytes());
                        }
                        TerminalEvent::Resize { cols, rows } => {
                            pty.on_resize(WindowSize { num_lines: *rows, num_cols: *cols, cell_width: 8, cell_height: 16 })
                        }
                        _ => {}
                    }
                });
                let pump = cx.spawn(async move |_, cx| {
                    while let Some(chunk) = rx.recv().await {
                        let _ = cx.update(|cx| terminal.update(cx, |t, cx| t.feed(&chunk, cx)));
                    }
                    let _ = cx.update(|cx| terminal.update(cx, |t, cx| t.set_exited(0, cx)));
                });
                pump.detach();
                Shell { view, detached: None, _subs: vec![events] }
            })
        })
        .expect("open window");
        cx.activate(true);
    });
}

/// A minimal unbounded channel whose receiver can be awaited on GPUI's
/// executor, to keep the example free of extra dependencies.
mod async_channel_like {
    use std::collections::VecDeque;
    use std::future::poll_fn;
    use std::sync::{Arc, Mutex};
    use std::task::{Poll, Waker};

    #[derive(Default)]
    struct State {
        queue: VecDeque<Vec<u8>>,
        closed: bool,
        waker: Option<Waker>,
    }

    pub struct Tx(Arc<Mutex<State>>);
    pub struct Rx(Arc<Mutex<State>>);

    pub fn channel() -> (Tx, Rx) {
        let s = Arc::new(Mutex::new(State::default()));
        (Tx(s.clone()), Rx(s))
    }

    impl Tx {
        pub fn send(&self, v: Vec<u8>) {
            let mut s = self.0.lock().unwrap();
            s.queue.push_back(v);
            if let Some(w) = s.waker.take() {
                w.wake();
            }
        }
        pub fn close(&self) {
            let mut s = self.0.lock().unwrap();
            s.closed = true;
            if let Some(w) = s.waker.take() {
                w.wake();
            }
        }
    }

    impl Rx {
        pub async fn recv(&self) -> Option<Vec<u8>> {
            poll_fn(|cx| {
                let mut s = self.0.lock().unwrap();
                if let Some(v) = s.queue.pop_front() {
                    return Poll::Ready(Some(v));
                }
                if s.closed {
                    return Poll::Ready(None);
                }
                s.waker = Some(cx.waker().clone());
                Poll::Pending
            })
            .await
        }
    }
}
