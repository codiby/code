//! Colours and type the host hands in. Nothing here is tied to an app's
//! design tokens: the host builds a [`TerminalTheme`] from its own.

use gpui_kit::{FontWeight, Hsla, SharedString, rgb, rgba};

/// The 16 ANSI colours plus the defaults a program falls back to. Values are
/// `0xRRGGBB`. Indexed colours 16–255 follow xterm's cube and grey ramp.
#[derive(Clone, Debug, PartialEq)]
pub struct Palette {
    pub background: u32,
    pub foreground: u32,
    pub cursor: u32,
    /// Normal 0–7, then bright 8–15.
    pub ansi: [u32; 16],
}

impl Default for Palette {
    fn default() -> Self {
        Self {
            background: 0x0f1012,
            foreground: 0xd4d4d4,
            cursor: 0xd4d4d4,
            ansi: [
                0x1e1e1e, 0xf87171, 0x4ade80, 0xfbbf24, 0x60a5fa, 0xc084fc, 0x22d3ee, 0xd4d4d4, //
                0x71717a, 0xfca5a5, 0x86efac, 0xfde68a, 0x93c5fd, 0xd8b4fe, 0x67e8f9, 0xf4f4f5,
            ],
        }
    }
}

impl Palette {
    /// xterm's 256-colour table: the 16 themed colours, the 6×6×6 cube, 24 greys.
    pub fn indexed(&self, i: u8) -> u32 {
        match i {
            0..=15 => self.ansi[i as usize],
            16..=231 => {
                let i = i - 16;
                let level = |v: u8| if v == 0 { 0 } else { 55 + v as u32 * 40 };
                level(i / 36) << 16 | level((i / 6) % 6) << 8 | level(i % 6)
            }
            _ => {
                let v = 8 + (i as u32 - 232) * 10;
                v << 16 | v << 8 | v
            }
        }
    }
}

/// Colours of the pieces around the grid: the find bar and the detached
/// window's header.
#[derive(Clone, Debug)]
pub struct Chrome {
    pub surface: Hsla,
    pub border: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub hover: Hsla,
    pub accent: Hsla,
    /// Top border of a focused terminal.
    pub focus_ring: Hsla,
    pub danger: Hsla,
    pub font_family: SharedString,
}

#[derive(Clone, Debug)]
pub struct TerminalTheme {
    pub palette: Palette,
    pub selection: Hsla,
    pub find_match: Hsla,
    pub find_current: Hsla,
    pub font_family: SharedString,
    pub font_size: f32,
    pub line_height: f32,
    /// Inset between the view's edge and the grid.
    pub padding: f32,
    pub bold_weight: FontWeight,
    pub chrome: Chrome,
}

impl Default for TerminalTheme {
    fn default() -> Self {
        Self {
            palette: Palette::default(),
            selection: rgba(0x60a5fa59).into(),
            find_match: rgba(0xfbbf2440).into(),
            find_current: rgba(0xf97316b3).into(),
            font_family: "Menlo".into(),
            font_size: 12.,
            line_height: 14.4,
            padding: 8.,
            bold_weight: FontWeight::BOLD,
            chrome: Chrome {
                surface: rgb(0x17181b).into(),
                border: rgb(0x2a2b30).into(),
                text: rgb(0xe4e4e7).into(),
                muted: rgb(0x71717a).into(),
                hover: rgb(0x25262d).into(),
                accent: rgb(0x8b5cf6).into(),
                focus_ring: rgba(0x60a5fa99).into(),
                danger: rgb(0xf87171).into(),
                font_family: ".SystemUIFont".into(),
            },
        }
    }
}

pub fn hsla(c: u32) -> Hsla {
    Hsla::from(rgb(c))
}
