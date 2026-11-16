//! `xtask screenshots`: the README's images, drawn from real renders (never by hand).
//!
//! | Image | Source |
//! |---|---|
//! | `cockpit*.svg` | `caster-cockpit --demo W H --cells`: the real views drawn into a ratatui buffer from the built-in demo project, every cell with its colours and modifiers |
//! | `cli-*.svg` | `scripts/screenshots-demo.sh`: the real `caster` binary driven through the loop in a demo repository with an isolated home, its output captured |
//!
//! Both become one cell grid and one SVG look: a dark terminal window with a title bar, a monospace font stack,
//! background rectangles, text runs with their fills, and box-drawing characters drawn as lines so that frames
//! join at any font. The SVGs carry no script, no `foreignObject`, no external font and no link.
//!
//! The CLI output varies with the day and the run (commit SHAs, the clock, the gate's duration); those are masked
//! with fixed values, and SHAs keep their identity (one real SHA, one stand-in). `--check` writes nothing and fails
//! when a committed image is missing or differs from a fresh render (SHOT001), or is larger than 200 KB (SHOT002).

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

/// One cockpit image: the file, the state of `--demo` it shows, the size it is drawn at, and its title.
struct CockpitShot {
    file: &'static str,
    state: &'static str,
    size: (u16, u16),
    title: &'static str,
}

const COCKPIT: &[CockpitShot] = &[
    CockpitShot {
        file: "cockpit.svg",
        state: "a question focused",
        size: (120, 36),
        title: "caster cockpit · acme-api",
    },
    CockpitShot {
        file: "cockpit-conversation.svg",
        state: "the conversation",
        size: (120, 36),
        title: "caster cockpit · the orchestrator",
    },
    CockpitShot {
        file: "cockpit-map.svg",
        state: "the work map",
        size: (120, 20),
        title: "caster cockpit · the work map",
    },
];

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

/// A screen of runs: the `caster.cells/1` document of `caster-cockpit --demo --cells`, or captured text.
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

/// Every image: file name → SVG.
pub fn render(root: &Path) -> Result<BTreeMap<&'static str, String>> {
    let need = |name: &str| {
        workspace_bin(root, name).with_context(|| {
            format!("{name} is not built: run `cargo build -p caster -p caster-cockpit --bins --locked` first")
        })
    };
    let work = target_dir(root).join("screenshots");
    let bin = work.join("bin");
    if work.exists() {
        std::fs::remove_dir_all(&work).with_context(|| format!("cannot clear {}", work.display()))?;
    }
    std::fs::create_dir_all(&bin).with_context(|| format!("cannot create {}", bin.display()))?;
    // Copies, so that a build may replace the originals while these run (Windows locks a running exe).
    let cockpit = copy_bin(&need("caster-cockpit")?, &bin)?;
    copy_bin(&need("caster")?, &bin)?;

    let mut out = BTreeMap::new();
    let mut by_size: BTreeMap<(u16, u16), Vec<Grid>> = BTreeMap::new();
    for shot in COCKPIT {
        let grids = match by_size.entry(shot.size) {
            std::collections::btree_map::Entry::Occupied(e) => e.into_mut(),
            std::collections::btree_map::Entry::Vacant(e) => {
                let (w, h) = shot.size;
                let o = Command::new(&cockpit)
                    .args(["--demo", &w.to_string(), &h.to_string(), "--cells"])
                    .output()
                    .with_context(|| format!("cannot run {}", cockpit.display()))?;
                if !o.status.success() {
                    bail!(
                        "caster-cockpit --demo failed: {}",
                        String::from_utf8_lossy(&o.stderr).trim()
                    );
                }
                let grids: Vec<Grid> =
                    serde_json::from_slice(&o.stdout).context("the --cells output is not cells JSON")?;
                e.insert(grids)
            }
        };
        let grid = grids
            .iter()
            .find(|g| g.name == shot.state)
            .with_context(|| format!("the demo draws no state {:?}", shot.state))?;
        out.insert(shot.file, svg(grid, shot.title));
    }

    let sh = crate::util::sh_program().context("no POSIX sh (Git Bash on Windows) to run the demo script")?;
    let demo = work.join("demo");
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

fn run_at(root: &Path, args: &ScreenshotsArgs) -> Result<Vec<Finding>> {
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
}
