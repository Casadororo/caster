//! `xtask screenshots`: the README's images, drawn from real renders (never by hand).
//!
//! | Image | Source |
//! |---|---|
//! | `cli-*.svg` | `scripts/screenshots-demo.sh`: the real `caster` binary driven through the loop in a demo repository with an isolated home, its output captured |
//! | `app-*.png` | the release desktop app's `--dump-ipc` on that demo repository, made stable, rendered by the app's own frontend in fixture mode (`npm run build:fixture`) and photographed by headless Edge; the list is `docs/assets/app-shots.json` |
//!
//! The CLI captures become one cell grid and one SVG look: a dark terminal window with a title bar, a monospace font stack,
//! background rectangles, text runs with their fills, and box-drawing characters drawn as lines so that frames
//! join at any font. The SVGs carry no script, no `foreignObject`, no external font and no link.
//!
//! The CLI output varies with the day and the run (commit SHAs, the clock, the gate's duration); those are masked
//! with fixed values, and SHAs keep their identity (one real SHA, one stand-in). `--check` writes nothing in
//! `docs/assets/` and fails when a committed image is missing or differs from a fresh render (SHOT001), or is larger
//! than 200 KB (SHOT002). PNG bytes vary with Edge's version, so the app images are not compared: `--check` fails
//! when the hashes `app-shots.json` records for the fixture data and page differ from a fresh fixture build
//! (SHOT003). Without Node or Edge the app images are skipped and the rest runs.

use crate::util::{
    Finding, fail, read_optional, rel, report, root_or_default, target_dir, workspace_bin, write_if_changed,
};
use anyhow::{Context, Result, bail};
use regex::Regex;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

/// Where the images are written, relative to the root.
pub const ASSETS_DIR: &str = "docs/assets";
/// The demo script, relative to the root.
pub const DEMO_SCRIPT: &str = "scripts/screenshots-demo.sh";
/// The largest image `--check` accepts.
const MAX_BYTES: usize = 200 * 1024;

#[derive(Debug, Clone, Default, clap::Args)]
pub struct ScreenshotsArgs {
    /// Write nothing; fail when an image is missing, differs from a fresh render, or is too large.
    #[arg(long)]
    pub check: bool,
    /// The repository root; defaults to this workspace.
    #[arg(long, value_name = "DIR")]
    pub root: Option<PathBuf>,
}

/// One CLI image: the file, the captures it shows in order, and its title.
struct CliShot {
    file: &'static str,
    captures: &'static [&'static str],
    title: &'static str,
}

const CLI: &[CliShot] = &[
    CliShot {
        file: "cli-status.svg",
        captures: &["status-card", "next"],
        title: "acme-api · what the orchestrator reads",
    },
    CliShot {
        file: "cli-brief.svg",
        captures: &["slice-new", "brief-lint-bad", "brief-lint"],
        title: "acme-api · plan and brief",
    },
    CliShot {
        file: "cli-lane.svg",
        captures: &["lane-show", "slice-explain"],
        title: "acme-api · a lane, and the evidence",
    },
    CliShot {
        file: "cli-review.svg",
        captures: &["review-check-open", "review-digest", "review-check"],
        title: "acme-api · blind review and decisions",
    },
    CliShot {
        file: "cli-guard.svg",
        captures: &["merge-undecided", "agent-hold"],
        title: "acme-api · guardrails",
    },
];

// ───────────────────────────── the cell grid

/// One run of cells: its first column, its width in cells, its text, its colours (`#rrggbb`, `None` for the
/// terminal's default) and its modifiers (`b` bold, `d` dim, `i` italic, `u` underlined, `s` crossed out). Every
/// character of a run takes one cell, except a run of one wide character.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Run {
    pub x: u16,
    pub w: u16,
    pub t: String,
    pub fg: Option<String>,
    pub bg: Option<String>,
    #[serde(default)]
    pub m: String,
}

/// A screen of runs captured from text.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Grid {
    pub name: String,
    pub width: u16,
    pub height: u16,
    pub rows: Vec<Vec<Run>>,
}

/// The cells a character takes: two for the wide East Asian ranges and most emoji, one otherwise.
pub fn char_width(c: char) -> u16 {
    let u = u32::from(c);
    let wide = matches!(u,
        0x1100..=0x115F | 0x2E80..=0x303E | 0x3041..=0x33FF | 0x3400..=0x4DBF | 0x4E00..=0x9FFF |
        0xA000..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFF60 |
        0xFFE0..=0xFFE6 | 0x1F300..=0x1F64F | 0x1F900..=0x1F9FF | 0x20000..=0x3FFFD);
    if wide { 2 } else { 1 }
}

/// The 16 ANSI colours in the screenshots' palette (normal, then bright).
const ANSI: [&str; 16] = [
    "#1c1b19", "#ec7a62", "#93c47d", "#f0b54a", "#6fa8dc", "#c792ea", "#7fd3e0", "#ddd6c8", "#5b564e", "#f39a85",
    "#b5dba3", "#f6cd7f", "#9cc4ec", "#dab6f3", "#a9e4ed", "#f6f0e4",
];

/// The xterm 256-colour palette above the 16 named colours.
fn xterm(i: u8) -> String {
    match i {
        0..=15 => ANSI[usize::from(i)].to_string(),
        16..=231 => {
            let i = i - 16;
            let step = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
            format!("#{:02x}{:02x}{:02x}", step(i / 36), step((i / 6) % 6), step(i % 6))
        }
        _ => {
            let v = 8 + (i - 232) * 10;
            format!("#{v:02x}{v:02x}{v:02x}")
        }
    }
}

/// The text attributes an SGR sequence changes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Pen {
    fg: Option<String>,
    bg: Option<String>,
    bold: bool,
    dim: bool,
    italic: bool,
    under: bool,
    strike: bool,
}

impl Pen {
    fn mods(&self) -> String {
        [
            (self.bold, 'b'),
            (self.dim, 'd'),
            (self.italic, 'i'),
            (self.under, 'u'),
            (self.strike, 's'),
        ]
        .iter()
        .filter(|(on, _)| *on)
        .map(|(_, c)| *c)
        .collect()
    }

    /// Applies the parameters of one `ESC [ … m`.
    fn sgr(&mut self, params: &str) {
        let ps: Vec<u16> = if params.is_empty() {
            vec![0]
        } else {
            params.split(';').map(|p| p.parse().unwrap_or(0)).collect()
        };
        let mut i = 0;
        while i < ps.len() {
            match ps[i] {
                0 => *self = Pen::default(),
                1 => self.bold = true,
                2 => self.dim = true,
                3 => self.italic = true,
                4 => self.under = true,
                9 => self.strike = true,
                22 => (self.bold, self.dim) = (false, false),
                23 => self.italic = false,
                24 => self.under = false,
                29 => self.strike = false,
                n @ 30..=37 => self.fg = Some(ANSI[usize::from(n - 30)].into()),
                39 => self.fg = None,
                n @ 40..=47 => self.bg = Some(ANSI[usize::from(n - 40)].into()),
                49 => self.bg = None,
                n @ 90..=97 => self.fg = Some(ANSI[usize::from(n - 90 + 8)].into()),
                n @ 100..=107 => self.bg = Some(ANSI[usize::from(n - 100 + 8)].into()),
                n @ (38 | 48) => {
                    let colour = match ps.get(i + 1) {
                        Some(5) => {
                            i += 2;
                            ps.get(i).map(|v| xterm(u8::try_from(*v).unwrap_or(0)))
                        }
                        Some(2) => {
                            i += 4;
                            let c = |k: usize| u8::try_from(ps.get(i - 3 + k).copied().unwrap_or(0)).unwrap_or(0);
                            Some(format!("#{:02x}{:02x}{:02x}", c(1), c(2), c(3)))
                        }
                        _ => None,
                    };
                    if n == 38 {
                        self.fg = colour;
                    } else {
                        self.bg = colour;
                    }
                }
                _ => {}
            }
            i += 1;
        }
    }
}

/// Builds rows from text with ANSI colour sequences, wrapping at `width` cells. Sequences other than SGR are
/// dropped; a tab moves to the next multiple of eight.
pub fn ansi_rows(text: &str, width: u16) -> Vec<Vec<Run>> {
    let mut rows = Vec::new();
    let mut pen = Pen::default();
    for line in text.lines() {
        let mut row: Vec<Run> = Vec::new();
        let mut col: u16 = 0;
        let mut chars = line.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\u{1b}' {
                if chars.next_if_eq(&'[').is_some() {
                    let mut params = String::new();
                    while let Some(&p) = chars.peek() {
                        chars.next();
                        if p.is_ascii_alphabetic() {
                            if p == 'm' {
                                pen.sgr(&params);
                            }
                            break;
                        }
                        params.push(p);
                    }
                }
                continue;
            }
            let (text, w) = match c {
                '\t' => (" ".repeat(usize::from(8 - col % 8)), 8 - col % 8),
                c if c.is_control() => continue,
                c => (c.to_string(), char_width(c)),
            };
            if col + w > width {
                rows.push(std::mem::take(&mut row));
                col = 0;
            }
            let (fg, bg, m) = (pen.fg.clone(), pen.bg.clone(), pen.mods());
            match row.last_mut() {
                // A run of one-cell characters grows while the pen stays the same; a wide character is a run alone.
                Some(r)
                    if w == 1
                        && usize::from(r.w) == r.t.chars().count()
                        && r.x + r.w == col
                        && (&r.fg, &r.bg, &r.m) == (&fg, &bg, &m) =>
                {
                    r.t.push_str(&text);
                    r.w += w;
                }
                _ => row.push(Run {
                    x: col,
                    w,
                    t: text,
                    fg,
                    bg,
                    m,
                }),
            }
            col += w;
        }
        rows.push(row);
    }
    rows
}

// ───────────────────────────── the SVG

const FONT: &str = "'Cascadia Mono','Cascadia Code',Consolas,Menlo,'DejaVu Sans Mono',monospace";
/// Cell width and height, in px at the image's own size.
const CW: f64 = 8.4;
const LH: f64 = 18.0;
const PAD_X: f64 = 18.0;
const BAR: f64 = 36.0;
const PAD_TOP: f64 = 14.0;
const PAD_BOTTOM: f64 = 16.0;
/// The window: the terminal's background and text, the title bar, its text and the outline.
const BG: &str = "#100f0d";
const FG: &str = "#ddd6c8";
const BAR_BG: &str = "#1b1a17";
const BAR_INK: &str = "#8e877b";
const OUTLINE: &str = "#2e2b26";
const DOTS: [&str; 3] = ["#ec7a62", "#f0b54a", "#93c47d"];

/// A number for SVG: at most two decimals, no trailing zeros.
fn n(v: f64) -> String {
    let s = format!("{v:.2}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.to_string() }
}

fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            c => o.push(c),
        }
    }
    o
}

/// How a box-drawing character is drawn in its cell: which arms reach the edges (up, down, left, right), the
/// weight, a dashed line, a rounded corner, or a block fill.
#[derive(Clone, Copy)]
enum Shape {
    Arms {
        up: bool,
        down: bool,
        left: bool,
        right: bool,
        heavy: bool,
        round: bool,
        dash: bool,
    },
    /// A block: x0, y0, x1, y1 as fractions of the cell.
    Block(f64, f64, f64, f64),
}

fn shape(c: char) -> Option<Shape> {
    let a = |up, down, left, right, heavy| Shape::Arms {
        up,
        down,
        left,
        right,
        heavy,
        round: false,
        dash: false,
    };
    let r = |up, down, left, right| Shape::Arms {
        up,
        down,
        left,
        right,
        heavy: false,
        round: true,
        dash: false,
    };
    Some(match c {
        '─' => a(false, false, true, true, false),
        '━' => a(false, false, true, true, true),
        '│' => a(true, true, false, false, false),
        '┃' => a(true, true, false, false, true),
        '┄' | '┈' | '╌' => Shape::Arms {
            up: false,
            down: false,
            left: true,
            right: true,
            heavy: false,
            round: false,
            dash: true,
        },
        '┆' | '┊' | '╎' => Shape::Arms {
            up: true,
            down: true,
            left: false,
            right: false,
            heavy: false,
            round: false,
            dash: true,
        },
        '┌' => a(false, true, false, true, false),
        '┐' => a(false, true, true, false, false),
        '└' => a(true, false, false, true, false),
        '┘' => a(true, false, true, false, false),
        '├' => a(true, true, false, true, false),
        '┤' => a(true, true, true, false, false),
        '┬' => a(false, true, true, true, false),
        '┴' => a(true, false, true, true, false),
        '┼' => a(true, true, true, true, false),
        '╭' => r(false, true, false, true),
        '╮' => r(false, true, true, false),
        '╰' => r(true, false, false, true),
        '╯' => r(true, false, true, false),
        '█' => Shape::Block(0.0, 0.0, 1.0, 1.0),
        '▌' => Shape::Block(0.0, 0.0, 0.5, 1.0),
        '▐' => Shape::Block(0.5, 0.0, 1.0, 1.0),
        '▀' => Shape::Block(0.0, 0.0, 1.0, 0.5),
        '▄' => Shape::Block(0.0, 0.5, 1.0, 1.0),
        _ => return None,
    })
}

/// The path data of one box-drawing cell at column `x`, row `y`.
fn arms_path(x: u16, y: usize, up: bool, down: bool, left: bool, right: bool, round: bool) -> String {
    let (x0, y0) = (f64::from(x) * CW, y as f64 * LH);
    let (x1, y1) = (x0 + CW, y0 + LH);
    let (cx, my) = (x0 + CW / 2.0, y0 + LH / 2.0);
    let rad = CW / 2.0;
    if round {
        // One vertical arm and one horizontal arm, joined by a quarter curve.
        let (vy, sy) = if up { (y0, my - rad) } else { (y1, my + rad) };
        let (hx, sx) = if left { (x0, cx - rad) } else { (x1, cx + rad) };
        return format!(
            "M{} {}V{}Q{} {} {} {}H{}",
            n(cx),
            n(vy),
            n(sy),
            n(cx),
            n(my),
            n(sx),
            n(my),
            n(hx)
        );
    }
    let mut d = String::new();
    if left || right {
        let a = if left { x0 } else { cx };
        let b = if right { x1 } else { cx };
        let _ = write!(d, "M{} {}H{}", n(a), n(my), n(b));
    }
    if up || down {
        let a = if up { y0 } else { my };
        let b = if down { y1 } else { my };
        let _ = write!(d, "M{} {}V{}", n(cx), n(a), n(b));
    }
    d
}

/// The grid as an SVG terminal window titled `title`.
pub fn svg(grid: &Grid, title: &str) -> String {
    let cols = f64::from(grid.width);
    let rows = grid.rows.len().max(usize::from(grid.height));
    let w = PAD_X * 2.0 + cols * CW;
    let h = BAR + PAD_TOP + rows as f64 * LH + PAD_BOTTOM;
    let mut s = String::new();
    let _ = write!(
        s,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" viewBox=\"0 0 {w} {h}\" role=\"img\" \
         aria-label=\"{t}\" xml:space=\"preserve\">\n<title>{t}</title>\n\
         <style>text{{font-family:{FONT};font-size:14px;white-space:pre}}.b{{font-weight:700}}.i{{font-style:italic}}\
         .u{{text-decoration:underline}}.s{{text-decoration:line-through}}.d{{opacity:.6}}</style>\n",
        w = n(w),
        h = n(h),
        t = esc(title)
    );
    // The window: its body, the title bar with its dots and title, the outline.
    let _ = writeln!(
        s,
        "<rect width=\"{}\" height=\"{}\" rx=\"10\" fill=\"{BG}\"/>",
        n(w),
        n(h)
    );
    let _ = writeln!(
        s,
        "<path d=\"M0 {bar}V10Q0 0 10 0H{r}Q{w} 0 {w} 10V{bar}Z\" fill=\"{BAR_BG}\"/>",
        bar = n(BAR),
        r = n(w - 10.0),
        w = n(w)
    );
    let _ = writeln!(
        s,
        "<path d=\"M0 {y}H{w}\" stroke=\"{OUTLINE}\" stroke-width=\"1\"/>",
        y = n(BAR - 0.5),
        w = n(w)
    );
    for (i, c) in DOTS.iter().enumerate() {
        let _ = writeln!(
            s,
            "<circle cx=\"{}\" cy=\"18\" r=\"6\" fill=\"{c}\"/>",
            n(20.0 + 20.0 * i as f64)
        );
    }
    let _ = writeln!(
        s,
        "<text x=\"{}\" y=\"22.5\" text-anchor=\"middle\" fill=\"{BAR_INK}\" style=\"font-size:13px\">{}</text>",
        n(w / 2.0),
        esc(title)
    );
    let _ = writeln!(
        s,
        "<rect x=\"0.5\" y=\"0.5\" width=\"{}\" height=\"{}\" rx=\"10\" fill=\"none\" stroke=\"{OUTLINE}\"/>",
        n(w - 1.0),
        n(h - 1.0)
    );
    let _ = writeln!(s, "<g transform=\"translate({} {})\">", n(PAD_X), n(BAR + PAD_TOP));

    // Backgrounds and block fills, merged per row and colour.
    let mut fills = String::new();
    // Lines, one path per colour and weight.
    let mut lines: BTreeMap<(String, bool, bool), String> = BTreeMap::new();
    let mut texts = String::new();
    for (y, row) in grid.rows.iter().enumerate() {
        let mut bgs: Vec<(u16, u16, String)> = Vec::new();
        for r in row {
            if let Some(bg) = r.bg.as_deref().filter(|b| !b.eq_ignore_ascii_case(BG)) {
                match bgs.last_mut() {
                    Some((x, w, c)) if c == bg && *x + *w == r.x => *w += r.w,
                    _ => bgs.push((r.x, r.w, bg.to_string())),
                }
            }
        }
        for (x, w, c) in bgs {
            let _ = writeln!(
                fills,
                "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"{c}\"/>",
                n(f64::from(x) * CW),
                n(y as f64 * LH),
                n(f64::from(w) * CW),
                n(LH)
            );
        }
        for r in row {
            let fg = r.fg.clone().unwrap_or_else(|| FG.to_string());
            let mut seg = String::new();
            let mut seg_x = r.x;
            let chars: Vec<char> = r.t.chars().collect();
            let wide = chars.len() == 1 && r.w > 1;
            let flush = |seg: &mut String, at: u16, texts: &mut String| {
                let lead = seg.chars().take_while(|c| *c == ' ').count();
                let body = seg.trim();
                if !body.is_empty() {
                    let x = at + lead as u16;
                    let len = body.chars().count();
                    let class = r.m.chars().map(|c| c.to_string()).collect::<Vec<_>>().join(" ");
                    let class = if class.is_empty() {
                        String::new()
                    } else {
                        format!(" class=\"{class}\"")
                    };
                    let base = n(y as f64 * LH + 13.5);
                    if len == 1 {
                        let cells = if wide { f64::from(r.w) } else { 1.0 };
                        let _ = writeln!(
                            texts,
                            "<text x=\"{}\" y=\"{base}\" text-anchor=\"middle\" fill=\"{fg}\"{class}>{}</text>",
                            n(f64::from(x) * CW + cells * CW / 2.0),
                            esc(body)
                        );
                    } else {
                        let _ = writeln!(
                            texts,
                            "<text x=\"{}\" y=\"{base}\" textLength=\"{}\" fill=\"{fg}\"{class}>{}</text>",
                            n(f64::from(x) * CW),
                            n(len as f64 * CW),
                            esc(body)
                        );
                    }
                }
                seg.clear();
            };
            for (i, c) in chars.iter().enumerate() {
                let col = r.x + i as u16;
                match shape(*c).filter(|_| !wide) {
                    Some(Shape::Block(a, b, c2, d)) => {
                        flush(&mut seg, seg_x, &mut texts);
                        seg_x = col + 1;
                        let x0 = f64::from(col) * CW;
                        let y0 = y as f64 * LH;
                        let _ = writeln!(
                            fills,
                            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"{fg}\"/>",
                            n(x0 + a * CW),
                            n(y0 + b * LH),
                            n((c2 - a) * CW),
                            n((d - b) * LH)
                        );
                    }
                    Some(Shape::Arms {
                        up,
                        down,
                        left,
                        right,
                        heavy,
                        round,
                        dash,
                    }) => {
                        flush(&mut seg, seg_x, &mut texts);
                        seg_x = col + 1;
                        lines
                            .entry((fg.clone(), heavy, dash))
                            .or_default()
                            .push_str(&arms_path(col, y, up, down, left, right, round));
                    }
                    None => seg.push(*c),
                }
            }
            flush(&mut seg, seg_x, &mut texts);
        }
    }
    let _ = writeln!(s, "<g shape-rendering=\"crispEdges\">\n{fills}</g>");
    for ((colour, heavy, dash), d) in &lines {
        let width = if *heavy { "2.4" } else { "1.2" };
        let dash = if *dash { " stroke-dasharray=\"2.1 2.1\"" } else { "" };
        let _ = writeln!(
            s,
            "<path d=\"{}\" fill=\"none\" stroke=\"{colour}\" stroke-width=\"{width}\"{dash}/>",
            merge_h(d)
        );
    }
    s.push_str(&texts);
    s.push_str("</g>\n</svg>\n");
    s
}

/// Joins horizontal segments that continue each other (`M a y H b M b y H c` becomes `M a y H c`), so a long
/// rule is one stroke without seams.
fn merge_h(d: &str) -> String {
    static SEG: std::sync::LazyLock<Regex> =
        std::sync::LazyLock::new(|| Regex::new(r"M([-0-9.]+) ([-0-9.]+)H([-0-9.]+)$").expect("valid"));
    let mut out: Vec<String> = Vec::new();
    for part in d.split('M').filter(|p| !p.is_empty()) {
        let part = format!("M{part}");
        if let (Some(last), Some(cur)) = (out.last().and_then(|l| SEG.captures(l)), SEG.captures(&part))
            && last[2] == cur[2]
            && last[3] == cur[1]
        {
            let joined = format!("M{} {}H{}", &last[1], &last[2], &cur[3]);
            *out.last_mut().expect("a last segment") = joined;
            continue;
        }
        out.push(part);
    }
    out.concat()
}

// ───────────────────────────── the captures

/// Replaces what varies between runs with fixed values: dates and clock times, the gate's and a lane's
/// durations, and SHAs (each real SHA gets one stand-in, by order of first appearance in `shas`). The text between
/// two ANSI sequences is masked on its own, so a coloured SHA is masked like a plain one and no sequence changes.
pub fn mask(text: &str, shas: &mut BTreeMap<String, String>) -> String {
    static ESC: std::sync::LazyLock<Regex> =
        std::sync::LazyLock::new(|| Regex::new(r"\x1b\[[0-9;]*[A-Za-z]").expect("valid"));
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for m in ESC.find_iter(text) {
        out.push_str(&mask_plain(&text[last..m.start()], shas));
        out.push_str(m.as_str());
        last = m.end();
    }
    out.push_str(&mask_plain(&text[last..], shas));
    out
}

/// [`mask`] of text without ANSI sequences.
fn mask_plain(text: &str, shas: &mut BTreeMap<String, String>) -> String {
    static RULES: std::sync::LazyLock<Vec<(Regex, &'static str)>> = std::sync::LazyLock::new(|| {
        [
            (r"\b\d{4}-\d{2}-\d{2}[ T]\d{2}:\d{2}:\d{2}Z", "2026-11-10 13:58:12Z"),
            (r"\b\d{4}-\d{2}-\d{2} \d{2}:\d{2} UTC\b", "2026-11-10 14:32 UTC"),
            (r"\b\d{4}-\d{2}-\d{2}\b", "2026-11-10"),
            (r"\b(full|quick) \d+(m\d+)?s\b", "$1 2m41s"),
            (r"\(agent, \d+ min,", "(agent, 52 min,"),
        ]
        .into_iter()
        .map(|(p, r)| (Regex::new(p).expect("a valid mask"), r))
        .collect()
    });
    static SHA: std::sync::LazyLock<Regex> =
        std::sync::LazyLock::new(|| Regex::new(r"-?\b[0-9a-f]{7,40}\b").expect("valid"));
    let mut t = text.to_string();
    for (re, with) in RULES.iter() {
        t = re.replace_all(&t, *with).into_owned();
    }
    SHA.replace_all(&t, |c: &regex::Captures| {
        let sha = &c[0];
        // The tail of a longer name (an agent ID after `worktree-agent-`) is not a SHA.
        if sha.starts_with('-') {
            return sha.to_string();
        }
        let next = shas.len();
        let fake = shas
            .entry(sha[..7].to_string())
            .or_insert_with(|| hex::encode(Sha256::digest(format!("acme-api demo commit {next}"))));
        fake[..sha.len()].to_string()
    })
    .into_owned()
}

/// The captures of one CLI image as rows: each command's comment lines (`# …`, where it runs), its prompt line,
/// its output, and a blank row between commands.
fn cli_rows(captures: &[String], width: u16) -> Vec<Vec<Run>> {
    let mut rows = Vec::new();
    for (i, text) in captures.iter().enumerate() {
        if i > 0 {
            rows.push(Vec::new());
        }
        let mut lines = text.lines().peekable();
        while let Some(note) = lines.next_if(|l| l.starts_with("# ")) {
            rows.push(vec![Run {
                x: 0,
                w: note.chars().count() as u16,
                t: note.into(),
                fg: Some(BAR_INK.into()),
                m: "i".into(),
                ..Run::default()
            }]);
        }
        if let Some(cmd) = lines.next() {
            let cmd = cmd.strip_prefix("$ ").unwrap_or(cmd);
            rows.push(vec![
                Run {
                    x: 0,
                    w: 1,
                    t: "$".into(),
                    fg: Some(DOTS[1].into()),
                    ..Run::default()
                },
                Run {
                    x: 2,
                    w: cmd.chars().count() as u16,
                    t: cmd.into(),
                    fg: Some("#f6f0e4".into()),
                    m: "b".into(),
                    ..Run::default()
                },
            ]);
        }
        let rest: Vec<&str> = lines.collect();
        rows.extend(ansi_rows(&rest.join("\n"), width));
    }
    rows
}

// ───────────────────────────── the run

fn copy_bin(from: &Path, dir: &Path) -> Result<PathBuf> {
    let to = dir.join(from.file_name().context("a binary has a file name")?);
    std::fs::copy(from, &to).with_context(|| format!("cannot copy {} to {}", from.display(), to.display()))?;
    Ok(to)
}

/// The demo repository of the images: under the target dir, or in the temp dir when the checkout is a linked
/// worktree ([`crate::util::demo_dir`]).
fn demo_dir(root: &Path) -> PathBuf {
    crate::util::demo_dir(
        root,
        target_dir(root).join("screenshots").join("demo"),
        "screenshots-demo",
    )
}

/// Every image: file name → SVG.
pub fn render(root: &Path) -> Result<BTreeMap<&'static str, String>> {
    let bin = target_dir(root).join("screenshots").join("bin");
    let work = bin.parent().expect("the screenshots bin has a parent");
    if work.exists() {
        std::fs::remove_dir_all(work).with_context(|| format!("cannot clear {}", work.display()))?;
    }
    std::fs::create_dir_all(&bin).with_context(|| format!("cannot create {}", bin.display()))?;
    // A copy, so that a build may replace the original while this runs (Windows locks a running exe).
    copy_bin(
        &workspace_bin(root, "caster")
            .context("caster is not built: run `cargo build -p caster --bins --locked` first")?,
        &bin,
    )?;

    let mut out = BTreeMap::new();

    let sh = crate::util::sh_program().context("no POSIX sh (Git Bash on Windows) to run the demo script")?;
    let demo = demo_dir(root);
    let o = Command::new(&sh)
        .current_dir(root)
        .arg(DEMO_SCRIPT)
        .arg(&bin)
        .arg(&demo)
        .output()
        .with_context(|| format!("cannot run {DEMO_SCRIPT}"))?;
    if !o.status.success() {
        bail!(
            "{DEMO_SCRIPT} failed:\n{}{}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
    }
    let mut shas = BTreeMap::new();
    let leaks: Vec<String> = [demo.display().to_string(), root.display().to_string()]
        .into_iter()
        .flat_map(|p| [p.clone(), p.replace('\\', "/")])
        .collect();
    for shot in CLI {
        let mut texts = Vec::new();
        for name in shot.captures {
            let path = demo.join("captures").join(format!("{name}.txt"));
            let raw = std::fs::read_to_string(&path).with_context(|| format!("no capture {}", path.display()))?;
            let raw = raw.replace("\r\n", "\n");
            if let Some(p) = leaks.iter().find(|p| raw.contains(p.as_str())) {
                bail!("the capture {name} prints a path of this machine ({p}); change the demo, not the mask");
            }
            texts.push(mask(&raw, &mut shas));
        }
        let widest = texts
            .iter()
            .flat_map(|t| t.lines())
            .map(|l| l.chars().map(char_width).sum::<u16>())
            .max()
            .unwrap_or(0);
        // Two spare cells keep the longest line off the frame's right edge.
        let width = widest.saturating_add(2).clamp(72, 112);
        let rows = cli_rows(&texts, width);
        let grid = Grid {
            name: shot.file.into(),
            width,
            height: rows.len() as u16,
            rows,
        };
        out.insert(shot.file, svg(&grid, shot.title));
    }
    Ok(out)
}

// ───────────────────────────── the app images (docs/design/app.md §6.5)

/// The list of app images and the hashes of their inputs, relative to the root.
pub const APP_SHOTS: &str = "docs/assets/app-shots.json";
/// The fixture's data and page, relative to the root.
const FIXTURE_IPC: &str = "build/app/fixture-ipc.json";
const FIXTURE_DIR: &str = "build/app/fixture";
/// The instant the fixture's own clock reads: after the demo's fixed commit dates (2026-11-10, from 15:20 UTC).
const FIXTURE_NOW: &str = "2026-11-10T18:04:00Z";
/// The day of [`FIXTURE_NOW`].
const FIXTURE_DAY: &str = "2026-11-10";
/// Where the demo directory shows in the fixture's paths.
const FIXTURE_HOME: &str = "D:/demo";
/// A timestamp younger than this when the dump was taken comes from this run, and reads [`FIXTURE_NOW`].
const RUN_HOURS: i64 = 6;

/// `docs/assets/app-shots.json`: the images (each a hash route of the fixture page), the window size, and the
/// SHA-256 of the fixture data and of the fixture page they were rendered from. Later screens add an entry here.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, serde::Serialize)]
pub struct AppShots {
    pub size: (u32, u32),
    pub shots: Vec<AppShot>,
    #[serde(default)]
    pub inputs: AppInputs,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, serde::Serialize)]
pub struct AppShot {
    pub file: String,
    /// The fixture page's hash route: the screen, the theme and the drawer's slice.
    pub route: String,
    /// The window's size for this image when it is not the list's: the launcher's compact window (§11.1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<(u32, u32)>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, serde::Serialize)]
pub struct AppInputs {
    pub fixture_ipc: String,
    pub fixture_build: String,
}

/// Why the app images were not made: no Node, no Edge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AppSkip {
    NoNode,
    NoEdge,
}

impl AppSkip {
    fn reason(&self) -> &'static str {
        match self {
            AppSkip::NoNode => "Node.js not found",
            AppSkip::NoEdge => "Microsoft Edge not found",
        }
    }
}

/// Headless Edge (the Chromium of WebView2): on PATH, else in its default install dirs.
pub fn find_edge() -> Option<PathBuf> {
    let exe = if cfg!(windows) { "msedge.exe" } else { "microsoft-edge" };
    let on_path = std::env::var_os("PATH")
        .into_iter()
        .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .map(|d| d.join(exe));
    let defaults = ["ProgramFiles(x86)", "ProgramFiles"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(|d| PathBuf::from(d).join(r"Microsoft\Edge\Application").join(exe));
    on_path.chain(defaults).find(|p| p.is_file())
}

/// The fixture data made stable, so the same demo gives the same bytes on any day and in any directory: every
/// path under the demo, the repository or this run's raw dir reads [`FIXTURE_HOME`], every timestamp of this run
/// (younger than [`RUN_HOURS`] at `taken`) reads [`FIXTURE_NOW`] and today's date [`FIXTURE_DAY`], the git stamp reads
/// `fixture`, the running lanes' ages read 0 and a gate's duration reads 2m41s. The demo's own fixed commit dates stay.
///
/// The dump runs without a window, so its owner check says "a dev mode without a window"; the page shows the
/// owner check of the app as `caster app` starts it from the owner's terminal.
pub fn stabilize(dump: &serde_json::Value, dirs: &[String], taken: chrono::DateTime<chrono::Utc>) -> serde_json::Value {
    let mut out = stable(dump, dirs, taken);
    if let Some(owner) = out.pointer_mut("/app_info/owner") {
        *owner = serde_json::json!({"acts": true, "reasons": [], "launch": "caster app"});
    }
    if let Some(cli) = out.pointer_mut("/app_info/caster_cli") {
        *cli = serde_json::Value::Null;
    }
    // Diagnostics shows the same owner check, fact by fact, and the plugin tree's hash, which moves with every
    // plugin edit: the page reads as the app started by `caster app` from the owner's terminal, at a fixed tree.
    if let Some(owner) = out.pointer_mut("/diagnostics_get/owner") {
        *owner = serde_json::json!({"acts": true, "reasons": [], "launch": "caster app"});
    }
    if let Some(facts) = out
        .pointer_mut("/diagnostics_get/owner_facts")
        .and_then(serde_json::Value::as_array_mut)
    {
        for fact in facts.iter_mut() {
            let detail = match fact["name"].as_str() {
                Some("agent_markers" | "agent_ancestor") => "none",
                Some("launch") => "caster app",
                _ => {
                    fact["ok"] = serde_json::Value::Bool(true);
                    continue;
                }
            };
            fact["ok"] = serde_json::Value::Bool(true);
            fact["detail"] = serde_json::Value::String(detail.into());
        }
    }
    if let Some(tree) = out.pointer_mut("/diagnostics_get/versions/plugin_tree") {
        *tree = serde_json::Value::String("fixture".into());
    }
    // The launcher's row keys digest this machine's paths: numbered instead, one per row.
    if let Some(rows) = out
        .pointer_mut("/launcher_list/projects")
        .and_then(serde_json::Value::as_array_mut)
    {
        for (i, row) in rows.iter_mut().enumerate() {
            row["key"] = serde_json::Value::String(format!("p{i:016x}"));
        }
    }
    if let Some(list) = out
        .pointer_mut("/launcher_list")
        .and_then(serde_json::Value::as_object_mut)
    {
        list.insert("caster_cli".into(), serde_json::Value::Null);
        // As the owner check above: the launcher of `caster app` from the owner's terminal offers Create and Open.
        list.insert("acts".into(), serde_json::Value::Bool(true));
        list.insert("note".into(), serde_json::Value::String(String::new()));
    }
    out
}

fn stable(dump: &serde_json::Value, dirs: &[String], taken: chrono::DateTime<chrono::Utc>) -> serde_json::Value {
    use serde_json::Value;
    let today: Vec<String> = [taken, chrono::Local::now().with_timezone(&chrono::Utc)]
        .iter()
        .flat_map(|t| {
            [
                t.format("%Y-%m-%d").to_string(),
                t.with_timezone(&chrono::Local).format("%Y-%m-%d").to_string(),
            ]
        })
        .collect();
    let mut forms: Vec<String> = dirs
        .iter()
        .flat_map(|d| {
            let plain = d.strip_prefix(r"\\?\").unwrap_or(d).to_string();
            [
                d.clone(),
                plain.clone(),
                plain.replace('\\', "/"),
                plain.replace('/', "\\"),
            ]
        })
        .filter(|d| !d.is_empty())
        .collect();
    // Longest first, so a path under another is replaced whole.
    forms.sort_by_key(|f| std::cmp::Reverse(f.len()));
    forms.dedup();
    fn walk(v: &Value, key: &str, forms: &[String], today: &[String], taken: chrono::DateTime<chrono::Utc>) -> Value {
        match v {
            Value::String(s) => {
                if let Ok(t) = chrono::DateTime::parse_from_rfc3339(s) {
                    let age = taken - t.with_timezone(&chrono::Utc);
                    if age < chrono::Duration::hours(RUN_HOURS) && age > -chrono::Duration::hours(RUN_HOURS) {
                        return Value::String(FIXTURE_NOW.into());
                    }
                    return v.clone();
                }
                if today.iter().any(|d| d == s) {
                    return Value::String(FIXTURE_DAY.into());
                }
                if key == "stamp" {
                    return Value::String("fixture".into());
                }
                let mut out = s.clone();
                for f in forms {
                    out = out.replace(f.as_str(), FIXTURE_HOME);
                }
                // A path under the demo reads with `/` throughout, whatever this machine's separator.
                if out != *s && out.contains(FIXTURE_HOME) {
                    out = out.replace('\\', "/");
                }
                Value::String(GATE_TIME.replace_all(&out, "${1} 2m41s").into_owned())
            }
            Value::Number(_) if key == "age_min" => Value::from(0),
            Value::Number(_) if key == "seconds" => Value::from(161),
            Value::Array(a) => Value::Array(a.iter().map(|x| walk(x, key, forms, today, taken)).collect()),
            Value::Object(m) => Value::Object(
                m.iter()
                    .map(|(k, x)| (k.clone(), walk(x, k, forms, today, taken)))
                    .collect(),
            ),
            other => other.clone(),
        }
    }
    walk(dump, "", &forms, &today, taken)
}

/// A gate's duration in a detail line (`full 0s`), masked as the CLI images mask it.
static GATE_TIME: std::sync::LazyLock<Regex> = std::sync::LazyLock::new(|| {
    Regex::new(r"\b(full|fast) \d+(?:h\d+m|m\d+s|m|s)\b").expect("the gate pattern compiles")
});

/// The SHA-256 of text, as hex.
fn sha256(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))
}

/// The fixture: the release app's `--dump-ipc` on the demo project (`demo/acme-api`, with the demo's isolated homes
/// and an emptied environment), made stable, then `npm run build:fixture`. Returns the data and the page.
fn fixture(root: &Path, node: &crate::app::Node, exe: &Path, demo: &Path) -> Result<(String, String)> {
    let raw = target_dir(root).join("screenshots").join("app");
    std::fs::create_dir_all(&raw).with_context(|| format!("cannot create {}", raw.display()))?;
    let dumped = raw.join("dump.json");
    let home = demo.join("home");
    // The launcher's list (§11.1): the demo project, a listed project whose folder is gone and a folder that is
    // listed but not set up yet.
    let website = demo.join("website");
    std::fs::create_dir_all(&website).with_context(|| format!("cannot create {}", website.display()))?;
    crate::app::list_demo_projects(demo, &[("billing", &demo.join("billing-api")), ("website", &website)])?;
    let mut cmd = Command::new(exe);
    cmd.current_dir(demo).env_clear();
    for k in [
        "SystemRoot",
        "windir",
        "SystemDrive",
        "ComSpec",
        "PATHEXT",
        "OS",
        "PROCESSOR_ARCHITECTURE",
        "NUMBER_OF_PROCESSORS",
        "ProgramData",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "ProgramW6432",
        "PATH",
    ] {
        if let Some(v) = std::env::var_os(k) {
            cmd.env(k, v);
        }
    }
    cmd.env("HOME", &home)
        .env("USERPROFILE", &home)
        .env("APPDATA", home.join("AppData/Roaming"))
        .env("LOCALAPPDATA", home.join("AppData/Local"))
        .env("TEMP", raw.join("tmp"))
        .env("TMP", raw.join("tmp"))
        .env("CASTER_CONFIG", home.join("caster-user.toml"))
        .env("CLAUDE_CONFIG_DIR", home.join(".claude"))
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .arg("--dump-ipc")
        .arg(&dumped)
        .arg("--feed-from")
        .arg(root.join("fixtures/transcripts/orchestrator.jsonl"))
        .arg("--data-dir")
        .arg(raw.join("app-data"))
        .arg("-C")
        .arg(demo.join("acme-api"));
    let o = output_within(&mut cmd, STEP_WAIT, "caster-app --dump-ipc")?;
    let taken = chrono::Utc::now();
    if !o.status.success() {
        bail!(
            "caster-app --dump-ipc failed: {}",
            String::from_utf8_lossy(&o.stderr).trim()
        );
    }
    let dump: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(&dumped).with_context(|| format!("no dump at {}", dumped.display()))?,
    )
    .context("the dump is not JSON")?;
    let dirs: Vec<String> = [raw.as_path(), demo, root]
        .iter()
        .flat_map(|d| {
            let canon = std::fs::canonicalize(d).unwrap_or_else(|_| d.to_path_buf());
            [d.display().to_string(), canon.display().to_string()]
        })
        .collect();
    let mut text = serde_json::to_string_pretty(&stabilize(&dump, &dirs, taken))?;
    text.push('\n');
    for d in &dirs {
        let plain = d.strip_prefix(r"\\?\").unwrap_or(d);
        if text.contains(plain)
            || text.contains(&plain.replace('\\', "/"))
            || text.contains(&plain.replace('\\', "\\\\"))
        {
            bail!("the fixture data names a path of this machine ({plain}); extend `stabilize`");
        }
    }
    let ipc = root.join(FIXTURE_IPC);
    write_if_changed(&ipc, &text)?;
    let out = root.join(FIXTURE_DIR);
    let st = output_within(
        Command::new(&node.npm)
            .args(["run", "build:fixture"])
            .current_dir(root.join("app"))
            .env("CASTER_FIXTURE_IPC", &ipc)
            .env("CASTER_FIXTURE_OUT", &out),
        STEP_WAIT,
        "npm run build:fixture",
    )?;
    if !st.status.success() {
        bail!(
            "npm run build:fixture failed:\n{}{}",
            String::from_utf8_lossy(&st.stdout),
            String::from_utf8_lossy(&st.stderr)
        );
    }
    let page = std::fs::read_to_string(out.join("index.html")).context("the fixture build wrote no index.html")?;
    Ok((text, page))
}

/// The `file://` URL of the fixture page with a hash route. The path is percent-encoded but for unreserved
/// characters, `/` and a drive's `:`, so a folder named `r&d #2` or `100%` stays part of the path and never becomes
/// the route; a UNC path `\\server\share\…` becomes `file://server/share/…`.
fn page_url(page: &Path, route: &str) -> String {
    let p = std::fs::canonicalize(page).unwrap_or_else(|_| page.to_path_buf());
    let s = p.display().to_string();
    let s = match s.strip_prefix(r"\\?\UNC\") {
        Some(unc) => format!(r"\\{unc}"),
        None => s.strip_prefix(r"\\?\").unwrap_or(&s).to_string(),
    };
    let s = s.replace('\\', "/");
    let mut enc = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/:".contains(&b) {
            enc.push(char::from(b));
        } else {
            let _ = write!(enc, "%{b:02X}");
        }
    }
    if enc.starts_with("//") {
        format!("file:{enc}{route}")
    } else if enc.starts_with('/') {
        format!("file://{enc}{route}")
    } else {
        format!("file:///{enc}{route}")
    }
}

/// How long one step of the app images may take: the dump, the fixture build, one Edge shot.
const STEP_WAIT: std::time::Duration = std::time::Duration::from_secs(180);

/// Runs `cmd` to its end with its output captured, and kills it after `limit`: a hung Edge, dump or build fails with
/// the step's name instead of hanging `cargo xtask screenshots` (and `--check`). The output is read on threads and
/// not awaited past the limit either, since a grandchild (`node` under `npm.cmd`) may hold the pipes open.
fn output_within(cmd: &mut Command, limit: std::time::Duration, step: &str) -> Result<std::process::Output> {
    use std::io::Read;
    use std::process::Stdio;
    use std::sync::mpsc;
    fn drain(r: Option<impl Read + Send + 'static>) -> mpsc::Receiver<Vec<u8>> {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(mut r) = r {
                let _ = r.read_to_end(&mut buf);
            }
            let _ = tx.send(buf);
        });
        rx
    }
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("cannot start {step}"))?;
    let out = drain(child.stdout.take());
    let err = drain(child.stderr.take());
    let started = std::time::Instant::now();
    let status = loop {
        if let Some(st) = child.try_wait().with_context(|| format!("cannot wait for {step}"))? {
            break st;
        }
        if started.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            bail!("{step} did not end within {} s and was stopped", limit.as_secs());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    };
    let rest = || {
        limit
            .saturating_sub(started.elapsed())
            .max(std::time::Duration::from_secs(5))
    };
    Ok(std::process::Output {
        status,
        stdout: out.recv_timeout(rest()).unwrap_or_default(),
        stderr: err.recv_timeout(rest()).unwrap_or_default(),
    })
}

/// One image: headless Edge on the fixture page, with a profile of its own and no background network.
fn shoot(edge: &Path, root: &Path, shots: &AppShots, shot: &AppShot) -> Result<Vec<u8>> {
    let work = target_dir(root).join("screenshots").join("app");
    let png = work.join(&shot.file);
    let _ = std::fs::remove_file(&png);
    let (w, h) = shot.size.unwrap_or(shots.size);
    let mut cmd = Command::new(edge);
    cmd.args([
        "--headless=new",
        "--disable-gpu",
        "--hide-scrollbars",
        "--force-device-scale-factor=1",
        "--no-first-run",
        "--no-default-browser-check",
        "--disable-extensions",
        "--disable-sync",
        "--disable-background-networking",
        "--disable-component-update",
        "--no-pings",
        "--virtual-time-budget=4000",
    ])
    .arg(format!("--user-data-dir={}", work.join("edge-profile").display()))
    .arg(format!("--window-size={w},{h}"))
    .arg(format!("--screenshot={}", png.display()))
    .arg(page_url(&root.join(FIXTURE_DIR).join("index.html"), &shot.route));
    let o = output_within(&mut cmd, STEP_WAIT, &format!("headless Edge for {}", shot.file))?;
    match std::fs::read(&png) {
        Ok(bytes) if !bytes.is_empty() => Ok(bytes),
        _ => bail!(
            "headless Edge wrote no {}: {}",
            shot.file,
            String::from_utf8_lossy(&o.stderr).trim()
        ),
    }
}

/// The app images: rendered and recorded, or with `check` only checked (present, 200 KB or less, inputs current).
/// `exe` is the release app, built before the demo ran.
fn app_images(root: &Path, check: bool, tools: &AppTools, demo: &Path) -> Result<Vec<Finding>> {
    let list_path = root.join(APP_SHOTS);
    let shots: AppShots =
        serde_json::from_str(&std::fs::read_to_string(&list_path).with_context(|| format!("cannot read {APP_SHOTS}"))?)
            .with_context(|| format!("cannot parse {APP_SHOTS}"))?;
    let (ipc, page) = fixture(root, &tools.node, &tools.exe, demo)?;
    let inputs = AppInputs {
        fixture_ipc: sha256(&ipc),
        fixture_build: sha256(&page),
    };
    let dir = root.join(ASSETS_DIR);
    let mut f = Vec::new();
    for shot in &shots.shots {
        let path = dir.join(&shot.file);
        let shown = rel(root, &path);
        if check {
            match std::fs::metadata(&path) {
                Ok(m) if m.len() as usize > MAX_BYTES => {
                    f.push(Finding::file(
                        &shown,
                        "SHOT002",
                        format!("{} KB, more than 200 KB", m.len() / 1024),
                    ));
                }
                Ok(_) => {}
                Err(_) => f.push(Finding::file(
                    &shown,
                    "SHOT001",
                    "missing; run `cargo xtask screenshots`",
                )),
            }
            continue;
        }
        let bytes = shoot(&tools.edge, root, &shots, shot)?;
        if bytes.len() > MAX_BYTES {
            f.push(Finding::file(
                &shown,
                "SHOT002",
                format!("{} KB, more than 200 KB", bytes.len() / 1024),
            ));
        }
        if std::fs::read(&path).ok().as_deref() != Some(bytes.as_slice()) {
            std::fs::write(&path, &bytes).with_context(|| format!("cannot write {}", path.display()))?;
            println!("screenshots: {shown} written");
        }
    }
    if check {
        if shots.inputs != inputs {
            f.push(Finding::file(
                APP_SHOTS,
                "SHOT003",
                "the app screenshots are stale; run `cargo xtask screenshots`",
            ));
        }
    } else {
        let mut next = shots.clone();
        next.inputs = inputs;
        let mut text = serde_json::to_string_pretty(&next)?;
        text.push('\n');
        if write_if_changed(&list_path, &text)? {
            println!("screenshots: {APP_SHOTS} written");
        }
    }
    Ok(f)
}

/// What the app images need: Node, Edge and the release app.
struct AppTools {
    node: crate::app::Node,
    edge: PathBuf,
    exe: PathBuf,
}

/// The app's tools, or why the app images are skipped. Builds the release app (`cargo xtask app build --release`)
/// before the demo runs, so the demo's timestamps are minutes old, not a build's length, when the app reads them.
fn app_tools(root: &Path) -> Result<std::result::Result<AppTools, AppSkip>> {
    let Some(node) = crate::app::node() else {
        return Ok(Err(AppSkip::NoNode));
    };
    let Some(edge) = find_edge() else {
        return Ok(Err(AppSkip::NoEdge));
    };
    let exe = crate::app::build(root, &node, true)?;
    // A copy, so a later build may replace the original while this one runs (Windows locks a running exe).
    let bin = target_dir(root).join("screenshots-app-bin");
    std::fs::create_dir_all(&bin).with_context(|| format!("cannot create {}", bin.display()))?;
    let exe = copy_bin(&exe, &bin)?;
    Ok(Ok(AppTools { node, edge, exe }))
}

fn run_at(root: &Path, args: &ScreenshotsArgs) -> Result<Vec<Finding>> {
    let tools = app_tools(root)?;
    let images = render(root)?;
    let dir = root.join(ASSETS_DIR);
    let mut f = Vec::new();
    for (name, text) in &images {
        let path = dir.join(name);
        let shown = rel(root, &path);
        if text.len() > MAX_BYTES {
            f.push(Finding::file(
                &shown,
                "SHOT002",
                format!("{} KB, more than 200 KB", text.len() / 1024),
            ));
        }
        if args.check {
            match read_optional(&path)? {
                Some(have) if have.replace("\r\n", "\n") == *text => {}
                Some(_) => f.push(Finding::file(
                    &shown,
                    "SHOT001",
                    "differs from a fresh render; run `cargo xtask screenshots`",
                )),
                None => f.push(Finding::file(
                    &shown,
                    "SHOT001",
                    "missing; run `cargo xtask screenshots`",
                )),
            }
        } else if write_if_changed(&path, text)? {
            println!("screenshots: {shown} written");
        }
    }
    match tools {
        Ok(t) => f.extend(app_images(root, args.check, &t, &demo_dir(root))?),
        Err(skip) => println!("screenshots: the app images are skipped: {}", skip.reason()),
    }
    Ok(f)
}

pub fn run(args: &ScreenshotsArgs) -> ExitCode {
    let root = root_or_default(args.root.as_deref());
    let name = if args.check {
        "screenshots --check"
    } else {
        "screenshots"
    };
    match run_at(&root, args) {
        Ok(f) => report(name, f, ASSETS_DIR),
        Err(e) => fail(name, &e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screenshots_ansi_rows_keep_colours_and_columns() {
        let rows = ansi_rows("a\u{1b}[1;31mbc\u{1b}[0m d\u{1b}[38;2;1;2;3me\n\u{1b}[48;5;16m界x", 80);
        assert_eq!(rows.len(), 2);
        let r = &rows[0];
        assert_eq!((r[0].x, r[0].t.as_str(), r[0].fg.as_deref()), (0, "a", None));
        assert_eq!((r[1].x, r[1].t.as_str(), r[1].m.as_str()), (1, "bc", "b"));
        assert_eq!(r[1].fg.as_deref(), Some(ANSI[1]));
        assert_eq!((r[2].x, r[2].t.as_str()), (3, " d"));
        assert_eq!((r[3].x, r[3].fg.as_deref()), (5, Some("#010203")));
        let wide = &rows[1];
        assert_eq!(
            (wide[0].t.as_str(), wide[0].w, wide[0].bg.as_deref()),
            ("界", 2, Some("#000000"))
        );
        assert_eq!((wide[1].x, wide[1].t.as_str()), (2, "x"));
        assert_eq!(ansi_rows("abcdef", 4).len(), 2, "a long line wraps");
    }

    #[test]
    fn screenshots_svg_is_safe_and_draws_frames_as_lines() {
        let grid = Grid {
            name: "t".into(),
            width: 6,
            height: 2,
            rows: vec![
                vec![Run {
                    x: 0,
                    w: 6,
                    t: "╭────╮".into(),
                    fg: Some("#123456".into()),
                    ..Run::default()
                }],
                vec![Run {
                    x: 0,
                    w: 6,
                    t: "│<&> │".into(),
                    bg: Some("#222222".into()),
                    m: "b".into(),
                    ..Run::default()
                }],
            ],
        };
        let s = svg(&grid, "a <title>");
        for banned in ["<script", "foreignObject", "href", "@import", "url("] {
            assert!(!s.contains(banned), "{banned} in {s}");
        }
        assert!(s.contains("&lt;&amp;&gt;"), "text is escaped: {s}");
        assert!(s.contains("stroke=\"#123456\""), "the frame is a stroke: {s}");
        assert!(
            !s.contains('─') && !s.contains('│'),
            "no box character is left as text: {s}"
        );
        assert!(s.contains("M8.4 9H42"), "the top rule is one stroke: {s}");
        assert!(s.contains("fill=\"#222222\""), "the background is a rect: {s}");
        assert!(s.contains("class=\"b\""), "bold is kept: {s}");
    }

    #[test]
    fn screenshots_mask_dates_durations_and_shas() {
        let mut shas = BTreeMap::new();
        let a = mask(
            "at 2026-11-15 22:19 UTC: main at ee45a57 (full 0s); worktree-agent-a1f4c2e9b07d44a51 ee45a57 1228975",
            &mut shas,
        );
        assert!(a.starts_with("at 2026-11-10 14:32 UTC: main at "), "{a}");
        assert!(a.contains("(full 2m41s)"), "{a}");
        assert!(
            a.contains("worktree-agent-a1f4c2e9b07d44a51"),
            "an agent ID is not a SHA: {a}"
        );
        assert!(!a.contains("ee45a57") && !a.contains("1228975"), "{a}");
        let words: Vec<&str> = a.split_whitespace().collect();
        assert_eq!(words[6], words[10], "one SHA, one stand-in: {a}");
        assert_eq!(shas.len(), 2);
        // A coloured SHA is masked like a plain one, with the same stand-in, and the colour stays.
        let c = mask(
            "\u{1b}[2mee45a57\u{1b}[0m \u{1b}[1mW1-SIG\u{1b}[0m at 2026-11-15 22:19 UTC",
            &mut shas,
        );
        assert_eq!(
            c,
            format!(
                "\u{1b}[2m{}\u{1b}[0m \u{1b}[1mW1-SIG\u{1b}[0m at 2026-11-10 14:32 UTC",
                words[6]
            ),
            "{c}"
        );
        assert_eq!(shas.len(), 2);
    }

    #[test]
    fn screenshots_app_fixture_is_stable_and_names_no_local_path() {
        let taken = chrono::DateTime::parse_from_rfc3339("2026-12-01T09:30:00Z")
            .unwrap()
            .with_timezone(&chrono::Utc);
        let dump = serde_json::json!({
            "app_info": {"owner": {"acts": false, "reasons": ["a dev mode without a window"], "launch": "other"},
                         "caster_cli": "0.1.0", "user_config": "C:/work/demo/home/caster-user.toml"},
            "projects_list": {"at": "2026-12-01T09:29:58Z", "projects": [{"repo": "C:/work/demo/acme-api"}]},
            "project_status": {"acme-api": {"stamp": "abc123", "card": {"at": "2026-12-01T09:29:59+00:00",
                "running": [{"age_min": 3}], "gate": {"seconds": 1, "detail": "gate pass for the tree of 7fb656c (full 1s)"}},
                "slices": [{"updated": "2026-11-10T15:27:00Z"}]}},
            "queue_show": {"acme-api": {"date": "2026-12-01", "notes": []}},
        });
        let dirs = vec![r"C:\work\demo".to_string()];
        let a = stabilize(&dump, &dirs, taken);
        let later = taken + chrono::Duration::minutes(3);
        let mut dump_later = dump.clone();
        dump_later["projects_list"]["at"] = serde_json::json!("2026-12-01T09:32:58Z");
        assert_eq!(
            a,
            stabilize(&dump_later, &dirs, later),
            "another run of the demo gives the same bytes"
        );
        let text = a.to_string();
        assert!(!text.contains("work"), "{text}");
        assert_eq!(a["app_info"]["user_config"], "D:/demo/home/caster-user.toml");
        assert_eq!(a["projects_list"]["projects"][0]["repo"], "D:/demo/acme-api");
        assert_eq!(a["projects_list"]["at"], FIXTURE_NOW);
        assert_eq!(a["project_status"]["acme-api"]["card"]["at"], FIXTURE_NOW);
        assert_eq!(a["project_status"]["acme-api"]["stamp"], "fixture");
        assert_eq!(a["project_status"]["acme-api"]["card"]["running"][0]["age_min"], 0);
        assert_eq!(a["project_status"]["acme-api"]["card"]["gate"]["seconds"], 161);
        assert_eq!(
            a["project_status"]["acme-api"]["card"]["gate"]["detail"],
            "gate pass for the tree of 7fb656c (full 2m41s)"
        );
        assert_eq!(
            a["project_status"]["acme-api"]["slices"][0]["updated"], "2026-11-10T15:27:00Z",
            "the demo's fixed commit dates stay"
        );
        assert_eq!(a["queue_show"]["acme-api"]["date"], FIXTURE_DAY);
        assert_eq!(
            a["app_info"]["owner"]["acts"], true,
            "the page shows the app as `caster app` starts it"
        );
        assert!(a["app_info"]["caster_cli"].is_null());
    }

    #[test]
    fn screenshots_app_shots_list_the_d2_images() {
        let root = crate::util::workspace_root();
        let shots: AppShots = serde_json::from_str(&std::fs::read_to_string(root.join(APP_SHOTS)).unwrap())
            .expect("app-shots.json parses");
        assert_eq!(shots.size, (1280, 800));
        let files: Vec<&str> = shots.shots.iter().map(|s| s.file.as_str()).collect();
        for want in [
            "app-launcher.png",
            "app-setup.png",
            "app-project.png",
            "app-needs.png",
            "app-work.png",
            "app-budget-light.png",
            "app-agents.png",
            "app-diagnostics.png",
        ] {
            assert!(files.contains(&want), "{want} in {files:?}");
        }
        assert!(
            !files.contains(&"app-session.png"),
            "Agents took the Session screen's place (brief E4)"
        );
        assert!(
            !files.contains(&"app-projects.png"),
            "the multi-project screen is gone (§11.4)"
        );
        let launcher = shots.shots.iter().find(|s| s.file == "app-launcher.png").unwrap();
        assert_eq!(launcher.size, Some((900, 600)), "the launcher's compact window");
        for s in &shots.shots {
            assert!(s.route.starts_with("#/"), "{}", s.route);
            assert!(s.file.starts_with("app-") && s.file.ends_with(".png"), "{}", s.file);
            let len = std::fs::metadata(root.join(ASSETS_DIR).join(&s.file))
                .map(|m| m.len())
                .unwrap_or(0);
            assert!(len > 0 && len as usize <= MAX_BYTES, "{}: {len} bytes", s.file);
        }
        assert_eq!(
            shots.inputs.fixture_ipc.len(),
            64,
            "the fixture data's hash is recorded"
        );
        assert_eq!(
            shots.inputs.fixture_build.len(),
            64,
            "the fixture page's hash is recorded"
        );
        assert!(
            page_url(Path::new("C:/a b/index.html"), "#/needs?theme=dark")
                .ends_with("a%20b/index.html#/needs?theme=dark")
        );
    }

    #[test]
    fn screenshots_page_url_keeps_odd_folder_names_in_the_path() {
        assert_eq!(
            page_url(Path::new("Z:/no such/r&d #2/100%/index.html"), "#/work"),
            "file:///Z:/no%20such/r%26d%20%232/100%25/index.html#/work"
        );
        if cfg!(windows) {
            assert_eq!(
                page_url(Path::new(r"\\no-such-server\share\x\index.html"), "#/needs"),
                "file://no-such-server/share/x/index.html#/needs"
            );
        }
    }

    #[test]
    fn screenshots_fixture_paths_read_with_forward_slashes() {
        let taken = chrono::Utc::now();
        let dump = serde_json::json!({
            "app_info": {"user_config": r"C:\work\demo\home\caster-user.toml"},
            "lanes": ["C:/work/demo/lanes/x", r"a\b is not a path under the demo"],
        });
        let a = stabilize(&dump, &[r"C:\work\demo".to_string()], taken);
        assert_eq!(a["app_info"]["user_config"], "D:/demo/home/caster-user.toml");
        assert_eq!(a["lanes"][0], "D:/demo/lanes/x");
        assert_eq!(a["lanes"][1], r"a\b is not a path under the demo");
    }

    #[test]
    fn screenshots_diagnostics_read_as_the_owners_app_in_any_run_dir() {
        let taken = chrono::Utc::now();
        let raw = r"C:\work\repo\target\screenshots\app";
        let dump = serde_json::json!({
            "diagnostics_get": {
                "versions": {"app": "0.1.0", "plugin_tree": "5a29b6ca"},
                "paths": {"data_dir": format!(r"{raw}\app-data")},
                "owner": {"acts": false, "reasons": ["an agent host among the app's ancestors: claude"], "launch": "other"},
                "owner_facts": [
                    {"name": "agent_ancestor", "ok": false, "detail": "claude"},
                    {"name": "confined", "ok": false, "detail": "confined"},
                    {"name": "launch", "ok": false, "detail": "a dev mode without a window"},
                ],
            },
        });
        let a = stabilize(&dump, &[raw.to_string(), r"C:\work\repo".to_string()], taken);
        let d = &a["diagnostics_get"];
        assert_eq!(d["paths"]["data_dir"], "D:/demo/app-data");
        assert_eq!(d["owner"]["acts"], true);
        assert_eq!(d["owner"]["launch"], "caster app");
        assert_eq!(d["versions"]["plugin_tree"], "fixture");
        assert!(d["owner_facts"].as_array().unwrap().iter().all(|f| f["ok"] == true));
        assert_eq!(d["owner_facts"][0]["detail"], "none");
        assert_eq!(d["owner_facts"][2]["detail"], "caster app");
    }

    #[test]
    fn screenshots_steps_are_stopped_after_their_time() {
        let shell = |line: &str| {
            let mut c = if cfg!(windows) {
                let mut c = Command::new("cmd");
                c.arg("/C");
                c
            } else {
                let mut c = Command::new("sh");
                c.arg("-c");
                c
            };
            c.arg(line);
            c
        };
        let slow = if cfg!(windows) {
            "ping -n 30 127.0.0.1 >NUL"
        } else {
            "sleep 30"
        };
        let started = std::time::Instant::now();
        let e = output_within(&mut shell(slow), std::time::Duration::from_secs(1), "a slow step").unwrap_err();
        assert!(e.to_string().contains("a slow step did not end within 1 s"), "{e}");
        assert!(
            started.elapsed() < std::time::Duration::from_secs(20),
            "{:?}",
            started.elapsed()
        );
        let o = output_within(
            &mut shell("echo hi"),
            std::time::Duration::from_secs(30),
            "a quick step",
        )
        .unwrap();
        assert!(o.status.success() && String::from_utf8_lossy(&o.stdout).contains("hi"));
    }
}
