//! Colours. A dark, blue-leaning slate for the chrome; the diagram itself
//! keeps the familiar C4 blues so it reads as C4 at a glance.

use gpui::{Hsla, Rgba, rgb};

pub const APP_BG: u32 = 0x0b0e14;
pub const PANEL: u32 = 0x11151d;
pub const PANEL_RAISED: u32 = 0x171c26;
pub const FIELD: u32 = 0x0d1118;
pub const BORDER: u32 = 0x232a37;
pub const BORDER_STRONG: u32 = 0x313a4b;
pub const CANVAS: u32 = 0x0e121a;
pub const GRID_DOT: u32 = 0x252d3b;
pub const TEXT: u32 = 0xe7ebf2;
pub const TEXT_MUTED: u32 = 0x9aa4b5;
pub const TEXT_FAINT: u32 = 0x5f6a7d;
pub const ACCENT: u32 = 0x5aa9ff;
pub const SELECT: u32 = 0xffc857;
pub const EDGE: u32 = 0x7d8aa1;
/// EDGE faded towards the canvas, for arrows that aren't the focus.
pub const EDGE_DIM: u32 = 0x404857;
pub const DANGER: u32 = 0xff6b6b;

pub const PERSON: u32 = 0x0b3d6e;
pub const SYSTEM: u32 = 0x1565c0;
pub const CONTAINER: u32 = 0x2f7fd1;
pub const COMPONENT: u32 = 0x7fb2ea;
pub const CODE: u32 = 0xcfe2f7;
pub const EXTERNAL: u32 = 0x5b6573;
pub const EXTERNAL_PERSON: u32 = 0x4a525e;

pub fn rgb_of(hex: u32) -> Rgba {
    rgb(hex)
}

pub fn rgba_of(hex: u32, alpha: f32) -> Rgba {
    let mut c = rgb(hex);
    c.a = alpha;
    c
}

pub fn hsla_of(hex: u32) -> Hsla {
    rgb(hex).into()
}

/// Lighten (amount > 0) or darken (amount < 0) a colour.
pub fn shade(hex: u32, amount: f32) -> Rgba {
    let c = rgb(hex);
    let f = |v: f32| {
        if amount >= 0.0 {
            v + (1.0 - v) * amount
        } else {
            v * (1.0 + amount)
        }
    };
    Rgba {
        r: f(c.r),
        g: f(c.g),
        b: f(c.b),
        a: c.a,
    }
}
