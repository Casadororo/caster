//! The rail: NEEDS YOU (the focused ask unrolled into a card, the others one line each), WORK (stage counts, the open
//! slices, the map in miniature) and BUDGET (thin gauges with a pace tick, the window budget, an executor's quota;
//! with feature `legacy-prose`, its last reported word when the reading is missing).

use super::canvas::*;
use super::draw::{R, Rail, RailMode, card, dur, key_hints, pulse, rail_heading, since, spin, when};
use super::theme::*;
use super::{App, Pane};
use crate::derive::{Ask, AskKind, work};
use crate::model::{Stage, Usage, Window};
use caster_core::economy::pace as limits;
use chrono::{Duration, Local};

pub fn draw(c: &mut Canvas, app: &App, rl: Rail) {
    let big = rl.mode == RailMode::Full;
    // Folded, the card is followed by a count; with room to spare, by the one-liners as at full size.
    needs(c, app, rl.needs, rl.needs_head, !big && rl.needs.h < 20);
    if rl.mode != RailMode::NeedsOnly {
        work_section(c, app, rl.work, rl.work_head, big);
        budget(c, app, rl.budget, rl.budget_head, big);
    }
}

/// Narrow terminals: the focused part alone in the body.
pub fn alone(c: &mut Canvas, app: &App, r: R) {
    let content = R {
        x: r.x,
        y: r.y + 2,
        w: r.w,
        h: (r.h - 2).max(0),
    };
    let big = r.h >= 20 && r.w >= 56;
    match app.focus {
        Pane::Work => work_section(c, app, content, r.y, big),
        Pane::Budget => budget(c, app, content, r.y, big),
        _ => needs(c, app, content, r.y, content.h < 20),
    }
}

// ───────────────────────────── needs you

/// One row of a card: a plain line, or a labelled value (`label` Some) that wraps under its value column.
#[derive(Clone, Debug)]
struct Row {
    label: Option<String>,
    segs: Vec<Seg>,
    /// Continuation lines indent this much more (list numbers).
    hang: usize,
    /// Dropped first when the card is tall (what the screen shows elsewhere).
    opt: bool,
    /// A long quote: kept to two lines when the card is tall.
    squeeze: bool,
}

fn kvr(label: &str, segs: Vec<Seg>) -> Option<Row> {
    Some(Row {
        label: Some(label.into()),
        segs,
        hang: 0,
        opt: false,
        squeeze: false,
    })
}

fn plain(segs: Vec<Seg>) -> Option<Row> {
    Some(Row {
        label: None,
        segs,
        hang: 0,
        opt: false,
        squeeze: false,
    })
}

struct CardModel {
    title: Vec<Seg>,
    right: Vec<Seg>,
    rows: Vec<Option<Row>>,
    keys: Vec<(&'static str, &'static str, &'static str)>,
}

/// A laid-out card line.
#[derive(Clone, Debug)]
struct CLine {
    label: Option<String>,
    segs: Vec<Seg>,
    opt: bool,
    squeeze: bool,
    /// The first line of its row.
    first: bool,
}

const LW: i32 = 10;

/// The text of a queue item or a link list: slice IDs bright.
fn ids_bright(app: &App, text: &str, base: St) -> Vec<Seg> {
    super::convo::hi(text, base, true, &app.known)
        .into_iter()
        .map(|Seg(t, s)| if s.fg == DIM { Seg(t, base) } else { Seg(t, s) })
        .collect()
}

fn card_model(app: &App, a: &Ask, w: i32, roomy: i32) -> CardModel {
    let mut rows: Vec<Option<Row>> = Vec::new();
    let quote = |s: &str| format!("“{s}”");
    match a.kind {
        AskKind::Go | AskKind::Reply => {
            let go = app.cock.go.clone().unwrap_or_default();
            let title = if a.kind == AskKind::Go {
                format!("Reply {} to resume the work", app.cfg.go_word)
            } else {
                "It waits for your reply".to_string()
            };
            rows.push(None);
            if let Some(p) = &go.paused {
                rows.push(kvr(
                    "paused",
                    vec![seg(format!("{}, at your word:", when(app, p.when)), st(TEXT))],
                ));
                rows.push(kvr("", vec![seg(quote(&p.text), st(YOU))]));
                rows.push(None);
            }
            if a.kind == AskKind::Go && !app.cock.queue.items.is_empty() {
                for (i, (n, t)) in app.cock.queue.items.iter().enumerate() {
                    let mut segs = vec![seg(format!("{n}  "), st(AMBER_DIM).b())];
                    segs.extend(ids_bright(app, t, st(TEXT)));
                    rows.push(Some(Row {
                        label: Some(if i == 0 { "on go".into() } else { String::new() }),
                        segs,
                        hang: n.to_string().len() + 2,
                        opt: false,
                        squeeze: false,
                    }));
                }
            } else if let Some(o) = app.snap.orchestrator.as_ref() {
                rows.push(kvr("it said", vec![seg(&o.job.detail, st(TEXT))]));
            }
            if go.dirty > 0 {
                rows.push(None);
                let kept = match &go.half {
                    Some(h) => format!("the half-done {} merge, {} files", app.cock.short(h), go.dirty),
                    None => format!("{} changed files in the integration worktree", go.dirty),
                };
                let mut r = kvr("kept", vec![seg(kept, st(DIM))]);
                if let Some(r) = r.as_mut() {
                    r.opt = true;
                }
                rows.push(r);
            }
            let keys = if a.kind == AskKind::Go {
                vec![
                    ("g", "the go word", "go"),
                    ("Enter", "the session", "session"),
                    ("z", "all of it", ""),
                ]
            } else {
                vec![
                    (":", "reply", ""),
                    ("Enter", "the session", "session"),
                    ("z", "all of it", ""),
                ]
            };
            CardModel {
                title: vec![seg(title, st(BRIGHT).b())],
                right: vec![seg(format!("waiting {}", dur(since(app, a.since))), st(DIM))],
                rows,
                keys,
            }
        }
        AskKind::Question(n) => {
            let Some(q) = app.cock.question(n) else {
                return empty_card();
            };
            rows.push(None);
            for l in wrap(&q.title, w.max(4) as usize) {
                rows.push(plain(vec![seg(l, st(BRIGHT))]));
            }
            rows.push(None);
            if let Some(m) = &q.mention {
                let mut r = kvr("it said", vec![seg(quote(&m.text), st(TEXT))]);
                if let Some(r) = r.as_mut() {
                    r.squeeze = true;
                }
                rows.push(r);
            }
            if let Some(h) = &q.hold {
                rows.push(kvr("on hold", vec![seg(&h.text, st(TEXT))]));
            }
            let links: Vec<&work::Tile> = q.links.iter().filter_map(|id| app.cock.tile(id)).collect();
            if !links.is_empty() {
                let mut segs = Vec::new();
                for (i, t) in links.iter().enumerate() {
                    segs.push(seg(
                        format!("{}{}", if i > 0 { " · " } else { "" }, t.short()),
                        st(BRIGHT),
                    ));
                    let name = format!(" {}{}", t.name, if t.is_planned() { " (planned)" } else { "" });
                    if !name.trim().is_empty() {
                        segs.push(seg(name, st(DIM)));
                    }
                }
                let mut r = kvr("touches", segs);
                if let Some(r) = r.as_mut() {
                    r.opt = true;
                }
                rows.push(r);
            }
            let items = &q.parsed.items;
            if !items.is_empty() {
                rows.push(None);
                let full: Vec<Option<Row>> = items
                    .iter()
                    .enumerate()
                    .map(|(i, it)| {
                        let mut segs = vec![seg(format!("{}  ", it.k), st(AMBER_DIM).b()), seg(&it.text, st(TEXT))];
                        if let Some(d) = it.default_word() {
                            let tag = if it.default.is_some() && !it.is_default {
                                format!("default: {d}")
                            } else {
                                d
                            };
                            segs.push(seg(format!("  {tag}"), st(AMBER)));
                        }
                        Some(Row {
                            label: Some(if i == 0 { "answers".into() } else { String::new() }),
                            segs,
                            hang: it.k.len() + 2,
                            opt: false,
                            squeeze: false,
                        })
                    })
                    .collect();
                let vw = (w - LW).max(4) as usize;
                let n_lines: usize = full
                    .iter()
                    .flatten()
                    .map(|r| wrap_segs(&r.segs, vw, vw.saturating_sub(r.hang)).len())
                    .sum();
                if roomy > 0 && n_lines as i32 <= roomy {
                    rows.extend(full);
                } else {
                    let mut segs = Vec::new();
                    let missing: Vec<&str> = items
                        .iter()
                        .filter(|i| i.default_word().is_none())
                        .map(|i| i.k.as_str())
                        .collect();
                    for it in items.iter().filter(|i| i.default_word().is_some()) {
                        let gap = if segs.is_empty() { "" } else { "   " };
                        segs.push(seg(format!("{gap}{} ", it.k), st(AMBER_DIM).b()));
                        segs.push(seg(it.default_word().unwrap_or_default(), st(AMBER)));
                    }
                    if !missing.is_empty() {
                        let gap = if segs.is_empty() { "" } else { "   " };
                        let verb = if missing.len() > 1 { "have" } else { "has" };
                        segs.push(seg(format!("{gap}{} {verb} no default", missing.join(", ")), st(DIM)));
                    }
                    rows.push(kvr("answers", segs));
                }
            }
            if items.is_empty()
                && let Some(d) = q.typed_default()
            {
                rows.push(None);
                rows.push(kvr("default", vec![seg(d, st(AMBER))]));
            }
            let mut keys = vec![("a", "answer", "")];
            if q.has_defaults() {
                keys.push(("d", "take the defaults", "defaults"));
            }
            keys.push(("z", "read it all", ""));
            CardModel {
                title: vec![seg(format!("Question {n}"), st(BRIGHT).b())],
                right: vec![seg(format!("asked {} ago", dur(since(app, a.since))), st(DIM))],
                rows,
                keys,
            }
        }
        AskKind::SignOff => {
            rows.push(None);
            rows.push(plain(vec![seg(format!("The {}", a.title), st(BRIGHT))]));
            rows.push(None);
            if let Some(s) = &a.said {
                let mut r = kvr("it said", vec![seg(quote(&s.text), st(TEXT))]);
                if let Some(r) = r.as_mut() {
                    r.squeeze = true;
                }
                rows.push(r);
            }
            let links: Vec<Seg> = a
                .links
                .iter()
                .filter_map(|id| app.cock.tile(id))
                .flat_map(|t| [seg(t.short(), st(BRIGHT)), seg(format!(" {}  ", t.name), st(DIM))])
                .collect();
            if !links.is_empty() {
                rows.push(kvr("touches", links));
            }
            let what = if a.key == "your OK" { "Your OK" } else { "Sign-off" };
            let (right, keys) = if a.gate.is_some() {
                (
                    "waits for you".to_string(),
                    vec![
                        ("s", "sign off", ""),
                        ("Enter", "the session", "session"),
                        ("z", "read it", "read"),
                    ],
                )
            } else {
                (
                    format!("open {}", dur(since(app, a.since))),
                    vec![
                        (":", "reply", ""),
                        ("Enter", "the session", "session"),
                        ("z", "read it", "read"),
                    ],
                )
            };
            CardModel {
                title: vec![seg(what, st(BRIGHT).b())],
                right: vec![seg(right, st(DIM))],
                rows,
                keys,
            }
        }
        AskKind::Rejected => {
            rows.push(None);
            for id in &a.links {
                let name = app.cock.tile(id).map(|t| t.name.clone()).unwrap_or_default();
                rows.push(plain(vec![
                    seg(app.cock.short(id), st(BRIGHT)),
                    seg(format!(" {name}"), st(DIM)),
                ]));
            }
            rows.push(None);
            rows.push(kvr("report", vec![seg("accepted: no", st(TEXT))]));
            rows.push(kvr(
                "yours",
                vec![seg("a diagnosis slice, another lane, or let it go", st(TEXT))],
            ));
            CardModel {
                title: vec![seg("Rejected", st(BRIGHT).b())],
                right: vec![seg(format!("since {}", dur(since(app, a.since))), st(DIM))],
                rows,
                keys: vec![
                    (":", "reply", ""),
                    ("Enter", "the session", "session"),
                    ("z", "read it", "read"),
                ],
            }
        }
        AskKind::Budget => {
            rows.push(None);
            let b = &app.snap.status.card.budget;
            if let Some(p) = b.window_used_pct {
                rows.push(kvr("5 h window", vec![seg(format!("{p} % used"), st(TEXT))]));
            }
            if !b.pace.trim().is_empty() {
                rows.push(kvr("pace", vec![seg(b.pace.trim(), st(TEXT))]));
            }
            if let Some(m) = b.resets_in_min {
                rows.push(kvr("resets in", vec![seg(dur(i64::from(m) * 60), st(TEXT))]));
            }
            let verdict = a.line.split(':').next().unwrap_or("").to_string();
            CardModel {
                title: vec![seg("The budget", st(BRIGHT).b())],
                right: vec![seg(format!("says {verdict}"), st(DIM))],
                rows,
                keys: vec![("u", "read the quotas", "quotas"), ("z", "read it", "read")],
            }
        }
        AskKind::Push => {
            rows.push(None);
            if let Some(i) = app.snap.integration.as_ref() {
                rows.push(kvr(
                    "branch",
                    vec![seg(format!("{} → origin/{}", i.branch, i.branch), st(TEXT))],
                ));
                for (k, cm) in i.recent.iter().filter(|c| !c.pushed).take(4).enumerate() {
                    rows.push(kvr(
                        if k == 0 { "to push" } else { "" },
                        vec![seg(format!("{} ", cm.sha), st(FAINT)), seg(&cm.subject, st(TEXT))],
                    ));
                }
            }
            CardModel {
                title: vec![seg("A push is owed", st(BRIGHT).b())],
                right: vec![seg(a.line.clone(), st(DIM))],
                rows,
                keys: vec![(":", "reply", ""), ("Enter", "the session", "session")],
            }
        }
        AskKind::Later => {
            rows.push(None);
            rows.push(plain(vec![seg(
                "Each carries a default; without an answer the default holds.",
                st(DIM),
            )]));
            rows.push(None);
            for n in &a.later {
                if let Some(q) = app.cock.question(*n) {
                    rows.push(kvr(&format!("Q{n}"), vec![seg(&q.title, st(TEXT))]));
                }
            }
            CardModel {
                title: vec![seg("Later", st(BRIGHT).b())],
                right: vec![seg(format!("{} questions", a.later.len()), st(DIM))],
                rows,
                keys: vec![("z", "read them", "read")],
            }
        }
    }
}

fn empty_card() -> CardModel {
    CardModel {
        title: vec![],
        right: vec![],
        rows: vec![],
        keys: vec![],
    }
}

/// The card's rows at width `w`: labelled rows wrap in the value column, list items hang.
fn card_lines(cd: &CardModel, w: i32) -> Vec<Option<CLine>> {
    let mut out = Vec::new();
    for r in &cd.rows {
        let Some(r) = r else {
            out.push(None);
            continue;
        };
        match &r.label {
            Some(label) => {
                let vw = (w - LW).max(4) as usize;
                for (i, mut l) in wrap_segs(&r.segs, vw, vw.saturating_sub(r.hang))
                    .into_iter()
                    .enumerate()
                {
                    if i > 0 && r.hang > 0 {
                        l.insert(0, seg(" ".repeat(r.hang), st(TEXT)));
                    }
                    out.push(Some(CLine {
                        label: Some(if i == 0 { label.clone() } else { String::new() }),
                        segs: l,
                        opt: r.opt,
                        squeeze: r.squeeze,
                        first: i == 0,
                    }));
                }
            }
            None => {
                for l in wrap_segs(&r.segs, w.max(4) as usize, w.max(4) as usize) {
                    out.push(Some(CLine {
                        label: None,
                        segs: l,
                        opt: r.opt,
                        squeeze: r.squeeze,
                        first: true,
                    }));
                }
            }
        }
    }
    out
}

/// Trims a tall card by priority: blank lines first, then what the screen shows elsewhere, then a long quote down to
/// two lines; what is still too much is cut with "z shows the rest". Returns the lines and whether it was cut.
fn clip_lines(lines: Vec<Option<CLine>>, max: usize, vw: usize) -> (Vec<Option<CLine>>, bool) {
    if lines.len() <= max {
        return (lines, false);
    }
    let mut lines: Vec<Option<CLine>> = lines.into_iter().filter(Option::is_some).collect();
    if lines.len() > max {
        lines.retain(|l| l.as_ref().is_some_and(|l| !l.opt));
    }
    if lines.len() > max {
        let mut out: Vec<Option<CLine>> = Vec::new();
        let mut k = 0;
        for l in lines {
            let Some(cl) = &l else { continue };
            if cl.squeeze {
                k = if cl.first { 0 } else { k + 1 };
                if k >= 2 {
                    if k == 2
                        && let Some(Some(prev)) = out.last_mut()
                        && !prev.segs.is_empty()
                    {
                        // The mark must fit the value column: drop words until it does.
                        let n = prev.segs.len();
                        let used: usize = prev.segs[..n - 1].iter().map(|s| width(&s.0)).sum();
                        let last = &mut prev.segs[n - 1];
                        let mut s = last.0.trim_end().to_string();
                        while used + width(&s) + 2 > vw {
                            match s.rfind(' ') {
                                Some(i) => s.truncate(i),
                                None => break,
                            }
                        }
                        last.0 = format!("{} …", s.trim_end());
                    }
                    continue;
                }
            }
            out.push(l);
        }
        lines = out;
    }
    if lines.len() <= max {
        return (lines, false);
    }
    lines.truncate(max.saturating_sub(1).max(1));
    while lines.last().is_some_and(Option::is_none) {
        lines.pop();
    }
    (lines, true)
}

fn draw_card(c: &mut Canvas, r: R, cd: &CardModel, lines: &[Option<CLine>], clipped: bool, f: bool) -> i32 {
    let keys_row = if cd.keys.is_empty() { 0 } else { 2 };
    let ch = lines.len() as i32 + clipped as i32 + keys_row + 2;
    let inn = card(c, R { h: ch, ..r }, &cd.title, &cd.right, f);
    let mut y = inn.y;
    for l in lines {
        if let Some(l) = l {
            match &l.label {
                Some(label) => {
                    if !label.is_empty() {
                        c.rtext(inn.x + LW - 2, y, label, st(FAINT));
                    }
                    c.segs(inn.x + LW, y, &l.segs, (inn.w - LW).max(0) as usize);
                }
                None => {
                    c.segs(inn.x, y, &l.segs, inn.w.max(0) as usize);
                }
            }
        }
        y += 1;
    }
    if clipped {
        c.text(inn.x + LW, y, "z shows the rest", st(FAINT));
        y += 1;
    }
    if !cd.keys.is_empty() {
        y += 1;
        c.segs(
            inn.x,
            y,
            &key_hints(&cd.keys, inn.w.max(0) as usize),
            inn.w.max(0) as usize,
        );
    }
    ch
}

fn need_line(c: &mut Canvas, app: &App, a: &Ask, x: i32, y: i32, w: i32) {
    let q = matches!(a.kind, AskKind::Question(_));
    let kc = if q || a.kind == AskKind::Go { BRIGHT } else { DIM };
    c.text(x + 1, y, &a.key, if q { st(kc).b() } else { st(kc) });
    let age = if a.since.is_some() {
        let d = dur(since(app, a.since));
        if w < 50 {
            d.split(' ').next().unwrap_or("").to_string()
        } else {
            d
        }
    } else {
        String::new()
    };
    let room = (w - 12 - width(&age) as i32).max(0) as usize;
    c.text(
        x + 11,
        y,
        &fit(&a.line, room),
        st(if a.kind == AskKind::Later { DIM } else { TEXT }),
    );
    c.rtext(x + w, y, &age, st(FAINT));
}

fn needs(c: &mut Canvas, app: &App, r: R, head_y: i32, compact: bool) {
    let f = app.focus == Pane::Needs;
    let asks = &app.cock.asks;
    let n = app.cock.need_count();
    let extra = if n > 0 {
        vec![seg(n.to_string(), st(YOU).b())]
    } else {
        vec![seg("nothing", st(DIM))]
    };
    let right = if !compact && r.w >= 50 {
        vec![seg("by what each unblocks", st(FAINT))]
    } else {
        vec![]
    };
    rail_heading(c, r.x, head_y, r.w, "needs you", f, &extra, &right);
    if r.h <= 0 {
        return;
    }
    if asks.is_empty() {
        c.text_max(r.x, r.y, "Nothing waits on you.", st(DIM), r.w.max(0) as usize);
        return;
    }
    let si = app.need_sel.min(asks.len() - 1);
    let sel = &asks[si];
    let cd = card_model(app, sel, r.w - 4, (r.h - 14).max(4));
    let keys_row = if cd.keys.is_empty() { 0 } else { 2 };
    let lines = card_lines(&cd, r.w - 4);
    let vw = (r.w - 4 - LW).max(4) as usize;
    let others = asks.len() - 1;
    if compact {
        let more_rows = if others > 0 { 2 } else { 0 };
        let (ls, clipped) = clip_lines(lines, (r.h - keys_row - 2 - more_rows).max(1) as usize, vw);
        let ch = draw_card(c, r, &cd, &ls, clipped, f);
        if others > 0 && r.y + ch + 1 < r.y + r.h {
            let later = asks.iter().find(|a| a.kind == AskKind::Later && !std::ptr::eq(*a, sel));
            let real = others - usize::from(later.is_some());
            let mut s = vec![seg(format!("{real} more"), st(TEXT))];
            if let Some(l) = later {
                s.push(seg(format!(" and {} for later", l.later.len()), st(DIM)));
            }
            s.push(seg("  ·  ↑↓ moves the card", st(FAINT)));
            c.segs(r.x + 1, r.y + ch + 1, &s, (r.w - 1).max(0) as usize);
        }
        return;
    }
    // The card, a line above it and two below kept for the neighbours, then the one-liners in what is left.
    let before = &asks[..si];
    let after = &asks[si + 1..];
    let gaps = i32::from(!before.is_empty()) + i32::from(!after.is_empty());
    let reserve = i32::from(!before.is_empty()) + after.len().min(2) as i32;
    let (ls, clipped) = clip_lines(lines, (r.h - keys_row - 2 - gaps - reserve).max(1) as usize, vw);
    let card_h = ls.len() as i32 + clipped as i32 + keys_row + 2;
    let s = r.h - card_h - gaps;
    let nb = before.len() as i32;
    let na = after.len() as i32;
    let b = na.min((if na > 0 { 1 } else { 0 }).max(s - nb.min((if nb > 0 { 1 } else { 0 }).max(s / 2))));
    let a = nb.min(s - b).max(0);
    let mut y = r.y;
    if a < nb {
        if a > 0 {
            c.text(
                r.x + 11,
                y,
                &format!("{} more above; ↑ moves the card", nb - a + 1),
                st(FAINT),
            );
            y += 1;
            for it in &before[(nb - a + 1) as usize..] {
                need_line(c, app, it, r.x, y, r.w);
                y += 1;
            }
        }
    } else {
        for it in before {
            need_line(c, app, it, r.x, y, r.w);
            y += 1;
        }
    }
    if !before.is_empty() {
        y += 1;
    }
    y += draw_card(c, R { y, ..r }, &cd, &ls, clipped, f);
    if !after.is_empty() {
        y += 1;
    }
    let shown = if b < na { (b - 1).max(0) as usize } else { after.len() };
    for it in &after[..shown] {
        if y >= r.y + r.h {
            break;
        }
        need_line(c, app, it, r.x, y, r.w);
        y += 1;
    }
    if b < na && y < r.y + r.h && b > 0 {
        c.text(
            r.x + 11,
            y,
            &format!("{} more below; ↓ moves the card", na - b + 1),
            st(FAINT),
        );
    }
}

// ───────────────────────────── work

const STAGE_WORD: [&str; 6] = ["brief", "lane", "commit", "review", "merge", "pushed"];

fn open_word(s: Stage) -> &'static str {
    match s {
        Stage::Briefed => "briefed",
        Stage::Building => "in lane",
        Stage::Built => "built",
        Stage::Reviewed => "reviewed",
        Stage::Merged => "merged",
        Stage::Pushed => "pushed",
    }
}

fn open_slice(c: &mut Canvas, app: &App, t: &work::Tile, x: i32, y: i32, w: i32, sel: bool) {
    let active = t.active.is_some();
    let bg = if active {
        Some(mix(BG, AMBER_BG, 0.4 + 0.6 * pulse(app, 1100.0)))
    } else if sel {
        Some(SEL)
    } else {
        None
    };
    if let Some(bg) = bg {
        for i in 0..w {
            c.bg(x + i, y, bg);
        }
    }
    let on = |s: St| match bg {
        Some(b) => s.on(b),
        None => s,
    };
    let g = if active {
        spin(app, t.id.len() as u64)
    } else if t.on_executor() {
        "◇"
    } else {
        "◆"
    };
    c.text(x, y, g, on(st(if active { AMBER } else { FAINT })));
    c.text(x + 2, y, t.short(), on(st(BRIGHT).b()));
    let (tag, col) = if active {
        (t.word().to_string(), AMBER)
    } else if t.half {
        ("half merged".into(), AMBER)
    } else if t.hold.is_some() {
        ("on hold".into(), DIM)
    } else if let Some(n) = t.on_go {
        (format!("on go {n}"), YOU_DIM)
    } else {
        (String::new(), DIM)
    };
    if (w >= 27 || tag.is_empty())
        && let Some(s) = t.stage
    {
        c.text(x + 7, y, open_word(s), on(st(DIM)));
    }
    c.rtext(x + w, y, &fit(&tag, (w - 7).max(0) as usize), on(st(col)));
}

/// A thin bar of an area: done, in flight, the rest.
pub fn area_bar(c: &mut Canvas, x: i32, y: i32, w: i32, counts: (usize, usize, usize), total: usize) {
    let total = total.max(1) as f64;
    let a = counts.0 as f64 / total * w as f64;
    let b = (counts.0 + counts.1) as f64 / total * w as f64;
    for i in 0..w.max(0) {
        let m = i as f64 + 0.5;
        let col = if m < a {
            DONE_BAR
        } else if m < b {
            AMBER
        } else {
            LINE
        };
        c.put(x + i, y, "▀", st(col));
    }
}

fn work_section(c: &mut Canvas, app: &App, r: R, head_y: i32, big: bool) {
    let f = app.focus == Pane::Work;
    let right = [
        seg("m", st(AMBER).b()),
        seg(" ", st(FAINT)),
        seg("z", st(AMBER).b()),
        seg(" the map", st(FAINT)),
    ];
    rail_heading(c, r.x, head_y, r.w, "work", f, &[], &right);
    if r.h <= 0 {
        return;
    }
    let end = r.y + r.h;
    let mut y = r.y;
    let mut counts = [0usize; 6];
    for t in &app.cock.tiles {
        if let Some(s) = t.stage {
            counts[Stage::ALL.iter().position(|x| *x == s).unwrap_or(0)] += 1;
        }
    }
    let mut cs = Vec::new();
    for (i, n) in counts.iter().enumerate() {
        if !big && *n == 0 {
            continue;
        }
        if !cs.is_empty() {
            cs.push(seg(" → ", st(FAINT)));
        }
        cs.push(seg(
            format!("{} ", STAGE_WORD[i]),
            st(if *n > 0 { TEXT } else { FAINT }),
        ));
        cs.push(seg(n.to_string(), if *n > 0 { st(BRIGHT).b() } else { st(FAINT) }));
    }
    c.segs(r.x, y, &cs, r.w.max(0) as usize);
    y += 1;
    if big {
        y += 1;
    }
    let open = app.open_slices();
    let cw = (r.w - 3) / 2;
    for (i, &ti) in open.iter().enumerate() {
        let yy = y + i as i32 / 2;
        if yy >= end {
            break;
        }
        let sel = f && i == app.work_sel;
        open_slice(
            c,
            app,
            &app.cock.tiles[ti],
            r.x + (i as i32 % 2) * (cw + 3),
            yy,
            cw,
            sel,
        );
    }
    if open.is_empty() && y < end {
        c.text_max(
            r.x,
            y,
            "nothing open; everything is pushed",
            st(DIM),
            r.w.max(0) as usize,
        );
    }
    y += (open.len().div_ceil(2) as i32).max(1);
    if !big {
        return;
    }
    y += 1;
    let lit = app.lit();
    for (i, area) in app.cock.areas.iter().enumerate() {
        let xx = r.x + (i as i32 % 2) * (cw + 3);
        let yy = y + i as i32 / 2;
        if yy >= end {
            break;
        }
        let tiles: Vec<&work::Tile> = area.tiles.iter().map(|&t| &app.cock.tiles[t]).collect();
        let cnt = work::counts(tiles.iter().copied());
        let is_lit = lit.as_ref().is_some_and(|l| tiles.iter().any(|t| l.contains(&t.id)));
        let name = area.name.split(' ').next().unwrap_or("");
        c.text_max(xx, yy, name, st(if is_lit { YOU } else { TEXT }), 8);
        area_bar(c, xx + 9, yy, cw - 18, cnt, tiles.len());
        c.rtext(xx + cw, yy, &format!("{} of {}", cnt.0, tiles.len()), st(FAINT));
    }
}

// ───────────────────────────── budget

fn window<'a>(u: &'a Option<Usage>, label: &str) -> Option<&'a Window> {
    u.as_ref()?.windows.iter().find(|w| w.label == label)
}

struct Pace {
    /// Percentage points per hour over the last hour.
    rate: f64,
    at_reset: f64,
}

fn pace5(app: &App, w: &Window) -> Option<Pace> {
    let s = limits::series(&app.snap.history, "claude", "5h", app.now - Duration::hours(2));
    let rate = limits::burn(&s, app.now, Duration::hours(1))?;
    let p = limits::project(w, rate, app.now)?;
    Some(Pace {
        rate,
        at_reset: p.at_reset,
    })
}

/// "5 h ≈96 % by 18:50" when the 5 h window is on course to pass 90 %.
pub fn five_hour_alarm(app: &App) -> Option<String> {
    let w = window(&app.snap.claude, "5h")?;
    let p = pace5(app, w)?;
    (p.at_reset >= 90.0).then(|| {
        let at = w
            .resets
            .map(|t| t.with_timezone(&Local).format("%H:%M").to_string())
            .unwrap_or_default();
        format!("5 h ≈{:.0} % by {at}", p.at_reset)
    })
}

fn pct(v: f64) -> String {
    let r = (v * 10.0).round() / 10.0;
    if r.fract() == 0.0 {
        format!("{r:.0} %")
    } else {
        format!("{r:.1} %")
    }
}

fn gauge_bar(c: &mut Canvas, x: i32, y: i32, bw: i32, used: f64, gone: Option<f64>, hot: bool) {
    let fill = (bw as f64 * used / 100.0).round() as i32;
    let col = if hot {
        RED
    } else if used > 80.0 {
        AMBER
    } else {
        GREEN
    };
    for i in 0..bw.max(0) {
        let on = i < fill;
        c.put(x + i, y, if on { "━" } else { "─" }, st(if on { col } else { GHOST }));
    }
    if let Some(g) = gone
        && bw > 0
    {
        let t = ((bw as f64 * g).round() as i32).min(bw - 1);
        c.put(x + t, y, "│", st(DIM));
    }
}

/// A gauge: the label, the bar with its pace tick, the percentage on the right, a dim line (or one line per group
/// when it does not fit whole) and an optional extra line; returns the next row.
#[allow(clippy::too_many_arguments)]
fn gauge(
    c: &mut Canvas,
    x: i32,
    y: i32,
    w: i32,
    label: &str,
    used: f64,
    gone: Option<f64>,
    hot: bool,
    sub: &[Vec<Seg>],
    extra: Option<Vec<Seg>>,
) -> i32 {
    let bw = (w - 13 - 6).max(0);
    c.text(x, y, label, st(TEXT));
    gauge_bar(c, x + 13, y, bw, used, gone, hot);
    c.rtext(x + w, y, &format!("{:.0} %", used), st(BRIGHT).b());
    let mut y = y + 1;
    let mut one: Vec<Seg> = Vec::new();
    for (i, g) in sub.iter().enumerate() {
        if i > 0 {
            one.push(seg(" · ", st(FAINT)));
        }
        one.extend(g.iter().cloned());
    }
    let room = (w - 13).max(0) as usize;
    if segs_width(&one) <= room {
        c.segs(x + 13, y, &one, room);
        y += 1;
    } else {
        for g in sub {
            c.segs(x + 13, y, g, room);
            y += 1;
        }
    }
    if let Some(e) = extra
        && segs_width(&e) <= room
    {
        c.segs(x + 13, y, &e, room);
        y += 1;
    }
    y + 1
}

fn exec_note(app: &App) -> String {
    let note = app
        .snap
        .exec
        .as_ref()
        .and_then(|k| k.note.clone())
        .unwrap_or_else(|| "no reading".into());
    note.split(" (").next().unwrap_or("").to_string()
}

fn exec_building(app: &App) -> Option<String> {
    app.snap
        .runs
        .iter()
        .find(|k| k.running)
        .map(|k| format!("{} building", app.cock.short(&k.slice)))
}

/// The executor the budget shows: the one with a quota reading, else the one with runs; `None` without any.
fn exec_name(app: &App) -> Option<String> {
    app.snap
        .exec
        .as_ref()
        .map(|u| u.provider.clone())
        .or_else(|| app.snap.runs.first().map(|r| r.executor.clone()))
        .filter(|n| !n.is_empty())
}

fn budget(c: &mut Canvas, app: &App, r: R, head_y: i32, big: bool) {
    let f = app.focus == Pane::Budget;
    let read_at = app.snap.claude.as_ref().map(|u| u.read_at);
    let rd = match read_at {
        Some(t) => format!("read {} ago", dur(since(app, Some(t)))),
        None => "no reading yet".into(),
    };
    let fresh = read_at.is_some_and(|t| since(app, Some(t)) < 10);
    rail_heading(
        c,
        r.x,
        head_y,
        r.w,
        "budget",
        f,
        &[],
        &[seg(rd, st(if fresh { GREEN } else { FAINT }))],
    );
    if r.h <= 0 {
        return;
    }
    let five = window(&app.snap.claude, "5h");
    let week = window(&app.snap.claude, "week");
    let p5 = five.and_then(|w| pace5(app, w));
    let exec = exec_name(app);
    let exec5 = window(&app.snap.exec, "5h");
    let exec_ok = app
        .snap
        .exec
        .as_ref()
        .is_some_and(|k| k.note.is_none() && !k.windows.is_empty());
    let (x, w) = (r.x, r.w);
    let end = r.y + r.h;
    if !big {
        let bw = (w - 12 - 5 - 9).max(0);
        let mut y = r.y;
        let mut line = |c: &mut Canvas, label: &str, win: Option<&Window>, hot: bool, after: String| {
            if y >= end {
                return;
            }
            c.text(x, y, label, st(TEXT));
            let used = win.map_or(0.0, |w| w.used);
            let gone = win.and_then(|w| limits::elapsed(w, app.now));
            gauge_bar(c, x + 12, y, bw, used, gone, hot);
            c.text(
                x + 12 + bw,
                y,
                &format!("{:>5}", format!("{used:.0} %")),
                st(BRIGHT).b(),
            );
            c.text_max(x + 12 + bw + 5, y, &after, st(FAINT), 9);
            y += 1;
        };
        let after5 = p5
            .as_ref()
            .map(|p| format!(" → ≈{:.0} %", p.at_reset))
            .unwrap_or_default();
        line(
            c,
            "claude 5h",
            five,
            p5.as_ref().is_some_and(|p| p.at_reset > 100.0),
            after5,
        );
        let afterw = week
            .and_then(|w| w.resets)
            .map(|t| t.with_timezone(&Local).format(" %a %Hh").to_string())
            .unwrap_or_default();
        let hotw = week.is_some_and(|w| limits::elapsed(w, app.now).is_some_and(|g| w.used > g * 100.0 + 8.0));
        line(c, "claude week", week, hotw, afterw);
        let Some(name) = exec else { return };
        if exec_ok {
            let after = window(&app.snap.exec, "month")
                .map(|m| format!(" mo {:.0} %", m.used))
                .unwrap_or_default();
            line(c, &format!("{name} 5h"), exec5, false, after);
        } else if y < end {
            c.text_max(x, y, &name, st(TEXT), 11);
            c.text(x + 12, y, &"┄".repeat(bw.max(0) as usize), st(GHOST));
            match exec_building(app) {
                Some(b) => c.text(x + 14, y, &format!(" {b} "), st(AMBER).on(BG)),
                None => c.text(x + 14, y, &format!(" {} ", exec_note(app)), st(RED).on(BG)),
            };
            c.text(x + 12 + bw + 4, y, "?", st(RED).b());
        }
        return;
    }
    let mut y = r.y;
    if let Some(fw) = five {
        let mut sub = vec![vec![seg(
            format!(
                "resets {}",
                fw.resets
                    .map(|t| t.with_timezone(&Local).format("%H:%M").to_string())
                    .unwrap_or_default()
            ),
            st(DIM),
        )]];
        if let Some(p) = &p5 {
            sub.push(vec![seg(
                format!("{:+.1} %/h → ≈{:.0} %", p.rate, p.at_reset),
                st(FAINT),
            )]);
        }
        let budget = app.cfg.window_budget;
        let rule = match (app.snap.claude.as_ref(), week) {
            (Some(u), Some(wk)) => {
                limits::week_used_this_window(&app.snap.history, "claude", fw, wk).map(|(used, _)| {
                    let _ = u;
                    let over = budget.is_some_and(|b| used > b);
                    let mut v = vec![
                        seg("this window ", st(FAINT)),
                        seg(format!("{} of the week", pct(used)), st(if over { RED } else { DIM })),
                    ];
                    if let Some(b) = budget {
                        v.push(seg(format!(" · budget {}", pct(b)), st(FAINT)));
                    }
                    v
                })
            }
            _ => None,
        };
        let hot = p5.as_ref().is_some_and(|p| p.at_reset > 100.0);
        y = gauge(
            c,
            x,
            y,
            w,
            "claude 5h",
            fw.used,
            limits::elapsed(fw, app.now),
            hot,
            &sub,
            rule,
        );
    } else {
        c.text(x, y, "claude: no reading yet", st(DIM));
        y += 2;
    }
    if let Some(wk) = week
        && y < end
    {
        let gone = limits::elapsed(wk, app.now);
        let sub = vec![
            vec![seg(
                format!(
                    "resets {}",
                    wk.resets
                        .map(|t| t.with_timezone(&Local).format("%a %H:%M").to_string())
                        .unwrap_or_default()
                ),
                st(DIM),
            )],
            vec![seg(format!("{:.0} % elapsed", gone.unwrap_or(0.0) * 100.0), st(FAINT))],
        ];
        let hot = gone.is_some_and(|g| wk.used > g * 100.0 + 8.0);
        y = gauge(c, x, y, w, "claude week", wk.used, gone, hot, &sub, None);
    }
    if y >= end {
        return;
    }
    let bw = (w - 13 - 6).max(0);
    let Some(name) = exec else { return };
    if exec_ok {
        let k5 = exec5.map_or(0.0, |w| w.used);
        let mut sub = Vec::new();
        if let Some(t) = exec5.and_then(|w| w.resets) {
            sub.push(vec![seg(
                format!("resets {}", t.with_timezone(&Local).format("%H:%M")),
                st(DIM),
            )]);
        }
        if let Some(m) = window(&app.snap.exec, "month") {
            sub.push(vec![seg(format!("month {}", pct(m.used)), st(FAINT))]);
        }
        gauge(
            c,
            x,
            y,
            w,
            &format!("{name} 5h"),
            k5,
            exec5.and_then(|w| limits::elapsed(w, app.now)),
            false,
            &sub,
            None,
        );
        return;
    }
    c.text_max(x, y, &name, st(TEXT), 12);
    c.text(x + 13, y, &"┄".repeat(bw as usize), st(GHOST));
    match exec_building(app) {
        Some(b) => c.text(x + 15, y, &format!(" {b} "), st(AMBER).on(BG)),
        None => c.text(x + 15, y, &format!(" {} ", exec_note(app)), st(RED).on(BG)),
    };
    c.rtext(x + w, y, "?", st(RED).b());
    #[cfg(feature = "legacy-prose")]
    if let Some(k) = &app.cock.kimi
        && y + 1 < end
    {
        let y = y + 1;
        let a = [seg("last said ", st(FAINT)), seg(format!("5h {} %", k.five), st(DIM))];
        let b = [seg(format!("month {} %", k.month), st(DIM))];
        let room = (w - 13).max(0) as usize;
        if segs_width(&a) + 3 + segs_width(&b) <= room {
            let one = [a.to_vec(), vec![seg(" · ", st(DIM))], b.to_vec()].concat();
            c.segs(x + 13, y, &one, room);
        } else {
            c.segs(x + 13, y, &a, room);
            if y + 1 < end {
                c.segs(x + 13, y + 1, &b, room);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(label: Option<&str>, text: &str, opt: bool, squeeze: bool, first: bool) -> Option<CLine> {
        Some(CLine {
            label: label.map(String::from),
            segs: vec![seg(text, st(TEXT))],
            opt,
            squeeze,
            first,
        })
    }

    #[test]
    fn the_squeeze_mark_fits_its_column() {
        let lines = vec![
            line(Some("it said"), "first line of it", false, true, true),
            line(Some(""), "a second line that fills", false, true, false),
            line(Some(""), "third", false, true, false),
            line(Some("answers"), "1 sim", false, false, true),
            line(Some(""), "2 não", false, false, false),
        ];
        let (l, cut) = clip_lines(lines, 4, 24);
        assert!(!cut);
        let second: String = l[1].as_ref().unwrap().segs.iter().map(|s| s.0.as_str()).collect();
        assert_eq!(second, "a second line that …");
    }

    #[test]
    fn a_tall_card_trims_by_priority() {
        let lines = vec![
            None,
            line(None, "Question 22", false, false, true),
            None,
            line(Some("it said"), "one", false, true, true),
            line(Some(""), "two", false, true, false),
            line(Some(""), "three", false, true, false),
            line(Some("touches"), "W3 W5", true, false, true),
            None,
            line(Some("answers"), "1 sim", false, false, true),
        ];
        let (l, cut) = clip_lines(lines.clone(), 9, 40);
        assert_eq!((l.len(), cut), (9, false), "it fits");
        let (l, cut) = clip_lines(lines.clone(), 6, 40);
        assert!(!cut);
        assert!(l.iter().all(Option::is_some), "blank lines go first");
        let (l, cut) = clip_lines(lines.clone(), 5, 40);
        assert!(!cut);
        assert!(
            l.iter().flatten().all(|x| !x.opt),
            "then what the screen shows elsewhere"
        );
        let (l, cut) = clip_lines(lines.clone(), 4, 40);
        assert!(!cut);
        let text: Vec<String> = l
            .iter()
            .flatten()
            .map(|x| x.segs.iter().map(|s| s.0.as_str()).collect())
            .collect();
        assert_eq!(
            text,
            ["Question 22", "one", "two …", "1 sim"],
            "then a long quote keeps two lines"
        );
        let (l, cut) = clip_lines(lines, 2, 40);
        assert!(cut, "what is still too much is cut, and the card says so");
        assert_eq!(l.len(), 1);
    }
}
