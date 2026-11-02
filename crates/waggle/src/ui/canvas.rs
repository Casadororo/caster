//! Drawing by cells: text and styled segments put at signed coordinates and clipped to the frame, so no size ever
//! panics; and the wrapping the views share (by display width, hanging indents kept).

use super::theme::*;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};
use unicode_width::UnicodeWidthChar;

/// A cell style: foreground, an optional background (None keeps what is there), bold, italic.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct St {
    pub fg: Color,
    pub bg: Option<Color>,
    pub bold: bool,
    pub italic: bool,
}

pub const fn st(fg: Color) -> St {
    St {
        fg,
        bg: None,
        bold: false,
        italic: false,
    }
}

impl St {
    pub const fn b(mut self) -> Self {
        self.bold = true;
        self
    }
    pub const fn i(mut self) -> Self {
        self.italic = true;
        self
    }
    pub const fn on(mut self, bg: Color) -> Self {
        self.bg = Some(bg);
        self
    }
}

/// A run of text in one style.
#[derive(Clone, Debug, PartialEq)]
pub struct Seg(pub String, pub St);

pub fn seg(s: impl Into<String>, style: St) -> Seg {
    Seg(s.into(), style)
}

pub fn cw(c: char) -> usize {
    c.width().unwrap_or(0)
}

/// Display width.
pub fn width(s: &str) -> usize {
    s.chars().map(cw).sum()
}

pub fn segs_width(s: &[Seg]) -> usize {
    s.iter().map(|x| width(&x.0)).sum()
}

/// Cut to `w` columns, ending in "…" when cut.
pub fn fit(s: &str, w: usize) -> String {
    if width(s) <= w {
        return s.to_string();
    }
    if w == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut n = 0;
    for c in s.chars() {
        if n + cw(c) > w.saturating_sub(1) {
            break;
        }
        n += cw(c);
        out.push(c);
    }
    out.push('…');
    out
}

/// "NEEDS YOU" -> "N E E D S   Y O U".
pub fn spaced(s: &str) -> String {
    s.to_uppercase()
        .split(' ')
        .map(|w| w.chars().map(String::from).collect::<Vec<_>>().join(" "))
        .collect::<Vec<_>>()
        .join("   ")
}

pub struct Canvas<'a> {
    pub buf: &'a mut Buffer,
    pub area: Rect,
}

impl<'a> Canvas<'a> {
    pub fn new(buf: &'a mut Buffer) -> Self {
        let area = buf.area;
        Self { buf, area }
    }

    pub fn w(&self) -> i32 {
        self.area.width as i32
    }
    pub fn h(&self) -> i32 {
        self.area.height as i32
    }

    fn cell(&mut self, x: i32, y: i32) -> Option<&mut ratatui::buffer::Cell> {
        if x < 0 || y < 0 || x >= self.w() || y >= self.h() {
            return None;
        }
        self.buf.cell_mut((self.area.x + x as u16, self.area.y + y as u16))
    }

    pub fn put(&mut self, x: i32, y: i32, ch: &str, s: St) {
        if let Some(c) = self.cell(x, y) {
            c.set_symbol(ch);
            c.fg = s.fg;
            if let Some(bg) = s.bg {
                c.bg = bg;
            }
            let mut m = Modifier::empty();
            if s.bold {
                m |= Modifier::BOLD;
            }
            if s.italic {
                m |= Modifier::ITALIC;
            }
            c.modifier = m;
        }
    }

    /// Only the background of a cell.
    pub fn bg(&mut self, x: i32, y: i32, bg: Color) {
        if let Some(c) = self.cell(x, y) {
            c.bg = bg;
        }
    }

    /// Text from `x`, at most `maxw` columns; returns the column after it.
    pub fn text_max(&mut self, x: i32, y: i32, s: &str, style: St, maxw: usize) -> i32 {
        let mut cx = x;
        let mut used = 0;
        let mut tmp = [0u8; 4];
        for c in s.chars() {
            let w = cw(c);
            if w == 0 {
                continue;
            }
            if used + w > maxw {
                break;
            }
            self.put(cx, y, c.encode_utf8(&mut tmp), style);
            if w == 2 {
                self.put(cx + 1, y, " ", style);
                if let Some(cell) = self.cell(cx + 1, y) {
                    cell.set_symbol("");
                }
            }
            cx += w as i32;
            used += w;
        }
        cx
    }

    pub fn text(&mut self, x: i32, y: i32, s: &str, style: St) -> i32 {
        self.text_max(x, y, s, style, usize::MAX)
    }

    /// Right-aligned so it ends just before `xr`.
    pub fn rtext(&mut self, xr: i32, y: i32, s: &str, style: St) -> i32 {
        self.text(xr - width(s) as i32, y, s, style)
    }

    pub fn segs(&mut self, x: i32, y: i32, segs: &[Seg], maxw: usize) -> i32 {
        let mut cx = x;
        let mut left = maxw;
        for Seg(t, s) in segs {
            if left == 0 {
                break;
            }
            let nx = self.text_max(cx, y, t, *s, left);
            left = left.saturating_sub((nx - cx) as usize);
            cx = nx;
        }
        cx
    }

    pub fn hline(&mut self, x: i32, y: i32, w: i32, ch: &str, s: St) {
        for i in 0..w.max(0) {
            self.put(x + i, y, ch, s);
        }
    }

    pub fn vline(&mut self, x: i32, y: i32, h: i32, ch: &str, s: St) {
        for i in 0..h.max(0) {
            self.put(x, y + i, ch, s);
        }
    }

    pub fn fill(&mut self, x: i32, y: i32, w: i32, h: i32, bg: Color) {
        for yy in y..y + h.max(0) {
            for xx in x..x + w.max(0) {
                self.put(xx, yy, " ", st(TEXT).on(bg));
            }
        }
    }

    /// Every cell dimmed toward black (under a popup).
    pub fn dim_all(&mut self) {
        for y in 0..self.h() {
            for x in 0..self.w() {
                if let Some(c) = self.cell(x, y) {
                    c.fg = mix(c.fg, Color::Rgb(0, 0, 0), 0.62);
                    c.bg = mix(c.bg, Color::Rgb(0, 0, 0), 0.45);
                    c.modifier = Modifier::empty();
                }
            }
        }
    }
}

/// Plain text wrapped at `w` columns: paragraphs kept, a list item's continuation lines hang under its text, a
/// word longer than the line is cut.
pub fn wrap(t: &str, w: usize) -> Vec<String> {
    let w = w.max(4);
    let mut out = Vec::new();
    for para in t.split('\n') {
        if para.trim().is_empty() {
            out.push(String::new());
            continue;
        }
        let hang = list_hang(para);
        let mut line = String::new();
        let mut first = true;
        let flush = |l: &mut String, first: &mut bool, out: &mut Vec<String>| {
            let pre = if *first { String::new() } else { " ".repeat(hang) };
            out.push(format!("{pre}{l}"));
            l.clear();
            *first = false;
        };
        for word in para.split(' ') {
            let lim = if first { w } else { w.saturating_sub(hang).max(1) };
            let cand_w = if line.is_empty() {
                width(word)
            } else {
                width(&line) + 1 + width(word)
            };
            if cand_w <= lim {
                if !line.is_empty() {
                    line.push(' ');
                }
                line.push_str(word);
                continue;
            }
            if !line.is_empty() {
                flush(&mut line, &mut first, &mut out);
            }
            let mut wd: String = word.to_string();
            loop {
                let lim = if first { w } else { w.saturating_sub(hang).max(1) };
                if width(&wd) <= lim {
                    break;
                }
                let (head, tail) = split_at_width(&wd, lim);
                line = head;
                flush(&mut line, &mut first, &mut out);
                wd = tail;
            }
            line = wd;
        }
        if !line.is_empty() {
            flush(&mut line, &mut first, &mut out);
        }
    }
    out
}

/// The indent a list item's continuation lines take: "- ", "* ", "• ", "12. ", "3) " (at most 8).
pub fn list_hang(para: &str) -> usize {
    let lead = para.len() - para.trim_start().len();
    let rest = &para[lead..];
    let marker = if rest.starts_with("- ") || rest.starts_with("* ") || rest.starts_with("• ") {
        rest.chars().next().map_or(0, |c| c.len_utf8()) + 1
    } else {
        let d = rest.chars().take_while(|c| c.is_ascii_digit()).count();
        if d > 0 && (rest[d..].starts_with(". ") || rest[d..].starts_with(") ")) {
            d + 2
        } else {
            0
        }
    };
    if marker == 0 {
        0
    } else {
        (width(&para[..lead]) + width(&rest[..marker])).min(8)
    }
}

fn split_at_width(s: &str, w: usize) -> (String, String) {
    let mut n = 0;
    let mut i = 0;
    for (bi, c) in s.char_indices() {
        if n + cw(c) > w.max(1) {
            i = bi;
            break;
        }
        n += cw(c);
        i = bi + c.len_utf8();
    }
    (s[..i].to_string(), s[i..].to_string())
}

/// Styled segments wrapped at `w` (the first line) and `w2` (the rest), breaking at spaces.
pub fn wrap_segs(segs: &[Seg], w: usize, w2: usize) -> Vec<Vec<Seg>> {
    let flat: Vec<(char, St)> = segs
        .iter()
        .flat_map(|Seg(t, s)| t.chars().map(move |c| (c, *s)))
        .collect();
    let mut out: Vec<Vec<Seg>> = Vec::new();
    let mut i = 0;
    while i < flat.len() {
        let lim = if out.is_empty() { w } else { w2 }.max(1);
        let mut end = i;
        let mut n = 0;
        while end < flat.len() && n + cw(flat[end].0) <= lim {
            n += cw(flat[end].0);
            end += 1;
        }
        if end < flat.len() {
            let mut k = end;
            while k > i && flat[k].0 != ' ' {
                k -= 1;
            }
            if k > i {
                end = k;
            }
        }
        if end == i {
            end = i + 1;
        }
        let mut line: Vec<Seg> = Vec::new();
        for &(c, s) in &flat[i..end] {
            match line.last_mut() {
                Some(Seg(t, ls)) if *ls == s => t.push(c),
                _ => line.push(Seg(c.to_string(), s)),
            }
        }
        out.push(line);
        i = end;
        while i < flat.len() && flat[i].0 == ' ' {
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wrap_keeps_list_hangs() {
        let w = wrap(
            "- picked and pushed the methodology commit, at the fork session's request.",
            30,
        );
        assert_eq!(
            w,
            [
                "- picked and pushed the",
                "  methodology commit, at the",
                "  fork session's request."
            ]
        );
        assert_eq!(wrap("1. one two three four", 12), ["1. one two", "   three", "   four"]);
        assert_eq!(wrap("a\n\nb", 10), ["a", "", "b"]);
        assert_eq!(wrap("abcdefghij", 4), ["abcd", "efgh", "ij"]);
        assert!(
            wrap("        - deep item with words", 4).len() > 3,
            "a hang wider than the line does not panic"
        );
    }

    #[test]
    fn segments_wrap_at_spaces() {
        let s = [seg("one two ", st(TEXT)), seg("three", st(HONEY))];
        let w = wrap_segs(&s, 8, 6);
        assert_eq!(w.len(), 2);
        assert_eq!(w[0], [seg("one two", st(TEXT))]);
        assert_eq!(w[1], [seg("three", st(HONEY))]);
    }

    #[test]
    fn fit_and_spaced() {
        assert_eq!(fit("abcdef", 4), "abc…");
        assert_eq!(fit("abc", 4), "abc");
        assert_eq!(spaced("needs you"), "N E E D S   Y O U");
    }

    #[test]
    fn the_canvas_clips() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 4, 2));
        let mut c = Canvas::new(&mut buf);
        c.text(-2, 0, "abcdef", st(TEXT));
        c.text(0, 5, "x", st(TEXT));
        c.rtext(4, 1, "yz", st(TEXT));
        assert_eq!(buf[(0, 0)].symbol(), "c");
        assert_eq!(buf[(3, 1)].symbol(), "z");
    }
}
