//! The palette: warm neutrals, one accent (honey) for focus and motion, cyan for the owner, red for alarms only.
//! Truecolor, as Windows Terminal draws it.

use ratatui::style::Color;

const fn rgb(v: u32) -> Color {
    Color::Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

pub const BG: Color = rgb(0x100f0d);
pub const RAISE: Color = rgb(0x16150f);
pub const SEL: Color = rgb(0x1f1d18);
pub const LINE: Color = rgb(0x26241f);
pub const GHOST: Color = rgb(0x36332e);
pub const FAINT: Color = rgb(0x5b564e);
pub const DIM: Color = rgb(0x8e877b);
pub const OLDER: Color = rgb(0xa69f93);
pub const TEXT: Color = rgb(0xddd6c8);
pub const BRIGHT: Color = rgb(0xf6f0e4);
pub const HONEY: Color = rgb(0xf0b54a);
pub const HONEY_DIM: Color = rgb(0xa57c35);
pub const HONEY_FAINT: Color = rgb(0x5a4524);
pub const HONEY_BG: Color = rgb(0x2a2216);
pub const YOU: Color = rgb(0x7fd3e0);
pub const YOU_DIM: Color = rgb(0x4a8b95);
pub const YOU_BG: Color = rgb(0x15292c);
pub const YOU_INK: Color = rgb(0xc9eef3);
pub const RED: Color = rgb(0xec7a62);
pub const GREEN: Color = rgb(0x93c47d);
/// The map's tiles: how far a slice got from brief to push.
pub const DONE: Color = rgb(0x4a3d27);
pub const DONE_INK: Color = rgb(0xd6c3a0);
pub const DONE_BAR: Color = rgb(0x7a6440);
pub const FLY: Color = rgb(0xb08035);
pub const FLY_INK: Color = rgb(0x1a140a);
pub const EMPTY: Color = rgb(0x2a2722);
pub const PLAN: Color = rgb(0x181714);
pub const PLAN_INK: Color = rgb(0x6e685d);
pub const CODE: Color = rgb(0xc9b48a);

/// `a` toward `b` by `t` (0..=1).
pub fn mix(a: Color, b: Color, t: f64) -> Color {
    let t = t.clamp(0.0, 1.0);
    match (a, b) {
        (Color::Rgb(r1, g1, b1), Color::Rgb(r2, g2, b2)) => {
            let m = |x: u8, y: u8| (x as f64 + (y as f64 - x as f64) * t).round() as u8;
            Color::Rgb(m(r1, r2), m(g1, g2), m(b1, b2))
        }
        _ => {
            if t < 0.5 {
                a
            } else {
                b
            }
        }
    }
}

/// The braille spinner.
pub const SPIN: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
