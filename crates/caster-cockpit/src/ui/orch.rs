//! The orchestrator pane: a status block that sizes itself to its content (the state, the only bright line; what it
//! is on or blocked on; its needs; its recap, whole; the subagents it waits on, each with a spinner and a clock), then
//! the conversation in a reading measure with a time gutter. The divider beside it is its scrollbar when focused.

use super::canvas::*;
use super::convo::{self, Kind};
use super::draw::{R, clk, heading, kv, orch_status, pulse, since, spin};
use super::theme::*;
use super::{App, ConvoKey, Pane};
use crate::model::Feed;
use crate::report::{short_model, tokens};

/// `r`: the heading on its first row, the content from its third. `zoomed`: full screen, with a side panel when wide.
pub fn draw(c: &mut Canvas, app: &mut App, r: R, zoomed: bool) {
    let w = if zoomed && r.w > 130 { (r.w - 50).min(100) } else { r.w };
    let tw = (if zoomed { w - G - 1 } else { w - G }).clamp(4, 92) as usize;
    // The conversation is wrapped again only when it, the measure or the tool folding changed.
    if let Some(o) = app.snap.orchestrator.as_ref() {
        let key = ConvoKey {
            len: o.feed.len(),
            last: o.feed.last().and_then(|l| l.when),
            last_len: o.feed.last().map_or(0, |l| l.text.len()),
            width: tw,
            tools: app.tools,
            known: app.known_sig,
        };
        if app.convo.as_ref().is_none_or(|(k, _)| *k != key) {
            app.convo = Some((key, convo::lines(&o.feed, tw, app.tools, &app.known)));
        }
    }
    if let Some((scroll, page)) = draw_pane(c, app, r, zoomed, tw) {
        app.orch_scroll = scroll;
        app.orch_page = page;
    }
}

const G: i32 = 6;

/// Draws the pane; returns the conversation's scroll (clamped) and its height.
fn draw_pane(c: &mut Canvas, app: &App, r: R, zoomed: bool, tw: usize) -> Option<(usize, usize)> {
    let f = zoomed || app.focus == Pane::Orch;
    let Some(o) = app.snap.orchestrator.as_ref() else {
        heading(c, r.x, r.y, r.w, "orchestrator", f, &[], &[]);
        let msg = format!(
            "{}. Start the orchestrator in the repository (caster up, or claude --bg), or set orchestrator = \"<name or short id>\" under [projects.<id>] in the user config (caster cockpit --config shows where).",
            super::no_session(&app.cfg.orchestrator)
        );
        for (i, l) in wrap(&msg, r.w.max(4) as usize).iter().enumerate() {
            c.text(r.x, r.y + 2 + i as i32, l, st(DIM));
        }
        return None;
    };
    let model = short_model(&o.model);
    heading(
        c,
        r.x,
        r.y,
        r.w,
        "orchestrator",
        f,
        &[seg(format!("{} {}", o.job.name, o.job.short), st(DIM))],
        &[seg(
            format!(
                "{model} · context {}k · {} tokens in all",
                o.context / 1000,
                tokens(o.job.tokens)
            ),
            st(FAINT),
        )],
    );
    let (x, mut w, mut y) = (r.x, r.w, r.y + 2);
    let bottom = r.y + r.h;
    let mut side = None;
    if zoomed && r.w > 130 {
        side = Some(R {
            x: r.x + r.w - 44,
            y,
            w: 44,
            h: bottom - y,
        });
        w = (r.w - 50).min(100);
    }

    // the status block
    let s = orch_status(app);
    let gc = if s.you {
        mix(YOU_DIM, YOU, pulse(app, 2000.0))
    } else {
        s.color
    };
    let mut label = s.label.clone();
    if let Some(first) = label.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    let mut cx = c.text(x, y, &format!("{} ", s.glyph), st(gc).b());
    cx = c.text(cx, y, &label, st(if s.you { YOU } else { BRIGHT }).b());
    c.text(cx, y, &format!("   {}", s.tm), st(DIM));
    c.rtext(
        x + w,
        y,
        if o.job.live { "live session" } else { "session closed" },
        st(FAINT),
    );
    y += 2;
    const LW: i32 = 12;
    let blocked = o.job.needs_input();
    if !o.job.detail.is_empty() {
        y = kv(
            c,
            x,
            y,
            LW,
            w,
            if blocked { "blocked on" } else { "on now" },
            &[seg(&o.job.detail, st(TEXT))],
            bottom,
        );
    }
    if !o.job.needs.is_empty() && blocked {
        y = kv(c, x, y, LW, w, "needs", &[seg(&o.job.needs, st(TEXT))], bottom);
    }
    // At 36 rows and fewer the recap moves to the zoom.
    if !o.recap.is_empty() && (r.h - 2 >= 30 || zoomed) {
        let v = [
            seg(&o.recap, st(DIM)),
            seg(format!("  {}", convo::hm(o.recap_at)), st(FAINT)),
        ];
        y = kv(c, x, y, LW, w, "recap", &v, bottom);
    }
    let mut waits: Vec<(String, String, Option<i64>)> = o
        .working
        .iter()
        .map(|a| {
            let m = if a.model.contains("sonnet") {
                "sonnet"
            } else if a.model.contains("haiku") {
                "haiku"
            } else {
                "opus"
            };
            (
                a.description.clone(),
                m.to_string(),
                a.started.map(|t| since(app, Some(t))),
            )
        })
        .collect();
    for k in app.snap.runs.iter().filter(|k| k.running) {
        waits.push((
            format!("{} builds {}", k.executor, app.cock.short(&k.slice)),
            k.executor.clone(),
            None,
        ));
    }
    for (i, (desc, m, secs)) in waits.iter().enumerate() {
        if y >= bottom {
            break;
        }
        let right = match secs {
            Some(s) => format!("{m}  {:>5}", clk(*s)),
            None => m.clone(),
        };
        if i == 0 {
            c.rtext(x + LW - 2, y, "waits on", st(FAINT));
        }
        let c2 = c.text(x + LW, y, &format!("{} ", spin(app, i as u64 * 3)), st(AMBER));
        let room = (w - LW - 4 - width(&right) as i32).max(0) as usize;
        c.text(c2, y, &fit(desc, room), st(TEXT));
        c.rtext(x + w, y, &right, st(FAINT));
        y += 1;
    }
    y += 1;

    // the conversation
    let tl = if app.tools {
        "t folds the tool runs"
    } else {
        "t shows every tool run"
    };
    if y < bottom {
        c.text(x, y, "conversation", st(FAINT));
        c.hline(x + 13, y, w - 15 - width(tl) as i32, "─", st(LINE));
        if w > 40 {
            c.rtext(x + w, y, tl, st(FAINT));
        }
    }
    let top = y + 2;
    let vis = (bottom - top).max(0) as usize;
    let (_, lines) = app.convo.as_ref()?;
    let (start, scroll) = convo::view(lines, vis, app.orch_scroll);
    let mut timed = false;
    for i in 0..vis {
        let Some(l) = lines.get(start + i) else { break };
        let yy = top + i as i32;
        match l.kind {
            Kind::Blank => continue,
            Kind::Divider => {
                c.segs(x, yy, &l.segs, (G as usize) + tw);
                continue;
            }
            Kind::Item(k) => {
                let tc = match k {
                    Feed::You => YOU_DIM,
                    Feed::Said if l.latest => AMBER_DIM,
                    _ => FAINT,
                };
                if !l.time.is_empty() {
                    c.text(x, yy, &l.time, st(tc));
                    timed = true;
                } else if !timed && !l.bt.is_empty() && !l.segs.is_empty() {
                    c.text(x, yy, &l.bt, st(GHOST));
                    timed = true;
                }
                if l.latest && k != Feed::You {
                    c.put(x + G - 1, yy, "│", st(AMBER_FAINT));
                }
                c.segs(x + G, yy, &l.segs, tw);
            }
        }
    }
    let total = lines.len();
    if scroll > 0 && vis > 0 {
        let s = format!(" {scroll} newer lines below · End ");
        c.text(x + G + tw as i32 - width(&s) as i32, bottom - 1, &s, st(BG).on(DIM).b());
    }
    if total > vis && f && vis > 0 {
        let th = ((vis * vis) as f64 / total as f64).round().max(1.0) as usize;
        let pos = ((vis - th) as f64 * start as f64 / (total - vis).max(1) as f64).round() as usize;
        let sx = if zoomed { x + w - 1 } else { r.x + r.w + 1 };
        for i in 0..vis {
            let on = i >= pos && i < pos + th;
            c.put(
                sx,
                top + i as i32,
                if on { "┃" } else { "│" },
                st(if on { DIM } else { LINE }),
            );
        }
    }
    if let Some(sr) = side {
        side_panel(c, app, sr);
    }
    Some((scroll, vis.max(1)))
}

/// Beside the zoomed conversation: the session, and the subagents it ran, newest first.
fn side_panel(c: &mut Canvas, app: &App, r: R) {
    let Some(o) = app.snap.orchestrator.as_ref() else {
        return;
    };
    c.vline(r.x - 3, r.y - 2, r.h + 2, "│", st(LINE));
    let (x, w) = (r.x, r.w);
    let end = r.y + r.h;
    let mut y = r.y;
    c.text(x, y, &spaced("session"), st(DIM).b());
    y += 2;
    let folder = o
        .job
        .cwd
        .rsplit_once("\\Github\\")
        .map_or(o.job.cwd.as_str(), |(_, b)| b);
    for (k, v, col) in [
        ("job", format!("{} {}", o.job.name, o.job.short), TEXT),
        ("model", short_model(&o.model), TEXT),
        ("context", format!("{}k tokens in the window", o.context / 1000), TEXT),
        ("all time", format!("{} tokens", tokens(o.job.tokens)), TEXT),
        ("folder", folder.to_string(), DIM),
    ] {
        y = kv(c, x, y, 11, w, k, &[seg(v, st(col))], end);
    }
    y += 1;
    if y < end {
        c.text(x, y, &spaced("subagents"), st(DIM).b());
    }
    y += 2;
    let mut agents: Vec<&crate::model::Agent> = app.snap.agents.iter().filter(|a| a.job == o.job.short).collect();
    agents.sort_by_key(|a| std::cmp::Reverse(a.last));
    for a in agents {
        if y >= end {
            break;
        }
        let age = super::draw::dur(since(app, a.last));
        c.text(x, y, &fit(&a.description, (w - 9).max(0) as usize), st(DIM));
        c.rtext(x + w, y, &age, st(FAINT));
        y += 1;
    }
}
