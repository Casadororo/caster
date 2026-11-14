//! The frame: the layout for the terminal's size, the header, the command line and the key bar, the overlays, and
//! the small widgets the parts share (headings, cards, label/value rows, key hints, durations).
//!
//! 160x45: header · blank · [orchestrator 94 | 3 | rail 60] · blank · command line · keys. The rail stacks NEEDS YOU
//! (what is left), WORK (9 rows) and BUDGET (9 rows). 120x36: [orchestrator 68 | 3 | rail 47], the rail folded (the
//! card and a count; stage counts and open slices; one line per gauge). Under 100 columns the rail goes and focus
//! shows one part at a time; under 42 rows the rail folds; under 22 it keeps NEEDS YOU only.

use super::canvas::*;
use super::theme::*;
use super::{App, Mode, Overlay, Pane, Zoom, orch, rail, zoom};
use crate::derive::AskKind;
use chrono::{DateTime, Local, Utc};
use ratatui::Frame;
use ratatui::layout::Rect;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct R {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RailMode {
    Full,
    Folded,
    NeedsOnly,
}

#[derive(Clone, Copy, Debug)]
pub struct Rail {
    pub mode: RailMode,
    pub needs: R,
    pub needs_head: i32,
    pub work: R,
    pub work_head: i32,
    pub budget: R,
    pub budget_head: i32,
}

#[derive(Clone, Copy, Debug)]
pub struct Lay {
    pub w: i32,
    pub h: i32,
    pub top: i32,
    pub bot: i32,
    pub cmd_y: i32,
    pub foot_y: i32,
    /// The whole left column (the embedded session opens here).
    pub left: R,
    /// The column of the faint divider (the conversation's scrollbar).
    pub div: Option<i32>,
    pub rail: Option<Rail>,
    /// A zoomed part: heading on its first row, content from its third.
    pub body: R,
}

pub fn layout(w: i32, h: i32) -> Lay {
    let roomy = h >= 12;
    let (top, bot) = if roomy { (2, h - 4) } else { (1, h - 3) };
    let (cmd_y, foot_y) = (h - 2, h - 1);
    // columns: (left margin, orchestrator width, rail width)
    let cols = if w >= 150 {
        let rw = (w - 100).clamp(56, 76);
        Some((2, w - 2 - 3 - 1 - rw, rw))
    } else if w >= 100 {
        let ow = (w - 52).min(94);
        Some((1, ow, w - 1 - ow - 3 - 1))
    } else {
        None
    };
    let body = R {
        x: if w >= 100 { 2 } else { 1 },
        y: top,
        w: (w - if w >= 100 { 4 } else { 2 }).max(0),
        h: (bot - top + 1).max(0),
    };
    let (ox, ow, rail) = match cols {
        None => (1, (w - 2).max(0), None),
        Some((ox, ow, rw)) => {
            let rx = ox + ow + 3;
            let mode = if h >= 42 && rw >= 56 {
                RailMode::Full
            } else if h >= 22 {
                RailMode::Folded
            } else {
                RailMode::NeedsOnly
            };
            let r = |y, h| R { x: rx, y, w: rw, h };
            let rail = match mode {
                RailMode::NeedsOnly => Rail {
                    mode,
                    needs: r(top + 2, (bot - top - 1).max(0)),
                    needs_head: top,
                    work: R::default(),
                    work_head: -1,
                    budget: R::default(),
                    budget_head: -1,
                },
                _ => {
                    let (bud_c, work_c, pad) = if mode == RailMode::Full { (9, 9, 1) } else { (3, 4, 0) };
                    let bud_y = bot - bud_c + 1;
                    let bud_head = bud_y - 1 - pad;
                    let work_y = bud_head - 1 - work_c;
                    let work_head = work_y - 1 - pad;
                    Rail {
                        mode,
                        needs: r(top + 2, (work_head - 1 - (top + 2)).max(0)),
                        needs_head: top,
                        work: r(work_y, work_c),
                        work_head,
                        budget: r(bud_y, bud_c),
                        budget_head: bud_head,
                    }
                }
            };
            (ox, ow, Some(rail))
        }
    };
    Lay {
        w,
        h,
        top,
        bot,
        cmd_y,
        foot_y,
        left: R {
            x: ox,
            y: top,
            w: ow,
            h: (bot - top + 1).max(0),
        },
        div: rail.map(|_| ox + ow + 1),
        rail,
        body,
    }
}

// ───────────────────────────── time in words

/// "45s", "21m", "4h 01m", "1d 2h".
pub fn dur(secs: i64) -> String {
    let s = secs.max(0);
    if s < 60 {
        return format!("{s}s");
    }
    let m = s / 60;
    if m < 60 {
        return format!("{m}m");
    }
    let h = m / 60;
    if h < 24 {
        return format!("{h}h {:02}m", m % 60);
    }
    format!("{}d {}h", h / 24, h % 24)
}

/// "4:07", "1:02:03".
pub fn clk(secs: i64) -> String {
    let s = secs.max(0);
    let (h, m) = (s / 3600, (s / 60) % 60);
    if h > 0 {
        format!("{h}:{m:02}:{:02}", s % 60)
    } else {
        format!("{m}:{:02}", s % 60)
    }
}

pub fn since(app: &App, t: Option<DateTime<Utc>>) -> i64 {
    t.map_or(0, |t| (app.now - t).num_seconds())
}

/// "today 14:26", "yesterday 16:05", "Fri 15:13".
pub fn when(app: &App, t: Option<DateTime<Utc>>) -> String {
    let Some(t) = t else { return String::new() };
    let l = t.with_timezone(&Local);
    let today = app.now.with_timezone(&Local).date_naive();
    let day = if l.date_naive() == today {
        "today".to_string()
    } else if Some(l.date_naive()) == today.pred_opt() {
        "yesterday".to_string()
    } else {
        l.format("%a").to_string()
    };
    format!("{day} {}", l.format("%H:%M"))
}

pub fn spin(app: &App, off: u64) -> &'static str {
    SPIN[((app.tick / 100 + off) % SPIN.len() as u64) as usize]
}

/// 0..=1, a slow sine for the waiting dot.
pub fn pulse(app: &App, period_ms: f64) -> f64 {
    0.5 + 0.5 * (app.tick as f64 / period_ms * std::f64::consts::TAU).sin()
}

// ───────────────────────────── shared widgets

/// A pane heading: spaced capitals (amber when focused), extra segments, something on the right if it fits.
#[allow(clippy::too_many_arguments)] // drawing primitives: a place, a size, and what to draw
pub fn heading(c: &mut Canvas, x: i32, y: i32, w: i32, label: &str, f: bool, extra: &[Seg], right: &[Seg]) {
    let mut cx = c.text(x, y, &spaced(label), st(if f { AMBER } else { DIM }).b());
    if !extra.is_empty() {
        cx = c.segs(cx + 3, y, extra, (x + w - cx - 3).max(0) as usize);
    }
    let rl = segs_width(right) as i32;
    if rl > 0 && x + w - rl > cx + 2 {
        c.segs(x + w - rl, y, right, rl as usize);
    }
}

/// A rail heading: spaced capitals, extra segments, a faint rule, something on the right.
#[allow(clippy::too_many_arguments)] // drawing primitives: a place, a size, and what to draw
pub fn rail_heading(c: &mut Canvas, x: i32, y: i32, w: i32, label: &str, f: bool, extra: &[Seg], right: &[Seg]) {
    let mut cx = c.text_max(
        x,
        y,
        &spaced(label),
        st(if f { AMBER } else { DIM }).b(),
        w.max(0) as usize,
    );
    if !extra.is_empty() {
        cx = c.segs(cx + 3, y, extra, (x + w - cx - 3).max(0) as usize);
    }
    let mut rl = segs_width(right) as i32;
    if rl > 0 && cx + 4 + rl > x + w {
        rl = 0;
    }
    let end = x + w - if rl > 0 { rl + 2 } else { 0 };
    if end - cx > 4 {
        c.hline(cx + 2, y, end - cx - 2, "─", st(LINE));
    }
    if rl > 0 {
        c.segs(x + w - rl, y, right, rl as usize);
    }
}

/// A rounded card on a raised background (amber border when its part has focus); returns the inside, 2 columns in.
pub fn card(c: &mut Canvas, r: R, title: &[Seg], right: &[Seg], f: bool) -> R {
    let bc = st(if f { AMBER } else { GHOST });
    c.fill(r.x, r.y, r.w, r.h, RAISE);
    frame(c, r, bc);
    let mut cx = r.x + 2;
    if !title.is_empty() {
        let mut t = vec![seg(" ", bc)];
        t.extend_from_slice(title);
        t.push(seg(" ", bc));
        cx = c.segs(cx, r.y, &t, (r.w - 6).max(0) as usize);
    }
    let rl = segs_width(right) as i32;
    if rl > 0 && cx + rl + 5 < r.x + r.w {
        let mut t = vec![seg(" ", bc)];
        t.extend_from_slice(right);
        t.push(seg(" ", bc));
        c.segs(r.x + r.w - 4 - rl, r.y, &t, usize::MAX);
    }
    R {
        x: r.x + 2,
        y: r.y + 1,
        w: (r.w - 4).max(0),
        h: (r.h - 2).max(0),
    }
}

/// A rounded box with a title; returns the inside, 1 column in.
pub fn boxed(c: &mut Canvas, r: R, title: &str, right: &str, f: bool, bg: ratatui::style::Color) -> R {
    c.fill(r.x, r.y, r.w, r.h, bg);
    frame(c, r, st(if f { AMBER } else { GHOST }));
    if !title.is_empty() {
        c.text_max(
            r.x + 2,
            r.y,
            &format!(" {title} "),
            st(if f { AMBER } else { DIM }).b(),
            (r.w - 4).max(0) as usize,
        );
    }
    if !right.is_empty() && width(title) as i32 + width(right) as i32 + 10 < r.w {
        c.rtext(r.x + r.w - 2, r.y, &format!(" {right} "), st(FAINT));
    }
    R {
        x: r.x + 1,
        y: r.y + 1,
        w: (r.w - 2).max(0),
        h: (r.h - 2).max(0),
    }
}

fn frame(c: &mut Canvas, r: R, bc: St) {
    if r.w < 2 || r.h < 2 {
        return;
    }
    c.put(r.x, r.y, "╭", bc);
    c.put(r.x + r.w - 1, r.y, "╮", bc);
    c.put(r.x, r.y + r.h - 1, "╰", bc);
    c.put(r.x + r.w - 1, r.y + r.h - 1, "╯", bc);
    c.hline(r.x + 1, r.y, r.w - 2, "─", bc);
    c.hline(r.x + 1, r.y + r.h - 1, r.w - 2, "─", bc);
    c.vline(r.x, r.y + 1, r.h - 2, "│", bc);
    c.vline(r.x + r.w - 1, r.y + 1, r.h - 2, "│", bc);
}

/// A label column (right-aligned, faint) and a wrapped value; returns the next row.
#[allow(clippy::too_many_arguments)] // drawing primitives: a place, a size, and what to draw
pub fn kv(c: &mut Canvas, x: i32, y: i32, lw: i32, w: i32, label: &str, value: &[Seg], ymax: i32) -> i32 {
    let vw = (w - lw).max(1) as usize;
    let mut yy = y;
    for (i, l) in wrap_segs(value, vw, vw).into_iter().enumerate() {
        if yy >= ymax {
            break;
        }
        if i == 0 {
            c.rtext(x + lw - 2, yy, label, st(FAINT));
        }
        c.segs(x + lw, yy, &l, vw);
        yy += 1;
    }
    if yy == y && y < ymax {
        c.rtext(x + lw - 2, yy, label, st(FAINT));
        yy += 1;
    }
    yy
}

/// "g reply go     Enter the session     z all of it", tighter (and short labels) when narrow.
pub fn key_hints(keys: &[(&str, &str, &str)], w: usize) -> Vec<Seg> {
    let mk = |gap: &str, short: bool| {
        let mut s = Vec::new();
        for (i, (k, l, sh)) in keys.iter().enumerate() {
            let label = if short && !sh.is_empty() { sh } else { l };
            s.push(seg(*k, st(AMBER).b()));
            s.push(seg(
                format!(" {label}{}", if i + 1 < keys.len() { gap } else { "" }),
                st(DIM),
            ));
        }
        s
    };
    for (gap, short) in [("     ", false), ("   ", false), ("   ", true), ("  ", true)] {
        let s = mk(gap, short);
        if segs_width(&s) <= w {
            return s;
        }
    }
    mk("  ", true)
}

// ───────────────────────────── the orchestrator's state

pub struct Status {
    pub glyph: String,
    pub label: String,
    pub color: ratatui::style::Color,
    pub tm: String,
    pub you: bool,
}

pub fn orch_status(app: &App) -> Status {
    let mk = |g: &str, l: String, c, tm: String, you| Status {
        glyph: g.into(),
        label: l,
        color: c,
        tm,
        you,
    };
    let Some(o) = app.snap.orchestrator.as_ref() else {
        return mk("○", "not found".into(), DIM, String::new(), false);
    };
    let n = o.working.len() + app.snap.runs.iter().filter(|k| k.running).count();
    if o.job.busy {
        let t = o
            .turn_since
            .map(|t| format!("turn {}", clk(since(app, Some(t)))))
            .unwrap_or_default();
        mk(spin(app, 0), "working".into(), AMBER, t, false)
    } else if o.job.needs_input() {
        mk("●", "waiting for you".into(), YOU, dur(since(app, o.job.updated)), true)
    } else if n > 0 {
        let label = format!("{n} agent{} at work", if n == 1 { "" } else { "s" });
        let t = o.working.iter().filter_map(|a| a.started).min();
        mk("◌", label, TEXT, format!("since {}", super::convo::hm(t)), false)
    } else if o.job.live {
        mk(
            "○",
            "idle".into(),
            DIM,
            dur(since(app, o.last.or(o.job.updated))),
            false,
        )
    } else {
        mk("○", "off".into(), DIM, String::new(), false)
    }
}

// ───────────────────────────── the frame

/// Draws the frame; returns the size (rows, cols) for an embedded Claude pane.
pub fn draw(f: &mut Frame, app: &mut App) -> (u16, u16) {
    let area = f.area();
    let lay = layout(area.width as i32, area.height as i32);
    let mut cursor = None;
    let pane_rect = if lay.rail.is_some() { lay.left } else { lay.body };
    {
        let mut c = Canvas::new(f.buffer_mut());
        c.fill(0, 0, lay.w, lay.h, BG);
        header(&mut c, app, &lay);
        if let Some(e) = &app.embed {
            let inner = boxed(
                &mut c,
                pane_rect,
                &e.title,
                "keys go to Claude Code · Ctrl+] or F12 leaves",
                true,
                BG,
            );
            if inner.w > 0 && inner.h > 0 {
                let r = Rect::new(inner.x as u16, inner.y as u16, inner.w as u16, inner.h as u16);
                cursor = e.draw(r.intersection(c.area), c.buf);
            }
            if let Some(rl) = lay.rail {
                rail::draw(&mut c, app, rl);
            }
        } else {
            match app.zoom {
                Some(Zoom::Convo) => orch::draw(&mut c, app, lay.body, true),
                Some(Zoom::Reader) => zoom::reader(&mut c, app, lay.body),
                Some(Zoom::Map) => zoom::map(&mut c, app, lay.body),
                None => match lay.rail {
                    Some(rl) => {
                        if let Some(dx) = lay.div {
                            c.vline(dx, lay.top, lay.bot - lay.top + 1, "│", st(LINE));
                        }
                        orch::draw(&mut c, app, lay.left, false);
                        rail::draw(&mut c, app, rl);
                    }
                    None if app.focus == Pane::Orch => orch::draw(&mut c, app, lay.left, false),
                    None => rail::alone(&mut c, app, lay.left),
                },
            }
        }
        command_line(&mut c, app, &lay);
        key_bar(&mut c, app, &lay);
        match app.overlay {
            Some(Overlay::Help) => help(&mut c, &lay),
            Some(Overlay::Notes) => notes(&mut c, app, &lay),
            None => {}
        }
    }
    if let Some((x, y)) = cursor {
        f.set_cursor_position((x, y));
    }
    let inner_h = (pane_rect.h - 2).max(1) as u16;
    let inner_w = (pane_rect.w - 2).max(1) as u16;
    (inner_h, inner_w)
}

fn header(c: &mut Canvas, app: &App, lay: &Lay) {
    let w = lay.w;
    let mut x = c.text(2, 0, "◆", st(AMBER).b());
    x = c.text(x + 1, 0, "cockpit", st(BRIGHT).b());
    x = c.text(x + 3, 0, &app.cfg.project, st(TEXT));
    if !app.cfg.milestone.is_empty() {
        x = c.text(x, 0, &format!(" → {}", app.cfg.milestone), st(DIM));
    }
    let s = orch_status(app);
    let gc = if s.you {
        mix(YOU_DIM, YOU, pulse(app, 2000.0))
    } else {
        s.color
    };
    let mid = [
        seg(format!("{} ", s.glyph), st(gc).b()),
        seg(format!("orchestrator {}", s.label), st(s.color)),
        seg(format!("  {}", s.tm), st(DIM)),
    ];
    let l = app.now.with_timezone(&Local);
    let mut right = Vec::new();
    if let Some(at) = rail::five_hour_alarm(app) {
        right.push(seg(format!(" {at} "), st(BG).on(RED).b()));
        right.push(seg("    ", st(DIM)));
    }
    let n = app.cock.need_count();
    if n > 0 {
        right.push(seg(format!(" {n} need you "), st(YOU_INK).on(YOU_BG).b()));
        right.push(seg("    ", st(DIM)));
    }
    right.push(seg(l.format("%a %d %b  %H:%M:%S").to_string(), st(DIM)));
    if w < 100 {
        right.retain(|s| !s.0.contains(':') || s.0.contains("need"));
    }
    let rl = segs_width(&right) as i32;
    if x + 2 + rl <= w - 2 {
        c.segs(w - 2 - rl, 0, &right, rl as usize);
    }
    // Narrow: the state without "orchestrator", then without its time, rather than not at all.
    let short = [mid[0].clone(), seg(s.label.clone(), st(s.color)), mid[2].clone()];
    for m in [&mid[..], &short[..], &short[..2]] {
        let ml = segs_width(m) as i32;
        let mx = (x + 4).max((w - ml) / 2 - if w >= 140 { 4 } else { 8 });
        if mx + ml < w - 2 - rl - 2 {
            c.segs(mx, 0, m, ml as usize);
            break;
        }
    }
}

fn command_line(c: &mut Canvas, app: &App, lay: &Lay) {
    let y = lay.cmd_y;
    if y <= 0 {
        return;
    }
    let w = (lay.w - 4).max(0) as usize;
    match &app.mode {
        Mode::Confirm { text } => {
            let t = text.split_whitespace().collect::<Vec<_>>().join(" ");
            let tail = [
                seg("» into Claude's input? ", st(TEXT)),
                seg("y", st(AMBER).b()),
                seg(" / ", st(FAINT)),
                seg("n", st(AMBER).b()),
                seg("   nothing is sent: Enter inside Claude sends it", st(FAINT)),
            ];
            let room = w.saturating_sub(segs_width(&tail) + 8).max(8);
            let line = [
                vec![seg("paste «", st(TEXT)), seg(fit(&t, room), st(YOU_INK))],
                tail.to_vec(),
            ]
            .concat();
            c.segs(2, y, &line, w);
        }
        Mode::ConfirmHold { reason } => {
            let what = match reason {
                Some(r) => format!("write a hold ({}) to the ledger? ", fit(r, w.saturating_sub(60).max(8))),
                None => "write a hold to the ledger? ".to_string(),
            };
            let line = [
                seg(what, st(TEXT)),
                seg("y", st(AMBER).b()),
                seg(" / ", st(FAINT)),
                seg("n", st(AMBER).b()),
                seg("   an owner act from this key; go lifts it", st(FAINT)),
            ];
            c.segs(2, y, &line, w);
        }
        Mode::Typing { buf, answer, picks } => {
            let mut line = match answer {
                Some(n) => vec![seg(format!("answer Q{n} › "), st(YOU).b())],
                None => vec![seg(": ", st(AMBER).b())],
            };
            if let Some(q) = answer.and_then(|n| app.cock.question(n)) {
                for p in picks {
                    let short = q
                        .parsed
                        .items
                        .iter()
                        .find(|i| &i.k == p)
                        .map(|i| i.short.clone())
                        .unwrap_or_default();
                    line.push(seg(format!("{p} {} ", fit(&short, 24)), st(YOU_INK).on(YOU_BG)));
                    line.push(seg(" ", st(TEXT)));
                }
            }
            line.push(seg(buf.clone(), st(BRIGHT)));
            line.push(seg("█", st(AMBER)));
            let used = c.segs(2, y, &line, w);
            if let Some(q) = answer.and_then(|n| app.cock.question(n))
                && picks.is_empty()
                && buf.is_empty()
            {
                let hint: Vec<String> = q
                    .parsed
                    .items
                    .iter()
                    .map(|i| format!("{} {}", i.k, fit(&i.short, 22)))
                    .collect();
                let hint = format!("  a number picks: {}", hint.join(" · "));
                c.text_max(used + 1, y, &hint, st(FAINT), (lay.w - 2 - used - 1).max(0) as usize);
            }
        }
        Mode::Normal => {
            let ph = ": reply to the orchestrator, or a command";
            let status = &app.status;
            if status.is_empty() {
                c.text_max(2, y, ph, st(FAINT), w);
            } else if width(ph) + width(status) + 6 <= w {
                c.text(2, y, ph, st(FAINT));
                c.rtext(lay.w - 2, y, status, st(TEXT));
            } else {
                c.text_max(2, y, status, st(TEXT), w);
            }
        }
    }
}

/// The keys of the focused part (or the zoom), for the key bar.
fn part_keys(app: &App) -> Vec<(&'static str, &'static str, &'static str)> {
    match app.zoom {
        Some(Zoom::Map) => return vec![("←→↑↓", "move", ""), ("Esc", "back", "")],
        Some(Zoom::Convo) => {
            return vec![
                ("↑↓", "scroll", ""),
                ("t", "every tool", "tools"),
                ("Enter", "the session", "session"),
                ("Esc", "back", ""),
            ];
        }
        Some(Zoom::Reader) => {
            let mut k = vec![("↑↓", "scroll", ""), ("←→", "the next ask", "next")];
            match app.cur_ask().map(|a| a.kind) {
                Some(AskKind::Question(n)) => {
                    k.push(("a", "answer", ""));
                    if app.cock.question(n).is_some_and(|q| q.has_defaults()) {
                        k.push(("d", "defaults", ""));
                    }
                }
                Some(AskKind::SignOff) if app.cur_ask().is_some_and(|a| a.gate.is_some()) => {
                    k.push(("s", "sign off", ""));
                }
                Some(AskKind::Go) => k.push(("g", "go", "")),
                _ => {}
            }
            k.push(("Esc", "back", ""));
            return k;
        }
        None => {}
    }
    match app.focus {
        Pane::Orch => vec![
            ("↑↓", "scroll", ""),
            ("t", "every tool", "tools"),
            ("o", "type into it", "type"),
            ("z", "zoom", ""),
        ],
        Pane::Needs => {
            let mut k = vec![("↑↓", "move", "")];
            match app.cur_ask().map(|a| a.kind) {
                Some(AskKind::Go) => k.extend([("g", "go", ""), ("z", "all of it", "")]),
                Some(AskKind::SignOff) if app.cur_ask().is_some_and(|a| a.gate.is_some()) => {
                    k.extend([("s", "sign off", ""), ("z", "read it", "read")])
                }
                Some(AskKind::Question(n)) => {
                    k.push(("a", "answer", ""));
                    if app.cock.question(n).is_some_and(|q| q.has_defaults()) {
                        k.push(("d", "defaults", ""));
                    }
                    k.push(("z", "read it all", ""));
                }
                Some(AskKind::Later) => k.push(("z", "read them", "read")),
                Some(_) => k.extend([("Enter", "the session", "session"), ("z", "read it", "read")]),
                None => {}
            }
            k
        }
        Pane::Work => vec![("↑↓", "pick", ""), ("z", "the map", "map")],
        Pane::Budget => vec![("u", "read now", ""), ("z", "the charts", "charts")],
    }
}

fn key_bar(c: &mut Canvas, app: &App, lay: &Lay) {
    let y = lay.foot_y;
    if y <= 0 || lay.h < 3 {
        return;
    }
    let keys: Vec<(&str, &str, &str)> = match &app.mode {
        Mode::Confirm { .. } => vec![("y", "paste it into Claude", "paste"), ("n", "no", "")],
        Mode::ConfirmHold { .. } => vec![("y", "write the hold", "hold"), ("n", "no", "")],
        Mode::Typing { answer, .. } => {
            let mut k = vec![("Enter", "confirm", ""), ("Esc", "cancel", "")];
            if answer.is_some() {
                k.insert(0, ("0-9", "pick an option", "pick"));
            }
            k
        }
        Mode::Normal => {
            let mut k = vec![("Tab", "focus", "")];
            if app.zoom.is_some() {
                k.clear();
            }
            let per = part_keys(app);
            let has_g = per.iter().any(|p| p.0 == "g");
            k.extend(per);
            let go = app.cock.asks.iter().any(|a| a.kind == AskKind::Go);
            if go && !has_g {
                k.push(("g", "go", ""));
            }
            k.extend([(":", "command", ""), ("?", "keys", ""), ("i", "notes", "")]);
            k
        }
    };
    let size = format!(
        "{}×{}{}",
        lay.w,
        lay.h,
        if app.zoom.is_some() { " · zoomed" } else { "" }
    );
    let room = (lay.w - 4 - width(&size) as i32 - 2).max(0);
    let mut x = 2;
    for (k, l, _) in &keys {
        let need = (width(k) + width(l) + 5) as i32;
        if x + need > room + 2 {
            break;
        }
        x = c.text(x, y, k, st(AMBER).b());
        x = c.text(x + 1, y, l, st(DIM)) + 4;
    }
    if lay.w >= 40 {
        c.rtext(lay.w - 2, y, &size, st(FAINT));
    }
}

/// A centred popup over a dimmed frame; returns the inside.
fn popup(c: &mut Canvas, lay: &Lay, w: i32, h: i32, title: &str) -> R {
    let w = w.min(lay.w - 2).max(0);
    let h = h.min(lay.h - 2).max(0);
    c.dim_all();
    let r = R {
        x: (lay.w - w) / 2,
        y: (lay.h - h) / 2,
        w,
        h,
    };
    boxed(c, r, title, "", true, RAISE)
}

fn help(c: &mut Canvas, lay: &Lay) {
    let inn = popup(c, lay, 96, 32, "keys");
    let rows: [(&str, &str); 21] = [
        ("move around", ""),
        ("Tab  Shift-Tab", "the next part: orchestrator, needs you, work, budget"),
        ("1 2 3 4", "jump to the orchestrator, needs you, work, budget"),
        ("z  Enter  Esc", "read the focused part whole, and back"),
        (
            "↑↓  j k  PgUp PgDn",
            "move the open card, scroll the conversation, pick a slice",
        ),
        ("Home End", "the top; End follows the newest again"),
        ("m  z on work", "the work map: every slice as a tile, by area"),
        ("talk to the orchestrator: always yours, always asked", ""),
        ("g  S", "the go word, stop: each asks y or n first"),
        (
            "a  d",
            "answer the focused question, Q<n>: … (number keys pick); take its defaults",
        ),
        ("s", "sign off the focused owner gate: signoff <gate>"),
        (
            ":",
            ":reply <text>  :go  :stop  :answer <n> <text>  :signoff <gate>  :hold [why]",
        ),
        (
            "o  Enter",
            "open the session here (claude attach); Ctrl+] or F12 leaves",
        ),
        ("", "on y the text is pasted into Claude's input; Enter there sends it"),
        (
            "H",
            "put the work on hold: y writes the act itself (provenance cockpit key)",
        ),
        ("n", "a new claude in the repository"),
        ("look", ""),
        ("t", "the conversation: every tool call, or folded"),
        ("r  u", "read everything now; read the quotas now"),
        ("?  i", "these keys; the design notes"),
        ("q", "quit"),
    ];
    let mut y = inn.y + 1;
    let x = inn.x + 3;
    for (k, v) in rows {
        if y >= inn.y + inn.h - 2 {
            break;
        }
        if k.is_empty() && v.is_empty() {
            continue;
        }
        if v.is_empty() {
            y += 1;
            c.text_max(x, y, k, st(AMBER).b(), (inn.w - 4).max(0) as usize);
            y += 2;
            continue;
        }
        c.rtext(x + 20, y, k, st(BRIGHT).b());
        c.text_max(x + 23, y, v, st(TEXT), (inn.w - 27).max(0) as usize);
        y += 1;
    }
    let legend = [
        seg("amber", st(AMBER).b()),
        seg(" is focus and what moves   ", st(DIM)),
        seg("cyan", st(YOU).b()),
        seg(" is you   ", st(DIM)),
        seg("red", st(RED).b()),
        seg(" is an alarm, and only that", st(DIM)),
    ];
    if inn.h > 3 {
        c.segs(x, inn.y + inn.h - 1, &legend, (inn.w - 4).max(0) as usize);
    }
}

const NOTES: &[(&str, &str)] = &[
    ("", "what this is"),
    (
        "protagonist",
        "The orchestrator takes the left at full height: a status block that sizes itself (its state, the only bright line; what it is on or blocked on; its needs; its recap; the agents it waits on), then the conversation in a reading measure, the latest exchange in full colour, your words on a cyan band, tool runs folded (t unfolds them). Nothing is cut: it scrolls, and a view that follows the newest starts on a message or a paragraph.",
    ),
    (
        "the rail",
        "NEEDS YOU ranks the asks by what each unblocks, from the project's typed state: the hold first, then the questions that block slices, a budget hold, the rejected slices awaiting a diagnosis decision, a push owed, the owner gates waiting for a sign-off; the questions that block nothing wait as \"later\" with their defaults. The focused ask unrolls into a card that trims itself when tall. WORK: stage counts, the open slices, the map in miniature. BUDGET: thin gauges with a pace tick, the window budget under the 5 h gauge, an executor's quota.",
    ),
    (
        "talking",
        "Nothing reaches the orchestrator without you. g (the go word), a (Q<n>: your answer), d, s (signoff <gate>), S and the : line each ask y or n, then open the session here and paste the text into Claude's input without pressing Enter: you send it there, and the hook records the owner act. H writes a hold itself, after a y. No timer sends anything; there is no autopilot. In a terminal that carries agent markers the owner keys are off.",
    ),
    (
        "where it reads",
        "The project state of caster status (stages, flags, the hold, owner gates, the budget, next, runs, questions, quota readings), the ledger (when each question was added), the session and its transcript, the questions file, git (commit subjects, and the study commits that plan the rest of the work). Every derived field is a plain rule over these: see src/derive.",
    ),
    ("", "part 2"),
    (
        "coming",
        "The flow zoom with its flight recorder, the budget charts, the full : command line (:open, :map and more), toasts.",
    ),
];

fn notes(c: &mut Canvas, app: &App, lay: &Lay) {
    let inn = popup(c, lay, 110, 36, "design notes");
    let (x, w) = (inn.x + 3, (inn.w - 6).max(10));
    let mut lines: Vec<Vec<Seg>> = Vec::new();
    for (k, v) in NOTES {
        if k.is_empty() {
            if !lines.is_empty() {
                lines.push(vec![]);
            }
            lines.push(vec![seg(*v, st(AMBER).b())]);
            lines.push(vec![]);
            continue;
        }
        for (i, l) in wrap(v, (w - 16).max(4) as usize).into_iter().enumerate() {
            let label = if i == 0 { format!("{k:<16}") } else { " ".repeat(16) };
            lines.push(vec![seg(label, st(BRIGHT).b()), seg(l, st(TEXT))]);
        }
        lines.push(vec![]);
    }
    let vis = (inn.h - 2).max(0) as usize;
    let start = app.notes_scroll.min(lines.len().saturating_sub(vis));
    for (i, l) in lines.iter().skip(start).take(vis).enumerate() {
        c.segs(x, inn.y + 1 + i as i32, l, w as usize);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_layout_at_the_two_designed_sizes() {
        let l = layout(160, 45);
        assert_eq!((l.left.x, l.left.w, l.left.y), (2, 94, 2));
        let rl = l.rail.unwrap();
        assert_eq!((rl.needs.x, rl.needs.w), (99, 60));
        assert_eq!(rl.mode, RailMode::Full);
        assert_eq!(l.div, Some(97));
        assert_eq!((rl.needs.y, rl.needs.h), (4, 14));
        assert_eq!((rl.work.h, rl.budget.h), (9, 9));
        assert_eq!(
            rl.budget.y + rl.budget.h - 1,
            l.bot,
            "the budget ends on the last body row"
        );
        assert_eq!((l.cmd_y, l.foot_y), (43, 44));
        let s = layout(120, 36);
        assert_eq!((s.left.x, s.left.w), (1, 68));
        let rs = s.rail.unwrap();
        assert_eq!((rs.needs.x, rs.needs.w), (72, 47));
        assert_eq!(rs.mode, RailMode::Folded);
        assert_eq!((rs.work.h, rs.budget.h), (4, 3));
        assert!(layout(90, 30).rail.is_none(), "narrow: one part at a time");
        assert_eq!(layout(160, 30).rail.unwrap().mode, RailMode::Folded);
        assert_eq!(layout(120, 18).rail.unwrap().mode, RailMode::NeedsOnly);
    }

    #[test]
    fn durations_read_as_words() {
        assert_eq!(dur(45), "45s");
        assert_eq!(dur(21 * 60 + 5), "21m");
        assert_eq!(dur(4 * 3600 + 60), "4h 01m");
        assert_eq!(dur(26 * 3600), "1d 2h");
        assert_eq!(clk(247), "4:07");
        assert_eq!(clk(3723), "1:02:03");
    }
}
