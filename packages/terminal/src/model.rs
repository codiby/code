//! [`Terminal`]: one emulator with its scrollback, selection and search, as
//! a GPUI entity. Any number of [`TerminalView`](crate::TerminalView)s can
//! show it (in different windows), but only the view that owns it decides
//! its grid size. The host feeds it bytes and listens for [`TerminalEvent`]s.

use std::time::Duration;

use gpui_kit::{Context, EntityId, EventEmitter, Task};

use crate::emu::{Emu, GridRange, Output};

/// What the terminal asks of whatever drives it (a local PTY, SSH, a server).
#[derive(Clone, Debug, PartialEq)]
pub enum TerminalEvent {
    /// Bytes for the PTY: keys, pastes, mouse reports, emulator replies.
    Input(String),
    /// The grid changed size (or a size is wanted after
    /// [`Terminal::invalidate_size`]). The first one is the initial size and
    /// comes at once; later ones wait until the size has held still for
    /// [`RESIZE_DEBOUNCE`], so a drag ends in one resize of the PTY.
    Resize { cols: u16, rows: u16 },
    /// The program set (or reset) the window title.
    Title(Option<String>),
    Bell,
}

/// How long the grid must keep a new size before the PTY is told. The grid
/// itself rewraps at once; only the program's SIGWINCH waits, so a shell
/// redraws its prompt once, at the size it ends up with, instead of once per
/// frame of a drag against a grid that has already moved on.
pub const RESIZE_DEBOUNCE: Duration = Duration::from_millis(80);

/// What to do with the size the owning view measured.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Report {
    /// First size (or the first after `invalidate_size`): send it now.
    Now,
    /// A new size to send once it holds still: (re)start the timer.
    Later,
    /// Same as the size waiting, or as the one the PTY has: leave things be.
    Keep,
    /// Back to the size the PTY already has: drop what was waiting.
    Cancel,
}

/// The size the PTY was last told and the one waiting to be.
#[derive(Default)]
pub(crate) struct Reporter {
    reported: Option<(u16, u16)>,
    pending: Option<(u16, u16)>,
}

impl Reporter {
    pub fn want(&mut self, size: (u16, u16)) -> Report {
        match self.reported {
            None => {
                self.reported = Some(size);
                self.pending = None;
                Report::Now
            }
            Some(r) if r == size => {
                if self.pending.take().is_some() { Report::Cancel } else { Report::Keep }
            }
            _ if self.pending == Some(size) => Report::Keep,
            _ => {
                self.pending = Some(size);
                Report::Later
            }
        }
    }

    /// The timer fired: the waiting size, if it still needs sending.
    pub fn flush(&mut self) -> Option<(u16, u16)> {
        let size = self.pending.take()?;
        (self.reported != Some(size)).then(|| {
            self.reported = Some(size);
            size
        })
    }

    pub fn invalidate(&mut self) {
        *self = Self::default();
    }
}

/// Cap on highlighted matches; past it the count reads "1000+".
pub const FIND_LIMIT: usize = 1000;

#[derive(Default)]
pub(crate) struct Find {
    pub query: String,
    pub matches: Vec<GridRange>,
    pub current: Option<usize>,
    /// `Terminal::generation` the matches were computed at.
    pub computed_at: u64,
}

pub struct Terminal {
    pub(crate) emu: Emu,
    exit_code: Option<i32>,
    owner: Option<EntityId>,
    reporter: Reporter,
    /// Sends the waiting size once it holds still.
    resize_timer: Option<Task<()>>,
    title: Option<String>,
    pub(crate) find: Find,
    /// Bumped on every content change, so searches know when to rerun.
    generation: u64,
}

impl EventEmitter<TerminalEvent> for Terminal {}

impl Terminal {
    pub fn new(cols: u16, rows: u16, scrollback: usize) -> Self {
        Self {
            emu: Emu::new(cols, rows, scrollback),
            exit_code: None,
            owner: None,
            reporter: Reporter::default(),
            resize_timer: None,
            title: None,
            find: Find::default(),
            generation: 0,
        }
    }

    /// Output from the PTY.
    pub fn feed(&mut self, bytes: &[u8], cx: &mut Context<Self>) {
        for out in self.emu.feed(bytes) {
            match out {
                Output::Reply(s) => {
                    if self.exit_code.is_none() {
                        cx.emit(TerminalEvent::Input(s));
                    }
                }
                Output::Title(t) => {
                    self.title = t.clone();
                    cx.emit(TerminalEvent::Title(t));
                }
                Output::Bell => cx.emit(TerminalEvent::Bell),
            }
        }
        self.generation += 1;
        cx.notify();
    }

    /// Clears screen and scrollback (e.g. before the far end replays them).
    pub fn reset(&mut self, cx: &mut Context<Self>) {
        self.emu.reset();
        self.generation += 1;
        cx.notify();
    }

    /// The process ended: input stops and the view dims.
    pub fn set_exited(&mut self, code: i32, cx: &mut Context<Self>) {
        self.exit_code.get_or_insert(code);
        cx.notify();
    }

    pub fn exit_code(&self) -> Option<i32> {
        self.exit_code
    }

    pub fn title(&self) -> Option<&str> {
        self.title.as_deref()
    }

    pub fn size(&self) -> (u16, u16) {
        (self.emu.cols, self.emu.rows)
    }

    pub fn emu(&self) -> &Emu {
        &self.emu
    }

    pub fn emu_mut(&mut self) -> &mut Emu {
        &mut self.emu
    }

    /// Sends bytes to the PTY as typed input (jumps back to the live screen).
    pub fn input(&mut self, text: &str, cx: &mut Context<Self>) {
        if self.exit_code.is_some() || text.is_empty() {
            return;
        }
        self.emu.scroll_to_bottom();
        cx.emit(TerminalEvent::Input(text.to_owned()));
        cx.notify();
    }

    /// Sends bytes without touching the scroll position (mouse reports).
    pub(crate) fn report(&mut self, text: String, cx: &mut Context<Self>) {
        if self.exit_code.is_none() && !text.is_empty() {
            cx.emit(TerminalEvent::Input(text));
        }
    }

    // ── Resize ownership ───────────────────────────────────────────────────

    /// Makes `view` the one whose size the grid follows.
    pub fn claim(&mut self, view: EntityId, cx: &mut Context<Self>) {
        if self.owner != Some(view) {
            self.owner = Some(view);
            cx.notify();
        }
    }

    /// Drops ownership if `view` has it; the next view to paint takes over.
    pub fn release(&mut self, view: EntityId, cx: &mut Context<Self>) {
        if self.owner == Some(view) {
            self.owner = None;
            cx.notify();
        }
    }

    pub fn owner(&self) -> Option<EntityId> {
        self.owner
    }

    /// Fits the grid for `view`. Ignored unless `view` owns the terminal (an
    /// unowned terminal is claimed). The grid rewraps at once; `Resize` is
    /// emitted at once for the first size and after [`RESIZE_DEBOUNCE`] of
    /// stillness for later ones.
    pub fn fit(&mut self, view: EntityId, cols: u16, rows: u16, cx: &mut Context<Self>) -> bool {
        match self.owner {
            Some(o) if o != view => return false,
            None => self.owner = Some(view),
            _ => {}
        }
        if (cols, rows) != (self.emu.cols, self.emu.rows) {
            self.emu.resize(cols, rows);
            self.generation += 1;
        }
        if self.exit_code.is_some() {
            return true;
        }
        match self.reporter.want((cols, rows)) {
            Report::Now => {
                self.resize_timer = None;
                cx.emit(TerminalEvent::Resize { cols, rows });
            }
            Report::Later => {
                self.resize_timer = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(RESIZE_DEBOUNCE).await;
                    let _ = this.update(cx, |t, cx| {
                        t.resize_timer = None;
                        if let Some((cols, rows)) = t.reporter.flush() {
                            cx.emit(TerminalEvent::Resize { cols, rows });
                        }
                    });
                }));
            }
            Report::Cancel => self.resize_timer = None,
            Report::Keep => {}
        }
        true
    }

    /// Forgets the last reported size, so the owner's next paint emits
    /// `Resize` again, at once (e.g. to re-attach after a reconnect).
    pub fn invalidate_size(&mut self, cx: &mut Context<Self>) {
        self.reporter.invalidate();
        self.resize_timer = None;
        cx.notify();
    }

    // ── Find ───────────────────────────────────────────────────────────────

    pub fn find_query(&self) -> &str {
        &self.find.query
    }

    /// Searches for `query`, selecting the newest match and scrolling to it.
    pub fn set_find_query(&mut self, query: &str, cx: &mut Context<Self>) {
        self.find.query = query.to_owned();
        self.find.matches = self.emu.find_all(query, FIND_LIMIT);
        self.find.computed_at = self.generation;
        self.find.current = self.find.matches.len().checked_sub(1);
        self.reveal_current();
        cx.notify();
    }

    /// Reruns the search when the content changed since it last ran.
    pub(crate) fn refresh_find(&mut self) {
        if self.find.query.is_empty() || self.find.computed_at == self.generation {
            return;
        }
        self.find.matches = self.emu.find_all(&self.find.query, FIND_LIMIT);
        self.find.computed_at = self.generation;
        let n = self.find.matches.len();
        self.find.current = match self.find.current {
            Some(i) if n > 0 => Some(i.min(n - 1)),
            _ => n.checked_sub(1),
        };
    }

    /// Steps to the next match up (`older`) or down, wrapping.
    pub fn find_step(&mut self, older: bool, cx: &mut Context<Self>) {
        self.refresh_find();
        let n = self.find.matches.len();
        if n == 0 {
            return;
        }
        self.find.current = Some(match (self.find.current, older) {
            (Some(i), true) => (i + n - 1) % n,
            (Some(i), false) => (i + 1) % n,
            (None, true) => n - 1,
            (None, false) => 0,
        });
        self.reveal_current();
        cx.notify();
    }

    pub fn clear_find(&mut self, cx: &mut Context<Self>) {
        self.find = Find::default();
        cx.notify();
    }

    /// (1-based current match, total) for the find bar.
    pub fn find_status(&self) -> (Option<usize>, usize) {
        (self.find.current.map(|i| i + 1), self.find.matches.len())
    }

    fn reveal_current(&mut self) {
        if let Some(m) = self.find.current.and_then(|i| self.find.matches.get(i)) {
            let p = *m.start();
            self.emu.scroll_to(p);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_size_goes_at_once() {
        let mut r = Reporter::default();
        assert_eq!(r.want((80, 24)), Report::Now);
        assert_eq!(r.want((80, 24)), Report::Keep);
        assert_eq!(r.flush(), None);
    }

    #[test]
    fn a_drag_ends_in_one_resize_of_the_last_size() {
        let mut r = Reporter::default();
        r.want((80, 24));
        for cols in 81..=120 {
            assert_eq!(r.want((cols, 24)), Report::Later);
            // Repaints at the same size don't restart the wait.
            assert_eq!(r.want((cols, 24)), Report::Keep);
        }
        assert_eq!(r.flush(), Some((120, 24)));
        assert_eq!(r.flush(), None);
        assert_eq!(r.want((120, 24)), Report::Keep);
    }

    #[test]
    fn dragging_back_to_the_reported_size_sends_nothing() {
        let mut r = Reporter::default();
        r.want((80, 24));
        assert_eq!(r.want((60, 24)), Report::Later);
        assert_eq!(r.want((80, 24)), Report::Cancel);
        assert_eq!(r.flush(), None);
    }

    #[test]
    fn invalidate_sends_the_next_size_at_once() {
        let mut r = Reporter::default();
        r.want((80, 24));
        r.want((90, 24));
        r.invalidate();
        assert_eq!(r.want((90, 24)), Report::Now);
        assert_eq!(r.flush(), None);
    }
}
