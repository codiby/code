//! Key presses and pastes → the bytes xterm sends.

/// The bytes xterm sends for a key press. `key` / `key_char` are GPUI's
/// `Keystroke` fields; `None` means the terminal does not handle it (⌘
/// shortcuts stay with the app).
pub fn encode_key(
    key: &str,
    key_char: Option<&str>,
    ctrl: bool,
    alt: bool,
    shift: bool,
    cmd: bool,
    app_cursor: bool,
) -> Option<String> {
    if cmd {
        return None;
    }
    let m = 1 + shift as u8 + 2 * alt as u8 + 4 * ctrl as u8;
    let esc = |s: &str| format!("\x1b{s}");
    // CSI with a modifier parameter when any modifier is held.
    let cursor_key = |c: char| {
        if m > 1 {
            format!("\x1b[1;{m}{c}")
        } else if app_cursor {
            format!("\x1bO{c}")
        } else {
            format!("\x1b[{c}")
        }
    };
    let tilde = |n: u8| if m > 1 { format!("\x1b[{n};{m}~") } else { format!("\x1b[{n}~") };
    let s = match key {
        "enter" => if alt { esc("\r") } else { "\r".into() },
        "backspace" => match (ctrl, alt) {
            (true, _) => "\x08".into(),
            (_, true) => esc("\x7f"),
            _ => "\x7f".into(),
        },
        "tab" => if shift { "\x1b[Z".into() } else { "\t".into() },
        "escape" => "\x1b".into(),
        "up" => cursor_key('A'),
        "down" => cursor_key('B'),
        "right" => cursor_key('C'),
        "left" => cursor_key('D'),
        "home" => cursor_key('H'),
        "end" => cursor_key('F'),
        "insert" => tilde(2),
        "delete" => tilde(3),
        "pageup" => tilde(5),
        "pagedown" => tilde(6),
        "f1" => if m > 1 { format!("\x1b[1;{m}P") } else { "\x1bOP".into() },
        "f2" => if m > 1 { format!("\x1b[1;{m}Q") } else { "\x1bOQ".into() },
        "f3" => if m > 1 { format!("\x1b[1;{m}R") } else { "\x1bOR".into() },
        "f4" => if m > 1 { format!("\x1b[1;{m}S") } else { "\x1bOS".into() },
        "f5" => tilde(15),
        "f6" => tilde(17),
        "f7" => tilde(18),
        "f8" => tilde(19),
        "f9" => tilde(20),
        "f10" => tilde(21),
        "f11" => tilde(23),
        "f12" => tilde(24),
        "space" if ctrl => "\0".into(),
        "space" => if alt { esc(" ") } else { " ".into() },
        k if ctrl => {
            let c = k.chars().next().filter(|_| k.chars().count() == 1)?;
            let b = match c.to_ascii_lowercase() {
                c @ 'a'..='z' => c as u8 - b'a' + 1,
                '@' | '2' => 0,
                '[' | '3' => 0x1b,
                '\\' | '4' => 0x1c,
                ']' | '5' => 0x1d,
                '^' | '6' => 0x1e,
                '_' | '-' | '7' => 0x1f,
                '/' => 0x1f,
                '8' | '?' => 0x7f,
                _ => return None,
            };
            let s = (b as char).to_string();
            if alt { esc(&s) } else { s }
        }
        // Option composes a character on macOS (xterm.js's default, no meta).
        _ => match key_char {
            Some(c) if !c.is_empty() => c.to_owned(),
            _ if alt && key.chars().count() == 1 => esc(key),
            _ => return None,
        },
    };
    Some(s)
}

/// Wraps pasted text in bracketed-paste markers when the program asked for them.
pub fn paste(text: &str, bracketed: bool) -> String {
    let text = text.replace("\r\n", "\r").replace('\n', "\r");
    if bracketed { format!("\x1b[200~{text}\x1b[201~") } else { text }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys() {
        let k = |key: &str, ch: Option<&str>, ctrl, alt, shift| encode_key(key, ch, ctrl, alt, shift, false, false);
        assert_eq!(k("enter", None, false, false, false).as_deref(), Some("\r"));
        assert_eq!(k("backspace", None, false, false, false).as_deref(), Some("\x7f"));
        assert_eq!(k("tab", None, false, false, false).as_deref(), Some("\t"));
        assert_eq!(k("tab", None, false, false, true).as_deref(), Some("\x1b[Z"));
        assert_eq!(k("c", Some("c"), true, false, false).as_deref(), Some("\x03"));
        assert_eq!(k("d", Some("d"), true, false, false).as_deref(), Some("\x04"));
        assert_eq!(k("up", None, false, false, false).as_deref(), Some("\x1b[A"));
        assert_eq!(k("left", None, true, false, false).as_deref(), Some("\x1b[1;5D"));
        assert_eq!(k("a", Some("A"), false, false, true).as_deref(), Some("A"));
        assert_eq!(k("delete", None, false, false, false).as_deref(), Some("\x1b[3~"));
        assert_eq!(encode_key("up", None, false, false, false, false, true).as_deref(), Some("\x1bOA"));
        assert_eq!(encode_key("v", Some("v"), false, false, false, true, false), None);
        assert_eq!(paste("a\nb", true), "\x1b[200~a\rb\x1b[201~");
    }
}
