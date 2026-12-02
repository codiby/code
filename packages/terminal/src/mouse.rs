//! Mouse reporting: what xterm sends a program that turned it on with
//! DECSET 1000 (clicks), 1002 (drags), 1003 (all motion), in the default
//! encoding or SGR (1006) / UTF-8 (1005).

use alacritty_terminal::term::TermMode;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Middle,
    Right,
    WheelUp,
    WheelDown,
    /// Motion with no button held (1003 only).
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Press,
    Release,
    Motion,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub shift: bool,
    pub alt: bool,
    pub ctrl: bool,
}

/// Whether the program wants mouse events at all.
pub fn reporting(mode: TermMode) -> bool {
    mode.intersects(TermMode::MOUSE_MODE)
}

/// The report for one event at 0-based `col` / `row`, or `None` when the
/// current mode doesn't ask for it (or the default encoding can't express
/// the position).
pub fn encode(mode: TermMode, button: Button, action: Action, col: usize, row: usize, mods: Mods) -> Option<String> {
    if !reporting(mode) {
        return None;
    }
    match action {
        Action::Motion => {
            let wanted = mode.contains(TermMode::MOUSE_MOTION)
                || (mode.contains(TermMode::MOUSE_DRAG) && button != Button::None);
            if !wanted {
                return None;
            }
        }
        // Wheel "buttons" only press.
        Action::Release if matches!(button, Button::WheelUp | Button::WheelDown) => return None,
        _ => {}
    }
    let sgr = mode.contains(TermMode::SGR_MOUSE);
    let mut code: u32 = match button {
        Button::Left => 0,
        Button::Middle => 1,
        Button::Right => 2,
        Button::None => 3,
        Button::WheelUp => 64,
        Button::WheelDown => 65,
    };
    // The legacy encodings can't say which button went up.
    if action == Action::Release && !sgr {
        code = 3;
    }
    if action == Action::Motion {
        code += 32;
    }
    code += 4 * mods.shift as u32 + 8 * mods.alt as u32 + 16 * mods.ctrl as u32;
    let (x, y) = (col as u32 + 1, row as u32 + 1);
    if sgr {
        let end = if action == Action::Release { 'm' } else { 'M' };
        return Some(format!("\x1b[<{code};{x};{y}{end}"));
    }
    let utf8 = mode.contains(TermMode::UTF8_MOUSE);
    let mut out = String::from("\x1b[M");
    for v in [code + 32, x + 32, y + 32] {
        if utf8 {
            out.push(char::from_u32(v).filter(|_| v < 2048)?);
        } else {
            // One byte each. The PTY is fed text, so a byte past 127 would
            // arrive UTF-8 encoded: positions past 95 can't be sent this way.
            if v > 127 {
                return None;
            }
            out.push(char::from_u32(v)?);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLICK: TermMode = TermMode::MOUSE_REPORT_CLICK;

    #[test]
    fn off_unless_enabled() {
        assert_eq!(encode(TermMode::empty(), Button::Left, Action::Press, 0, 0, Mods::default()), None);
        assert!(!reporting(TermMode::SGR_MOUSE));
    }

    #[test]
    fn sgr_press_release_and_drag() {
        let m = TermMode::MOUSE_DRAG | TermMode::SGR_MOUSE;
        let none = Mods::default();
        assert_eq!(encode(m, Button::Left, Action::Press, 4, 9, none).as_deref(), Some("\x1b[<0;5;10M"));
        assert_eq!(encode(m, Button::Left, Action::Release, 4, 9, none).as_deref(), Some("\x1b[<0;5;10m"));
        assert_eq!(encode(m, Button::Left, Action::Motion, 5, 9, none).as_deref(), Some("\x1b[<32;6;10M"));
        assert_eq!(encode(m, Button::None, Action::Motion, 5, 9, none), None, "1002 reports drags only");
        assert_eq!(encode(m, Button::Right, Action::Press, 0, 0, Mods { ctrl: true, ..none }).as_deref(), Some("\x1b[<18;1;1M"));
        assert_eq!(encode(m, Button::WheelDown, Action::Press, 1, 1, none).as_deref(), Some("\x1b[<65;2;2M"));
        assert_eq!(encode(m, Button::WheelDown, Action::Release, 1, 1, none), None);
    }

    #[test]
    fn click_mode_ignores_motion() {
        assert_eq!(encode(CLICK | TermMode::SGR_MOUSE, Button::Left, Action::Motion, 1, 1, Mods::default()), None);
    }

    #[test]
    fn any_motion_mode() {
        let m = TermMode::MOUSE_MOTION | TermMode::SGR_MOUSE;
        assert_eq!(encode(m, Button::None, Action::Motion, 2, 3, Mods::default()).as_deref(), Some("\x1b[<35;3;4M"));
    }

    #[test]
    fn default_encoding() {
        let none = Mods::default();
        assert_eq!(encode(CLICK, Button::Left, Action::Press, 0, 0, none).as_deref(), Some("\x1b[M !!"));
        // Release is button 3 in the legacy encoding.
        assert_eq!(encode(CLICK, Button::Left, Action::Release, 9, 4, none).as_deref(), Some("\x1b[M#*%"));
        assert_eq!(encode(CLICK, Button::Left, Action::Press, 100, 0, none), None, "past what a byte can carry");
    }

    #[test]
    fn utf8_encoding_reaches_far_columns() {
        let m = CLICK | TermMode::UTF8_MOUSE;
        let s = encode(m, Button::Left, Action::Press, 299, 0, Mods::default()).unwrap();
        assert_eq!(s.chars().nth(4), char::from_u32(300 + 32));
    }
}
