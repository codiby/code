//! A terminal for GPUI apps: VT emulation (on `alacritty_terminal`),
//! scrollback, selection and copy, find, mouse reporting, and a view that can
//! move between windows.
//!
//! The crate knows nothing about where the bytes come from. The host:
//!
//! 1. creates a [`Terminal`] entity and subscribes to its [`TerminalEvent`]s
//!    (`Input` goes to the PTY, `Resize` to its window size);
//! 2. calls [`Terminal::feed`] with the PTY's output;
//! 3. shows it in a [`TerminalView`], or in a window of its own with
//!    [`TerminalWindow::open`].
//!
//! Only one view decides the grid size at a time (the "owner", see
//! [`TerminalView::claim`]), so a terminal shown in a pane and a detached
//! window never fight over the PTY size.
//!
//! `examples/local_shell.rs` drives it with a local shell.

pub mod emu;
pub mod keys;
pub mod links;
mod model;
pub mod mouse;
pub mod theme;
mod view;
mod window;

pub use emu::{Emu, Run};
pub use model::{FIND_LIMIT, RESIZE_DEBOUNCE, Terminal, TerminalEvent};
pub use theme::{Chrome, Palette, TerminalTheme};
pub use view::{TerminalView, cell_width, grid_size, text_run};
pub use window::{TerminalWindow, TerminalWindowEvent, WindowSpec};
