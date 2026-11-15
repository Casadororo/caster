//! A drawn buffer as styled runs (`caster cockpit --demo --cells`): every row is a list of runs, each with its
//! column, its width in cells, its text, its colours and its modifiers. `cargo xtask screenshots` turns them into
//! the README's SVG images, so what they show is exactly what the views draw.

use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier};
use serde_json::{Value, json};
use unicode_width::UnicodeWidthStr;

/// The JSON of the `caster.cells/1` document: `{name, width, height, rows: [[run]]}`.
pub fn to_json(name: &str, buf: &Buffer) -> Value {
    let (w, h) = (buf.area.width, buf.area.height);
    let mut rows = Vec::new();
    for y in 0..h {
        let mut runs: Vec<Value> = Vec::new();
        let mut cur: Option<(u16, u16, String, Style)> = None;
        let mut x = 0;
        while x < w {
            let cell = &buf[(x, y)];
            let sym = cell.symbol();
            let cols = UnicodeWidthStr::width(sym).max(1) as u16;
            let style = Style::of(cell.fg, cell.bg, cell.modifier);
            match &mut cur {
                Some((_, n, text, s)) if *s == style && cols == 1 && text.is_ascii() == sym.is_ascii() => {
                    text.push_str(sym);
                    *n += 1;
                }
                _ => {
                    if let Some(r) = cur.take() {
                        runs.push(run(r));
                    }
                    cur = Some((x, cols, sym.to_string(), style));
                    if cols > 1 {
                        runs.push(run(cur.take().expect("just set")));
                    }
                }
            }
            x += cols;
        }
        if let Some(r) = cur.take() {
            runs.push(run(r));
        }
        rows.push(Value::Array(runs));
    }
    json!({"contract": "caster.cells/1", "name": name, "width": w, "height": h, "rows": rows})
}

#[derive(Clone, PartialEq, Eq)]
struct Style {
    fg: Option<String>,
    bg: Option<String>,
    mods: String,
}

impl Style {
    fn of(fg: Color, bg: Color, m: Modifier) -> Self {
        let (mut fg, mut bg) = (hex(fg), hex(bg));
        if m.contains(Modifier::REVERSED) {
            std::mem::swap(&mut fg, &mut bg);
        }
        let mut mods = String::new();
        for (flag, letter) in [
            (Modifier::BOLD, 'b'),
            (Modifier::DIM, 'd'),
            (Modifier::ITALIC, 'i'),
            (Modifier::UNDERLINED, 'u'),
            (Modifier::CROSSED_OUT, 's'),
        ] {
            if m.contains(flag) {
                mods.push(letter);
            }
        }
        Self { fg, bg, mods }
    }
}

fn run((x, n, text, s): (u16, u16, String, Style)) -> Value {
    json!({"x": x, "w": n, "t": text, "fg": s.fg, "bg": s.bg, "m": s.mods})
}

/// A colour as `#rrggbb`; the terminal's default (`Reset`) is `None`.
fn hex(c: Color) -> Option<String> {
    let rgb = match c {
        Color::Reset => return None,
        Color::Rgb(r, g, b) => (r, g, b),
        Color::Black => (0x1c, 0x1b, 0x19),
        Color::Red => (0xcd, 0x31, 0x31),
        Color::Green => (0x0d, 0xbc, 0x79),
        Color::Yellow => (0xe5, 0xe5, 0x10),
        Color::Blue => (0x24, 0x72, 0xc8),
        Color::Magenta => (0xbc, 0x3f, 0xbc),
        Color::Cyan => (0x11, 0xa8, 0xcd),
        Color::Gray => (0xcc, 0xcc, 0xcc),
        Color::DarkGray => (0x66, 0x66, 0x66),
        Color::LightRed => (0xf1, 0x4c, 0x4c),
        Color::LightGreen => (0x23, 0xd1, 0x8b),
        Color::LightYellow => (0xf5, 0xf5, 0x43),
        Color::LightBlue => (0x3b, 0x8e, 0xea),
        Color::LightMagenta => (0xd6, 0x70, 0xd6),
        Color::LightCyan => (0x29, 0xb8, 0xdb),
        Color::White => (0xf2, 0xf2, 0xf2),
        Color::Indexed(i) => indexed(i),
    };
    Some(format!("#{:02x}{:02x}{:02x}", rgb.0, rgb.1, rgb.2))
}

/// The xterm 256-colour palette above the 16 named colours (which the cockpit never uses by index).
fn indexed(i: u8) -> (u8, u8, u8) {
    match i {
        0..=15 => (0x80, 0x80, 0x80),
        16..=231 => {
            let i = i - 16;
            let step = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
            (step(i / 36), step((i / 6) % 6), step(i % 6))
        }
        _ => {
            let v = 8 + (i - 232) * 10;
            (v, v, v)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::layout::Rect;
    use ratatui::style::Style as RStyle;

    #[test]
    fn cockpit_cells_keep_columns_colours_and_modifiers() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 8, 1));
        buf.set_string(
            0,
            0,
            "ab",
            RStyle::default().fg(Color::Rgb(1, 2, 3)).add_modifier(Modifier::BOLD),
        );
        buf.set_string(2, 0, "─│", RStyle::default().bg(Color::Indexed(16)));
        buf.set_string(
            4,
            0,
            "界x",
            RStyle::default()
                .add_modifier(Modifier::REVERSED)
                .fg(Color::Rgb(9, 9, 9)),
        );
        let v = to_json("t", &buf);
        let row = v["rows"][0].as_array().unwrap();
        assert_eq!(
            row[0],
            json!({"x": 0, "w": 2, "t": "ab", "fg": "#010203", "bg": null, "m": "b"})
        );
        assert_eq!(
            row[1],
            json!({"x": 2, "w": 2, "t": "─│", "fg": null, "bg": "#000000", "m": ""})
        );
        assert_eq!(
            row[2],
            json!({"x": 4, "w": 2, "t": "界", "fg": null, "bg": "#090909", "m": ""})
        );
        assert_eq!(row[3]["x"], 6);
        assert_eq!(row[3]["t"], "x");
        assert_eq!(v["width"], 8);
    }
}
