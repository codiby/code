//! Colours the markdown classes use that the shared theme has no token for.
//! Values are the Tailwind ones the web computes, with their `html.light`
//! remaps from global.css.

use gpui_kit::Rgba;

use crate::theme;

fn pick(dark: u32, light: u32) -> Rgba {
    gpui_kit::rgb(if theme::is_light() { light } else { dark })
}

pub fn zinc_50() -> Rgba { pick(0xfafafa, 0x16151c) }
pub fn zinc_800() -> Rgba { pick(0x27272a, 0xe4e2ea) }
pub fn violet_300() -> Rgba { pick(0xc4b4ff, 0x6d28d9) }
pub fn violet_400() -> Rgba { pick(0xa684ff, 0x7c3aed) }
pub fn blue_link() -> Rgba { pick(0x51a2ff, 0x2563eb) }
pub fn zinc_950() -> Rgba { pick(0x09090b, 0xf7f6fa) }
/// `#0d0d0d`, the fenced-code canvas, dark in both themes.
pub fn code_canvas() -> Rgba { gpui_kit::rgb(0x0d0d0d) }
