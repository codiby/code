#![allow(dead_code)] // tokens are ported ahead of the views that use them
//! Design tokens measured from the React UI (`packages/ui/src/styles/global.css`
//! plus Tailwind's zinc ramp as it computes in the running app). Keep names in
//! step with the CSS so a value can be traced back to its source.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use gpui_kit::Rgba;

static LIGHT: AtomicBool = AtomicBool::new(false);
/// Active Space accent RGB (`0` = neutral / All Spaces, uses default rose bubble).
static SPACE_ACCENT: AtomicU32 = AtomicU32::new(0);

/// Switches every token to its `html.light` value (global.css). The caller
/// redraws the window and updates gpui-component's own theme mode.
pub fn set_light(on: bool) { LIGHT.store(on, Ordering::Relaxed) }
pub fn is_light() -> bool { LIGHT.load(Ordering::Relaxed) }
pub fn set_space_accent(hex: Option<u32>) { SPACE_ACCENT.store(hex.unwrap_or(0), Ordering::Relaxed) }

fn pick(dark: u32, light: u32) -> Rgba { gpui_kit::rgb(if is_light() { light } else { dark }) }
fn pick_a(dark: u32, light: u32) -> Rgba { gpui_kit::rgba(if is_light() { light } else { dark }) }

/// `rgb()` for colours written inline in views. In light mode the dark-canvas
/// greys are remapped exactly as global.css remaps the `bg-[#…]` / `text-[#…]`
/// utilities; everything else passes through.
pub fn rgb(hex: u32) -> Rgba { gpui_kit::rgb(remap(hex)) }

/// `rgba()` counterpart: the colour part is remapped, the alpha kept.
pub fn rgba(hex: u32) -> Rgba { gpui_kit::rgba((remap(hex >> 8) << 8) | (hex & 0xff)) }

fn remap(hex: u32) -> u32 {
    if !is_light() {
        return hex;
    }
    match hex {
        // Recessed toolbars and wells: chrome tone.
        0x0d0e12 | 0x0e0f12 | 0x101116 => 0xe9e8ee,
        // Side panels and cards: a step off the content white.
        0x131418 | 0x141414 | 0x141519 | 0x191a1f | 0x1a1a1a | 0x1c1c1e | 0x1c1d22 | 0x1c1d23 | 0x1e1f24 | 0x1f1f1f
        | 0x1f2025 | 0x202023 | 0x22232a | 0x24252b | 0x26272d => 0xf7f6fa,
        0x2a2a2a => 0xe4e2ec,
        0x0f172a => 0xeef2f8,
        // Light-grey text authored for a dark canvas → the dark text tiers.
        0xe6e7ea | 0xeef0f2 => 0x1d1c24,
        0xc4c6cc => 0x3f3e49,
        0x9aa0a8 => 0x5f5e6a,
        0x8a8c93 | 0x6b6e76 => 0x7a7986,
        // Accent ramp shift (300 → 700) for violet text.
        0xc4b4ff => 0x6d28d9,
        0xa684ff => 0x7c3aed,
        other => other,
    }
}

/// Chrome under the status bar: `#131418` on dark, the base tone on light.
pub fn statusbar_bg() -> Rgba { pick(0x131418, 0xe9e8ee) }


// ── Panel cards (the card layout of the session view) ─────────────────────
// Dark values from the card mockup; light values sit on the existing light ramp.

/// Panel cards (terminal, browser, side drawer).
pub fn card_bg() -> Rgba { pick(0x0b0b0d, 0xfbfbfd) }
/// The chat card.
pub fn chat_card_bg() -> Rgba { pick(0x121214, 0xffffff) }
pub fn card_border() -> Rgba { pick(0x232327, 0xdddbe5) }
pub fn card_surface() -> Rgba { pick(0x17171a, 0xf0eff5) }
pub fn card_surface_2() -> Rgba { pick(0x1d1d21, 0xe4e2ec) }
pub fn card_line() -> Rgba { pick(0x26262b, 0xe6e4ed) }
pub fn card_line_2() -> Rgba { pick(0x323238, 0xd4d2dd) }
pub fn ink() -> Rgba { pick(0xe9e7e4, 0x1d1c24) }
pub fn ink_2() -> Rgba { pick(0xb5b2ad, 0x3f3e49) }
pub fn ink_muted() -> Rgba { pick(0x77746f, 0x7a7986) }
pub fn amber() -> Rgba { pick(0xf0a33a, 0xc27a12) }
pub fn amber_hi() -> Rgba { pick(0xffbf5e, 0xa86508) }
/// Active button fill: dark brown under the amber text.
pub fn amber_fill() -> Rgba { pick(0x2a1f12, 0xfdf3e3) }
pub fn amber_edge() -> Rgba { pick(0x5a3f1c, 0xecd3a8) }
pub fn card_violet() -> Rgba { pick(0x8b6cf6, 0x6d4fe0) }
pub fn card_green() -> Rgba { pick(0x3fd68f, 0x1f9d6b) }
pub fn card_red() -> Rgba { pick(0xff6b6b, 0xc9483b) }
pub fn card_blue() -> Rgba { pick(0x6aa8ff, 0x2563eb) }

pub const FONT_SANS: &str = "Geist";
pub const FONT_MONO: &str = "Geist Mono";

// --color-* tokens from `@theme` in global.css.
pub fn base() -> Rgba { pick(0x0f1012, 0xe9e8ee) }
pub fn surface() -> Rgba { pick(0x17181b, 0xfbfbfd) }
pub fn surface_light() -> Rgba { pick(0x1c1d21, 0xf0eff5) }
pub fn surface_lighter() -> Rgba { pick(0x25262d, 0xe4e2ec) }
pub fn border() -> Rgba { pick(0x2a2b30, 0xdddbe5) }
pub fn border_light() -> Rgba { pick(0x3a3b40, 0xe6e4ed) }

// Tailwind v4 zinc ramp (oklch values resolved to sRGB).
pub fn zinc_100() -> Rgba { pick(0xf4f4f5, 0x1d1c24) }
pub fn zinc_200() -> Rgba { pick(0xe4e4e7, 0x2f2e38) }
pub fn zinc_300() -> Rgba { pick(0xd4d4d8, 0x3f3e49) }
pub fn zinc_400() -> Rgba { pick(0xa1a1aa, 0x4a4955) }
pub fn zinc_500() -> Rgba { pick(0x71717a, 0x5f5e6a) }
pub fn zinc_600() -> Rgba { pick(0x52525b, 0x7a7986) }
pub fn zinc_700() -> Rgba { pick(0x3f3f46, 0xcfcdd8) }

pub fn blue_400() -> Rgba { pick(0x60a5fa, 0x2563eb) }
pub fn rose_300() -> Rgba { pick(0xffa1ad, 0xbe123c) }
pub fn red_500_10() -> Rgba { rgba(0xfb2c3619) }
pub fn amber_300() -> Rgba { pick(0xffd230, 0xb45309) }
pub fn amber_300_10() -> Rgba { pick_a(0xffd2301a, 0xb453091a) }
pub fn violet_badge() -> Rgba { rgb(0x7c5cff) }

// Status dots (`--dot-*`).
pub fn dot_run() -> Rgba { rgb(0x3ccf8e) }
pub fn dot_wait() -> Rgba { rgb(0xe3a33b) }
pub fn dot_err() -> Rgba { rgb(0xef6b5e) }
pub fn dot_idle() -> Rgba { pick(0x45464e, 0xc4c3cc) }

/// User bubble: tinted by the active Space's accent when focused, else rose.
pub fn user_bubble() -> Rgba {
    let hex = SPACE_ACCENT.load(Ordering::Relaxed);
    if hex != 0 {
        alpha(gpui_kit::rgb(hex), if is_light() { 0.14 } else { 0.17 })
    } else {
        pick_a(0xfb718526, 0xe11d4826)
    }
}
pub fn user_bubble_border() -> Rgba {
    let hex = SPACE_ACCENT.load(Ordering::Relaxed);
    if hex != 0 {
        alpha(gpui_kit::rgb(hex), if is_light() { 0.30 } else { 0.34 })
    } else {
        pick_a(0xfb718540, 0xe11d4838)
    }
}
/// Composer glass frame: `bg-[rgba(28,28,33,0.6)]`.
pub fn composer_frame() -> Rgba { pick_a(0x1c1c2199, 0xffffffff) }

/// Explorer tree tints, taken verbatim from the computed styles.
pub fn explorer_folder() -> Rgba { pick(0xcdb98a, 0xa07c2c) }
pub fn explorer_file() -> Rgba { pick(0xc4c6cc, 0x3f3e49) }
pub fn explorer_header() -> Rgba { pick(0x9aa0a8, 0x5f5e6a) }
pub fn explorer_tab_active_bg() -> Rgba { pick(0x1f2025, 0xe4e2ec) }
pub fn explorer_tab_active_fg() -> Rgba { pick(0xe6e7ea, 0x1d1c24) }
pub fn explorer_accent() -> Rgba { pick(0x5aa6f0, 0x2563eb) }

// Board / Automations / Agent views: Tailwind v4 accents (oklch → sRGB) the
// React views use, named after their utility classes.
pub fn indigo_300() -> Rgba { pick(0xa3b3ff, 0x4338ca) }
pub fn indigo_400() -> Rgba { pick(0x7c86ff, 0x4f46e5) }
pub fn indigo_500() -> Rgba { rgb(0x615fff) }
pub fn emerald_400() -> Rgba { pick(0x00d492, 0x059669) }
pub fn emerald_500() -> Rgba { rgb(0x00bc7d) }
pub fn amber_400() -> Rgba { pick(0xffb900, 0xd97706) }
pub fn amber_500() -> Rgba { rgb(0xfe9a00) }
pub fn sky_300() -> Rgba { pick(0x74d4ff, 0x0369a1) }
pub fn sky_400() -> Rgba { pick(0x00bcff, 0x0284c7) }
pub fn sky_500() -> Rgba { rgb(0x00a6f4) }
pub fn green_300() -> Rgba { pick(0x7bf1a8, 0x15803d) }
pub fn green_400() -> Rgba { pick(0x05df72, 0x16a34a) }
pub fn green_500() -> Rgba { rgb(0x00c950) }
pub fn red_300() -> Rgba { pick(0xffa2a2, 0xb91c1c) }
pub fn red_400() -> Rgba { pick(0xff6467, 0xdc2626) }
pub fn red_500() -> Rgba { rgb(0xfb2c36) }
pub fn blue_400_v4() -> Rgba { pick(0x51a2ff, 0x2563eb) }
pub fn zinc_500_v4() -> Rgba { pick(0x71717b, 0x5f5e6a) }
/// `bg-black/50`, the drawer scrim.
pub fn scrim() -> Rgba { rgba(0x00000080) }

/// `<colour>/<n>`: the same colour at `a` opacity.
pub fn alpha(c: Rgba, a: f32) -> Rgba { Rgba { a, ..c } }

// Inbox (`.inbox` custom properties in global.css).
pub fn ib_k_session() -> Rgba { pick(0x8b7cf6, 0x5b4bd6) }
pub fn ib_k_slack() -> Rgba { pick(0xe0457b, 0xc0265f) }
pub fn ib_k_pr() -> Rgba { pick(0x3fb950, 0x1a7f37) }
pub fn ib_warn() -> Rgba { pick(0xe3a33b, 0xc27a12) }
pub fn ib_err() -> Rgba { pick(0xef6b5e, 0xc9483b) }
pub fn ib_ok() -> Rgba { pick(0x3ccf8e, 0x1f9d6b) }
pub fn ib_mute() -> Rgba { zinc_600() }

// Overview (`.overview` custom properties in global.css).
pub fn ov_faint() -> Rgba { pick(0x5c5c66, 0xa3a2ae) }
pub fn ov_grp() -> Rgba { pick(0x141517, 0xf7f6fa) }
pub fn ov_c1() -> Rgba { pick(0xa9a9b4, 0x1d1c24) }
pub fn ov_c2() -> Rgba { pick(0x5d5d68, 0x8d8a9c) }
pub fn ov_c3() -> Rgba { pick(0x34353c, 0xcfcdd8) }
pub fn ov_t1() -> Rgba { pick(0x8b7cf6, 0x5b4bd6) }
pub fn ov_t2() -> Rgba { pick(0x5f53b8, 0x9b90e6) }
pub fn ov_t3() -> Rgba { pick(0x3a3470, 0xd6d1f5) }
pub fn ov_grid() -> Rgba { pick(0x202126, 0xeeedf2) }
pub fn ov_warn_bg() -> Rgba { pick(0x2a2112, 0xfdf6ea) }
pub fn ov_warn_bd() -> Rgba { pick(0x4d3a17, 0xecd3a8) }
