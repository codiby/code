#![allow(dead_code)] // tokens are ported ahead of the views that use them
//! Design tokens measured from the React UI (`packages/ui/src/styles/global.css`
//! plus Tailwind's zinc ramp as it computes in the running app). Keep names in
//! step with the CSS so a value can be traced back to its source.

use gpui_kit::{Rgba, rgb, rgba};

pub const FONT_SANS: &str = "Geist";
pub const FONT_MONO: &str = "Geist Mono";

// --color-* tokens from `@theme` in global.css.
pub fn base() -> Rgba { rgb(0x0f1012) }
pub fn surface() -> Rgba { rgb(0x17181b) }
pub fn surface_light() -> Rgba { rgb(0x1c1d21) }
pub fn surface_lighter() -> Rgba { rgb(0x25262d) }
pub fn border() -> Rgba { rgb(0x2a2b30) }
pub fn border_light() -> Rgba { rgb(0x3a3b40) }

// Tailwind v4 zinc ramp (oklch values resolved to sRGB).
pub fn zinc_100() -> Rgba { rgb(0xf4f4f5) }
pub fn zinc_200() -> Rgba { rgb(0xe4e4e7) }
pub fn zinc_300() -> Rgba { rgb(0xd4d4d8) }
pub fn zinc_400() -> Rgba { rgb(0xa1a1aa) }
pub fn zinc_500() -> Rgba { rgb(0x71717a) }
pub fn zinc_600() -> Rgba { rgb(0x52525b) }
pub fn zinc_700() -> Rgba { rgb(0x3f3f46) }

pub fn blue_400() -> Rgba { rgb(0x60a5fa) }
pub fn rose_300() -> Rgba { rgb(0xffa1ad) }
pub fn red_500_10() -> Rgba { rgba(0xfb2c3619) }
pub fn amber_300() -> Rgba { rgb(0xffd230) }
pub fn amber_300_10() -> Rgba { rgba(0xffd2301a) }
pub fn violet_badge() -> Rgba { rgb(0x7c5cff) }

// Status dots (`--dot-*`).
pub fn dot_run() -> Rgba { rgb(0x3ccf8e) }
pub fn dot_wait() -> Rgba { rgb(0xe3a33b) }
pub fn dot_err() -> Rgba { rgb(0xef6b5e) }
pub fn dot_idle() -> Rgba { rgb(0x45464e) }

/// User bubble: `bg-rose-400/15`.
pub fn user_bubble() -> Rgba { rgba(0xfb718526) }
/// Composer glass frame: `bg-[rgba(28,28,33,0.6)]`.
pub fn composer_frame() -> Rgba { rgba(0x1c1c2199) }

/// Explorer tree tints, taken verbatim from the computed styles.
pub fn explorer_folder() -> Rgba { rgb(0xcdb98a) }
pub fn explorer_file() -> Rgba { rgb(0xc4c6cc) }
pub fn explorer_header() -> Rgba { rgb(0x9aa0a8) }
pub fn explorer_tab_active_bg() -> Rgba { rgb(0x1f2025) }
pub fn explorer_tab_active_fg() -> Rgba { rgb(0xe6e7ea) }
pub fn explorer_accent() -> Rgba { rgb(0x5aa6f0) }

// Board / Automations / Agent views: Tailwind v4 accents (oklch → sRGB) the
// React views use, named after their utility classes.
pub fn indigo_300() -> Rgba { rgb(0xa3b3ff) }
pub fn indigo_400() -> Rgba { rgb(0x7c86ff) }
pub fn indigo_500() -> Rgba { rgb(0x615fff) }
pub fn emerald_400() -> Rgba { rgb(0x00d492) }
pub fn emerald_500() -> Rgba { rgb(0x00bc7d) }
pub fn amber_400() -> Rgba { rgb(0xffb900) }
pub fn amber_500() -> Rgba { rgb(0xfe9a00) }
pub fn sky_300() -> Rgba { rgb(0x74d4ff) }
pub fn sky_400() -> Rgba { rgb(0x00bcff) }
pub fn sky_500() -> Rgba { rgb(0x00a6f4) }
pub fn green_300() -> Rgba { rgb(0x7bf1a8) }
pub fn green_400() -> Rgba { rgb(0x05df72) }
pub fn green_500() -> Rgba { rgb(0x00c950) }
pub fn red_300() -> Rgba { rgb(0xffa2a2) }
pub fn red_400() -> Rgba { rgb(0xff6467) }
pub fn red_500() -> Rgba { rgb(0xfb2c36) }
pub fn blue_400_v4() -> Rgba { rgb(0x51a2ff) }
pub fn zinc_500_v4() -> Rgba { rgb(0x71717b) }
/// `bg-black/50`, the drawer scrim.
pub fn scrim() -> Rgba { rgba(0x00000080) }

/// `<colour>/<n>`: the same colour at `a` opacity.
pub fn alpha(c: Rgba, a: f32) -> Rgba { Rgba { a, ..c } }

// Inbox (`.inbox` custom properties in global.css).
pub fn ib_k_session() -> Rgba { rgb(0x8b7cf6) }
pub fn ib_k_slack() -> Rgba { rgb(0xe0457b) }
pub fn ib_k_pr() -> Rgba { rgb(0x3fb950) }
pub fn ib_warn() -> Rgba { rgb(0xe3a33b) }
pub fn ib_err() -> Rgba { rgb(0xef6b5e) }
pub fn ib_ok() -> Rgba { rgb(0x3ccf8e) }
pub fn ib_mute() -> Rgba { zinc_600() }

// Overview (`.overview` custom properties in global.css).
pub fn ov_faint() -> Rgba { rgb(0x5c5c66) }
pub fn ov_grp() -> Rgba { rgb(0x141517) }
pub fn ov_c1() -> Rgba { rgb(0xa9a9b4) }
pub fn ov_c2() -> Rgba { rgb(0x5d5d68) }
pub fn ov_c3() -> Rgba { rgb(0x34353c) }
pub fn ov_t1() -> Rgba { rgb(0x8b7cf6) }
pub fn ov_t2() -> Rgba { rgb(0x5f53b8) }
pub fn ov_t3() -> Rgba { rgb(0x3a3470) }
pub fn ov_grid() -> Rgba { rgb(0x202126) }
pub fn ov_warn_bg() -> Rgba { rgb(0x2a2112) }
pub fn ov_warn_bd() -> Rgba { rgb(0x4d3a17) }
