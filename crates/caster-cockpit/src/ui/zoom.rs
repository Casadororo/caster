//! The zooms of part 1: the reader (the focused ask whole: a question's full text and answers, the go message, a
//! sign-off) and the work map (a tile of six stage cells per slice, by area, planned slices included, lit where the
//! focused ask touches them, with the selected tile's story beside it).

use super::canvas::*;
use super::draw::{R, dur, heading, key_hints, kv, pulse, since, when};
use super::rail::area_bar;
use super::theme::*;
use super::{App, Pane};
use crate::derive::{AskKind, work};
use crate::model::Stage;
use caster_contracts::locale::Locale;
use regex::Regex;

// ───────────────────────────── the reader

/// The highlighter of a question's text under the project's locale: its answer marker ("Answer:", "Resposta:") on a
/// cyan band, its default and recommendation marks amber, paths dim, **bold** bright.
struct QHi {
    re: Option<Regex>,
    answer: String,
}

impl QHi {
    fn new(loc: &Locale) -> Self {
        let answer = if loc.answer.trim().is_empty() {
            "Answer".to_string()
        } else {
            loc.answer.trim().to_string()
        };
        let marks: Vec<String> = std::iter::once(&loc.default)
            .chain(&loc.recommend)
            .map(|w| w.trim())
            .filter(|w| !w.is_empty())
            .map(regex::escape)
            .collect();
        let def = if marks.is_empty() {
            String::new()
        } else {
            format!(r"|(?P<def>\((?:{})[^)]*\))", marks.join("|"))
        };
        let pattern = format!(
            r"(?i)(?P<ans>\**{}:\**){def}|(?P<win>\b[A-Z]:\\\S+)|(?P<path>\b(?:[\w-]+/)+[\w-]+\.\w+\b|\b[\w-]+\.(?:md|png|json|toml|rs)\b)|(?P<bold>\*\*[^*]+\*\*)",
            regex::escape(&answer)
        );
        Self {
            re: Regex::new(&pattern).ok(),
            answer,
        }
    }
}

/// The field markers of the standard question layout under the project's locale (`**Question:**`, `**Context:**`,
/// `**Options:**`, `**Default:**`, `**Blocks:**`, `**Source:**`, `**Answer:**`). `caster ask add` writes several
/// fields to one line and the options as one `(a) …; (b) …` run; the reader gives each field its own line, the
/// question, context and options their own paragraphs, and each option its own list item.
struct Fields {
    /// Any marker; group 1 is its word.
    re: Option<Regex>,
    /// The words that open a paragraph (question, context, options), lowercased.
    para: Vec<String>,
    /// The options word, lowercased.
    options: String,
}

impl Fields {
    fn new(loc: &Locale) -> Self {
        let word = |w: &str, fallback: &str| {
            let w = w.trim().trim_matches(|c: char| c == '*' || c == '_' || c == ':').trim();
            if w.is_empty() { fallback } else { w }.to_string()
        };
        let question = word(&loc.question, "Question");
        let context = word(&loc.context, "Context");
        let options = word(&loc.options, "Options");
        let all = [
            question.clone(),
            context.clone(),
            options.clone(),
            word(&loc.default, "Default"),
            word(&loc.blocks, "Blocks"),
            word(&loc.source, "Source"),
            word(&loc.answer, "Answer"),
        ];
        let words: Vec<String> = all.iter().map(|w| regex::escape(w)).collect();
        Self {
            re: Regex::new(&format!(r"(?i)\*\*({}):\*\*", words.join("|"))).ok(),
            para: [question, context, options.clone()]
                .iter()
                .map(|w| w.to_lowercase())
                .collect(),
            options: options.to_lowercase(),
        }
    }

    /// The marker word a line starts with, lowercased.
    fn starts(&self, line: &str) -> Option<String> {
        let c = self.re.as_ref()?.captures(line.trim_start())?;
        (c.get(0)?.start() == 0).then(|| c[1].to_lowercase())
    }

    /// The body with each field on its own line: a marker after two spaces (the gap `caster ask add` leaves between
    /// fields) starts a new line (a new paragraph for the question, context and options), the options run becomes
    /// one item per option, and a field after a list item gets a blank line before it. A marker quoted inside a
    /// sentence, after one space, stays where it is. Text without markers is returned as written.
    fn layout(&self, body: &str) -> String {
        let Some(re) = &self.re else {
            return body.to_string();
        };
        let mut out: Vec<String> = Vec::new();
        for line in body.split('\n') {
            let mut cuts = vec![0];
            cuts.extend(
                re.find_iter(line)
                    .map(|m| m.start())
                    .filter(|&at| line[..at].ends_with("  ")),
            );
            cuts.push(line.len());
            for (k, pair) in cuts.windows(2).enumerate() {
                let piece = &line[pair[0]..pair[1]];
                let piece = if pair[1] < line.len() { piece.trim_end() } else { piece };
                let word = self.starts(piece);
                let after_item = out.last().is_some_and(|l| item_hang(l) > 0);
                if word.is_some() && (after_item || (k > 0 && word.as_ref().is_some_and(|w| self.para.contains(w)))) {
                    out.push(String::new());
                }
                match word {
                    Some(w) if w == self.options => out.extend(split_options(piece)),
                    _ => out.push(piece.to_string()),
                }
            }
        }
        out.join("\n")
    }
}

/// `**Options:** (a) one; (b) two` as the marker and one `(a) one` item per option; a field without an option
/// run stays whole. The run has no other separator, so an option whose own text holds `; (x) ` (a word of one to
/// three characters in brackets) splits there too; `; (e.g.) ` does not.
fn split_options(field: &str) -> Vec<String> {
    let Some(end) = field.find(":**").map(|i| i + 3) else {
        return vec![field.to_string()];
    };
    let (marker, rest) = (&field[..end], field[end..].trim_start());
    if item_hang(rest) == 0 || list_hang(rest) > 0 {
        return vec![field.to_string()];
    }
    let Ok(sep) = Regex::new(r";\s+\(\w{1,3}\)\s") else {
        return vec![field.to_string()];
    };
    let mut out = vec![marker.to_string()];
    let mut last = 0;
    for m in sep.find_iter(rest) {
        out.push(rest[last..m.start()].trim_end().to_string());
        last = m.start() + m.as_str().find('(').unwrap_or(0);
    }
    out.push(rest[last..].trim_end().to_string());
    out
}

/// The hang of a list item: a `-`, `*`, `•` or numbered item ([`list_hang`]), or an option written `(a) `.
fn item_hang(para: &str) -> usize {
    let hang = list_hang(para);
    if hang > 0 {
        return hang;
    }
    let lead = para.len() - para.trim_start().len();
    let rest = &para[lead..];
    let Some(inner) = rest.strip_prefix('(') else {
        return 0;
    };
    let key = inner.chars().take_while(char::is_ascii_alphanumeric).count();
    if (1..=3).contains(&key) && inner[key..].starts_with(") ") {
        (width(&para[..lead]) + key + 3).min(8)
    } else {
        0
    }
}

/// A line of a question's text: the answer marker on a cyan band, defaults amber, paths dim, **bold** bright.
fn q_line(hi: &QHi, text: &str) -> Vec<Seg> {
    let mut out = Vec::new();
    let mut last = 0;
    let Some(re) = &hi.re else {
        return vec![seg(text, st(TEXT))];
    };
    for c in re.captures_iter(text) {
        let m = c.get(0).unwrap();
        if m.start() > last {
            out.push(seg(&text[last..m.start()], st(TEXT)));
        }
        let s = m.as_str();
        out.push(if c.name("ans").is_some() {
            seg(format!("{}:", hi.answer), st(YOU_INK).on(YOU_BG).b())
        } else if c.name("def").is_some() {
            seg(s, st(AMBER))
        } else if c.name("win").is_some() {
            seg(s, st(FAINT))
        } else if c.name("path").is_some() {
            seg(s, st(DIM))
        } else {
            seg(s.trim_matches('*'), st(BRIGHT).b())
        });
        last = m.end();
    }
    if last < text.len() {
        out.push(seg(&text[last..], st(TEXT)));
    }
    out
}

/// Wrapped lines of a text block, list items hanging.
fn block(out: &mut Vec<Vec<Seg>>, text: &str, w: usize, style: impl Fn(&str) -> Vec<Seg>) {
    for para in text.split('\n') {
        if para.trim().is_empty() {
            if out.last().is_some_and(|l| !l.is_empty()) {
                out.push(vec![]);
            }
            continue;
        }
        let hang = item_hang(para);
        for (i, mut l) in wrap_segs(&style(para), w, w.saturating_sub(hang))
            .into_iter()
            .enumerate()
        {
            if i > 0 && hang > 0 {
                l.insert(0, seg(" ".repeat(hang), st(TEXT)));
            }
            out.push(l);
        }
    }
}

fn label_rows(out: &mut Vec<Vec<Seg>>, label: &str, value: Vec<Seg>, w: usize) {
    let lw = 12;
    for (i, mut l) in wrap_segs(&value, w.saturating_sub(lw), w.saturating_sub(lw))
        .into_iter()
        .enumerate()
    {
        let lab = if i == 0 {
            format!("{label:>10}  ")
        } else {
            " ".repeat(lw)
        };
        l.insert(0, seg(lab, st(FAINT)));
        out.push(l);
    }
}

fn question_lines(app: &App, n: u32, w: usize, out: &mut Vec<Vec<Seg>>) {
    let Some(q) = app.cock.question(n) else { return };
    for l in wrap(&format!("Question {n} · {}", q.title), w) {
        out.push(vec![seg(l, st(BRIGHT).b())]);
    }
    let mut meta = Vec::new();
    if q.asked.is_some() {
        meta.push(format!("asked {} ago", dur(since(app, q.asked))));
    }
    if let Some(d) = &q.date {
        meta.push(format!("in the file since {d}"));
    }
    meta.push(if q.open { "open".into() } else { "answered".into() });
    out.push(vec![seg(meta.join(" · "), st(FAINT))]);
    out.push(vec![]);
    if let Some(m) = &q.mention {
        label_rows(
            out,
            "it said",
            vec![
                seg(format!("“{}”", m.text), st(TEXT)),
                seg(format!("  {}", when(app, m.when)), st(FAINT)),
            ],
            w,
        );
    }
    if let Some(h) = &q.hold {
        label_rows(out, "on hold", vec![seg(&h.text, st(TEXT))], w);
    }
    let links: Vec<Seg> = q
        .links
        .iter()
        .filter_map(|id| app.cock.tile(id))
        .enumerate()
        .flat_map(|(i, t)| {
            [
                seg(format!("{}{}", if i > 0 { " · " } else { "" }, t.short()), st(BRIGHT)),
                seg(
                    format!(" {}{}", t.name, if t.is_planned() { " (planned)" } else { "" }),
                    st(DIM),
                ),
            ]
        })
        .collect();
    if !links.is_empty() {
        label_rows(out, "touches", links, w);
    }
    if !q.why.is_empty() {
        label_rows(out, "unblocks", vec![seg(&q.why, st(YOU))], w);
    }
    out.push(vec![]);
    let hi = QHi::new(&app.cfg.locale);
    let fields = Fields::new(&app.cfg.locale);
    let body = fields.layout(q.body.trim_matches('\n'));
    block(out, &reflow(&body, |l| fields.starts(l).is_some()), w, |t| {
        q_line(&hi, t)
    });
    if !q.parsed.items.is_empty() {
        out.push(vec![]);
        let mut segs = Vec::new();
        for it in &q.parsed.items {
            let word = it.default_word().unwrap_or_else(|| "no default".into());
            segs.push(seg(
                format!("{}{} ", if segs.is_empty() { "" } else { "   " }, it.k),
                st(AMBER_DIM).b(),
            ));
            segs.push(seg(word, st(if it.default_word().is_some() { AMBER } else { DIM })));
        }
        label_rows(out, "defaults", segs, w);
    }
}

pub fn reader(c: &mut Canvas, app: &App, r: R) {
    let Some(a) = app.cur_ask() else {
        heading(c, r.x, r.y, r.w, "needs you", true, &[], &[]);
        c.text(r.x, r.y + 2, "Nothing waits on you.", st(DIM));
        return;
    };
    let total = app.cock.asks.len();
    let pos = format!("{} of {total} · ←→ the next", app.need_sel.min(total - 1) + 1);
    let label = match a.kind {
        AskKind::Question(_) => "question",
        AskKind::Go => "go",
        AskKind::Reply => "your reply",
        AskKind::SignOff => "sign-off",
        AskKind::Push => "push",
        AskKind::Rejected => "rejected",
        AskKind::Budget => "budget",
        AskKind::Later => "later",
    };
    heading(
        c,
        r.x,
        r.y,
        r.w,
        label,
        true,
        &[seg(&a.line, st(DIM))],
        &[seg(pos, st(FAINT))],
    );
    let w = r.w.clamp(10, 100) as usize;
    let mut out: Vec<Vec<Seg>> = Vec::new();
    match a.kind {
        AskKind::Question(n) => question_lines(app, n, w, &mut out),
        AskKind::Later => {
            for n in &a.later {
                question_lines(app, *n, w, &mut out);
                out.push(vec![]);
                out.push(vec![seg("─".repeat(w.min(40)), st(LINE))]);
                out.push(vec![]);
            }
        }
        AskKind::Go | AskKind::Reply => {
            let go = app.cock.go.clone().unwrap_or_default();
            out.push(vec![seg(
                if a.kind == AskKind::Go {
                    format!("Reply {} to resume the work", app.cfg.go_word)
                } else {
                    "It waits for your reply".to_string()
                },
                st(BRIGHT).b(),
            )]);
            out.push(vec![seg(format!("waiting {}", dur(since(app, a.since))), st(FAINT))]);
            out.push(vec![]);
            if let Some(o) = app.snap.orchestrator.as_ref() {
                label_rows(&mut out, "blocked on", vec![seg(&o.job.detail, st(TEXT))], w);
                label_rows(&mut out, "needs", vec![seg(&o.job.needs, st(TEXT))], w);
            }
            if let Some(p) = &go.paused {
                label_rows(
                    &mut out,
                    "paused",
                    vec![
                        seg(format!("{}, at your word: ", when(app, p.when)), st(TEXT)),
                        seg(format!("“{}”", p.text), st(YOU)),
                    ],
                    w,
                );
            }
            if go.dirty > 0 {
                let kept = match &go.half {
                    Some(h) => format!("the half-done {} merge, {} files", app.cock.short(h), go.dirty),
                    None => format!("{} changed files in the integration worktree", go.dirty),
                };
                label_rows(&mut out, "kept", vec![seg(kept, st(DIM))], w);
            }
            if app.cock.queue.said.is_none() && !app.cock.queue.items.is_empty() {
                out.push(vec![]);
                out.push(vec![seg("on go, what the state says comes next", st(FAINT))]);
                out.push(vec![]);
                for (n, t) in &app.cock.queue.items {
                    label_rows(&mut out, &n.to_string(), vec![seg(t, st(TEXT))], w);
                }
            }
            if let Some(s) = &app.cock.queue.said {
                out.push(vec![]);
                let file = app
                    .cock
                    .queue
                    .file
                    .clone()
                    .map(|f| format!(" (it keeps the list in {f})"))
                    .unwrap_or_default();
                out.push(vec![seg(
                    format!("what it said, {}{file}", when(app, s.when)),
                    st(FAINT),
                )]);
                out.push(vec![]);
                block(&mut out, &s.text, w, |p| {
                    super::convo::inline(p, st(TEXT), true, &app.known)
                });
            }
        }
        AskKind::SignOff => {
            out.push(vec![seg(format!("The {}", a.title), st(BRIGHT).b())]);
            out.push(vec![seg(format!("open {}", dur(since(app, a.since))), st(FAINT))]);
            out.push(vec![]);
            if let Some(s) = &a.said {
                label_rows(
                    &mut out,
                    "it said",
                    vec![
                        seg(format!("“{}”", s.text), st(TEXT)),
                        seg(format!("  {}", when(app, s.when)), st(FAINT)),
                    ],
                    w,
                );
                let msg = app.snap.orchestrator.as_ref().and_then(|o| {
                    o.feed
                        .iter()
                        .rev()
                        .find(|f| f.when == s.when && f.text.contains(&s.text))
                });
                if let Some(m) = msg {
                    out.push(vec![]);
                    out.push(vec![seg("the whole message", st(FAINT))]);
                    out.push(vec![]);
                    block(&mut out, &m.text, w, |p| {
                        super::convo::inline(p, st(TEXT), true, &app.known)
                    });
                }
            }
        }
        AskKind::Rejected => {
            for id in &a.links {
                let name = app.cock.tile(id).map(|t| t.name.clone()).unwrap_or_default();
                out.push(vec![seg(format!("{id} was rejected"), st(BRIGHT).b())]);
                if !name.is_empty() {
                    out.push(vec![seg(name, st(DIM))]);
                }
            }
            out.push(vec![seg(format!("since {}", dur(since(app, a.since))), st(FAINT))]);
            out.push(vec![]);
            label_rows(&mut out, "report", vec![seg("accepted: no", st(TEXT))], w);
            label_rows(
                &mut out,
                "yours",
                vec![seg(
                    "whether a diagnosis slice is planned, another lane tries it, or it is let go",
                    st(TEXT),
                )],
                w,
            );
        }
        AskKind::Budget => {
            out.push(vec![seg(format!("The budget says {}", a.line), st(BRIGHT).b())]);
            out.push(vec![]);
            let b = &app.snap.status.card.budget;
            if let Some(p) = b.window_used_pct {
                label_rows(&mut out, "5 h window", vec![seg(format!("{p} % used"), st(TEXT))], w);
            }
            if !b.pace.trim().is_empty() {
                label_rows(&mut out, "pace", vec![seg(b.pace.trim(), st(TEXT))], w);
            }
            if let Some(m) = b.resets_in_min {
                label_rows(&mut out, "resets in", vec![seg(dur(i64::from(m) * 60), st(TEXT))], w);
            }
        }
        AskKind::Push => {
            if let Some(i) = app.snap.integration.as_ref() {
                out.push(vec![seg(
                    format!("{} is {} ahead of origin", i.branch, a.line),
                    st(BRIGHT).b(),
                )]);
                out.push(vec![]);
                for cm in i.recent.iter().filter(|c| !c.pushed) {
                    label_rows(&mut out, &cm.sha, vec![seg(&cm.subject, st(TEXT))], w);
                }
            }
        }
    }
    let top = r.y + 2;
    let vis = (r.y + r.h - top).max(0) as usize;
    let start = app.reader_scroll.min(out.len().saturating_sub(vis));
    for (i, l) in out.iter().skip(start).take(vis).enumerate() {
        c.segs(r.x, top + i as i32, l, w);
    }
    if start + vis < out.len() && vis > 0 {
        c.text(
            r.x + w as i32 - 12,
            top + vis as i32 - 1,
            " ↓ more ",
            st(BG).on(DIM).b(),
        );
    }
}

/// Lines a file wrapped by hand joined back into paragraphs (a list item, a line that `starts_field` or a blank line
/// starts a new one).
fn reflow(t: &str, starts_field: impl Fn(&str) -> bool) -> String {
    let mut out: Vec<String> = Vec::new();
    for l in t.split('\n') {
        let item = item_hang(l) > 0 || starts_field(l);
        match out.last_mut() {
            Some(prev) if !prev.trim().is_empty() && !l.trim().is_empty() && !item => {
                prev.push(' ');
                prev.push_str(l.trim());
            }
            _ => out.push(l.trim_end().to_string()),
        }
    }
    out.join("\n")
}

// ───────────────────────────── the work map

fn stage_index(s: Stage) -> i32 {
    Stage::ALL.iter().position(|x| *x == s).unwrap_or(0) as i32 + 1
}

/// One tile: six cells (brief, lane, commit, review, merge, push) that fill as the slice moves; its ID on top.
#[allow(clippy::too_many_arguments)] // drawing primitives: a place, a size, and what to draw
fn tile(c: &mut Canvas, app: &App, t: &work::Tile, x: i32, y: i32, cw: i32, sel: bool, lit: bool) {
    let planned = t.is_planned();
    let done = t.pushed();
    let k = t.stage.map_or(0, stage_index);
    let id: Vec<char> = t.short().chars().collect();
    for i in 0..6 * cw {
        let cell = i / cw;
        let mut bg = if planned {
            PLAN
        } else if cell < k {
            if done { DONE } else { FLY }
        } else {
            EMPTY
        };
        if !planned && !done && t.active.is_some() && cell == k - 1 {
            bg = mix(FLY, AMBER, pulse(app, 1100.0));
        }
        if sel {
            bg = mix(bg, AMBER, 0.28);
        }
        let ci = i - 1;
        let ch = if ci >= 0 && (ci as usize) < id.len() {
            id[ci as usize]
        } else if planned && cw > 1 && i % 2 == 1 {
            '·'
        } else {
            ' '
        };
        let filled = !planned && cell < k;
        let fg = if lit && ch != ' ' && ch != '·' {
            YOU
        } else if ch == '·' {
            GHOST
        } else if filled {
            if done { DONE_INK } else { FLY_INK }
        } else if planned {
            PLAN_INK
        } else {
            DIM
        };
        let is_id = ci >= 0 && (ci as usize) < id.len();
        let mut s = st(fg).on(bg);
        s.bold = is_id && ((!done && !planned) || sel);
        c.put(x + i, y, &ch.to_string(), s);
    }
    if t.half && !planned {
        c.put(x + 4 * cw, y, "▌", st(FLY).on(EMPTY));
        if cw > 1 {
            c.put(x + 4 * cw + 1, y, " ", st(FLY).on(EMPTY));
        }
    }
}

fn touched(app: &App, id: &str) -> bool {
    app.cock.asks_of(id).next().is_some()
}

/// The selected tile, unrolled: its name, its steps, the "on go" item, the asks that touch it, what was said.
fn detail(c: &mut Canvas, app: &App, t: &work::Tile, x: i32, y: i32, w: i32, h: i32) -> i32 {
    let end = y + h;
    let area = app
        .cock
        .areas
        .iter()
        .find(|a| a.tiles.iter().any(|&i| app.cock.tiles[i].id == t.id))
        .map(|a| a.name.clone())
        .unwrap_or_default();
    let cx = c.text(x, y, &t.id, st(AMBER).b());
    c.text(cx + 2, y, t.word(), st(if t.is_planned() { FAINT } else { DIM }));
    if width(&area) as i32 + cx + 16 < x + w {
        c.rtext(x + w, y, &area, st(FAINT));
    }
    let mut y = y + 1;
    let name = if t.name.is_empty() && t.is_planned() {
        "not named yet".to_string()
    } else {
        t.name.clone()
    };
    for l in wrap(&name, w.max(4) as usize).into_iter().take(4) {
        if y >= end {
            break;
        }
        c.text(x, y, &l, if t.name.is_empty() { st(FAINT).i() } else { st(BRIGHT) });
        y += 1;
    }
    y += 1;
    const LW: i32 = 9;
    if let Some(p) = &t.planned {
        let from = if p.in_plan() {
            vec![seg("the plan", st(TEXT))]
        } else {
            vec![
                seg(format!("the {} study, ", app.cock.short(&p.src)), st(TEXT)),
                seg(&p.src_text, st(DIM)),
                seg(format!(" {}", p.src_sha), st(FAINT)),
            ]
        };
        y = kv(c, x, y, LW, w, "from", &from, end);
    } else if let Some(s) = t.slice.and_then(|i| app.snap.slices.get(i)) {
        if let Some(b) = &s.brief {
            y = kv(
                c,
                x,
                y,
                LW,
                w,
                "briefed",
                &[seg(when(app, b.when), st(TEXT)), seg(format!("  {}", b.sha), st(FAINT))],
                end,
            );
        }
        if let Some(l) = &s.lane {
            let run = app.snap.runs.iter().find(|k| k.slice == s.id && !k.running);
            let mut v = vec![seg(when(app, l.when), st(TEXT)), seg(format!("  {}", l.sha), st(FAINT))];
            if let Some(k) = run {
                let acc = k.accepted();
                let wall = k.wall_s.map(|s| dur(s as i64)).unwrap_or_default();
                v.push(seg(
                    format!(
                        "  on {}, {wall}, {}",
                        k.executor,
                        if acc { "accepted" } else { "not accepted" }
                    ),
                    st(if acc { DIM } else { RED }),
                ));
            }
            y = kv(c, x, y, LW, w, "built", &v, end);
        }
        if let Some((file, at)) = &s.review {
            y = kv(
                c,
                x,
                y,
                LW,
                w,
                "reviewed",
                &[seg(when(app, *at), st(TEXT)), seg(format!("  {file}"), st(FAINT))],
                end,
            );
        }
        if let Some(m) = &s.merge {
            y = kv(
                c,
                x,
                y,
                LW,
                w,
                "merged",
                &[seg(when(app, m.when), st(TEXT)), seg(format!("  {}", m.sha), st(FAINT))],
                end,
            );
        }
        if s.stage == Stage::Pushed {
            y = kv(
                c,
                x,
                y,
                LW,
                w,
                "pushed",
                &[seg("to the integration branch's origin", st(DIM))],
                end,
            );
        }
        if t.half {
            y = kv(
                c,
                x,
                y,
                LW,
                w,
                "kept",
                &[seg("half merged in the integration worktree", st(AMBER))],
                end,
            );
        }
        if let Some(a) = &t.active {
            y = kv(
                c,
                x,
                y,
                LW,
                w,
                "now",
                &[seg(format!("a {a} works on it"), st(AMBER))],
                end,
            );
        }
    }
    if let Some(n) = t.on_go
        && let Some((_, text)) = app.cock.queue.items.iter().find(|(k, _)| *k == n)
    {
        y = kv(
            c,
            x,
            y,
            LW,
            w,
            "on go",
            &[seg(format!("item {n}, "), st(YOU_DIM)), seg(text, st(TEXT))],
            end,
        );
    }
    let asks: Vec<_> = app.cock.asks_of(&t.id).collect();
    for a in &asks {
        y = kv(c, x, y, LW, w, &a.key, &[seg(&a.line, st(YOU))], end);
    }
    if let Some(n) = t.hold
        && asks.is_empty()
    {
        y = kv(
            c,
            x,
            y,
            LW,
            w,
            "on hold",
            &[seg(format!("until you answer question {n}"), st(YOU))],
            end,
        );
    }
    if t.is_planned() && !t.mentions.is_empty() && y + 1 < end {
        y += 1;
        let good: Vec<_> = t.mentions.iter().filter(|m| m.text.chars().count() >= 40).collect();
        let pool: Vec<_> = if good.is_empty() {
            t.mentions.iter().collect()
        } else {
            good
        };
        let shown: Vec<_> = pool.iter().rev().take(4).collect();
        for m in &shown {
            if y >= end - 1 {
                break;
            }
            let day = when(app, m.when);
            let day = day.rsplit_once(' ').map_or(day.as_str(), |(d, _)| d).to_string();
            y = kv(c, x, y, LW, w, &day, &[seg(format!("“{}”", m.text), st(DIM))], end);
        }
        if t.mentions.len() > shown.len() && y < end {
            y = kv(
                c,
                x,
                y,
                LW,
                w,
                "",
                &[seg(
                    format!("{} more in the conversation", t.mentions.len() - shown.len()),
                    st(FAINT),
                )],
                end,
            );
        }
    }
    y
}

pub fn map(c: &mut Canvas, app: &App, r: R) {
    let all: Vec<&work::Tile> = app
        .cock
        .areas
        .iter()
        .flat_map(|a| a.tiles.iter().map(|&i| &app.cock.tiles[i]))
        .collect();
    let (d, fl, p) = work::counts(all.iter().copied());
    let mut extra = Vec::new();
    if !app.cfg.milestone.is_empty() {
        extra.push(seg(format!("{}:  ", app.cfg.milestone), st(DIM)));
    }
    extra.extend([
        seg(format!("{d} pushed"), st(DONE_INK)),
        seg("  ·  ", st(FAINT)),
        seg(format!("{fl} in flight"), st(AMBER)),
        seg("  ·  ", st(FAINT)),
        seg(format!("{p} planned"), st(PLAN_INK)),
    ]);
    heading(
        c,
        r.x,
        r.y,
        r.w,
        "work map",
        true,
        &extra,
        &[seg("•", st(YOU)), seg(" an ask of yours touches it", st(FAINT))],
    );
    if all.is_empty() {
        c.text(r.x, r.y + 2, "No slices in the window yet.", st(DIM));
        return;
    }
    let big = r.w >= 140;
    let dw = if r.w >= 100 { if big { 50 } else { 42 } } else { 0 };
    let lw = if dw > 0 { r.w - dw - 5 } else { r.w };
    let bottom = r.y + r.h - if big { 2 } else { 1 };
    if big {
        let s = [
            seg("each tile fills six cells as the slice moves: ", st(FAINT)),
            seg("brief, lane, commit, review, merge, push", st(DIM)),
        ];
        c.segs(r.x, r.y + r.h - 1, &s, lw.max(0) as usize);
    }
    let (tw, gap, row_h) = if big { (12, 2, 3) } else { (6, 3, 2) };
    let cw = tw / 6;
    let per = ((lw + gap) / (tw + gap)).max(1);
    let sel = app.map_tile();
    let lit = if app.focus == Pane::Needs { app.lit() } else { None };
    let mut y = r.y + 2;
    for area in &app.cock.areas {
        if y >= bottom {
            break;
        }
        let tiles: Vec<&work::Tile> = area.tiles.iter().map(|&i| &app.cock.tiles[i]).collect();
        let cnt = work::counts(tiles.iter().copied());
        let cx = c.text(r.x, y, &area.name, st(BRIGHT).b());
        let mut parts = vec![seg(format!("{} pushed", cnt.0), st(DIM))];
        if cnt.1 > 0 {
            parts.extend([seg("  ·  ", st(FAINT)), seg(format!("{} in flight", cnt.1), st(AMBER))]);
        }
        if cnt.2 > 0 {
            parts.extend([seg("  ·  ", st(FAINT)), seg(format!("{} planned", cnt.2), st(DIM))]);
        }
        c.segs(cx + 3, y, &parts, (lw - (cx - r.x) - 3).max(0) as usize);
        if big {
            area_bar(c, r.x + lw - 24, y, 24, cnt, tiles.len());
        }
        y += 1;
        for (j, t) in tiles.iter().enumerate() {
            let j = j as i32;
            let x = r.x + (j % per) * (tw + gap);
            let yy = y + (j / per) * row_h;
            if yy >= bottom {
                break;
            }
            let is_sel = sel.is_some_and(|s| app.cock.tiles[s].id == t.id);
            let is_lit = lit.as_ref().is_some_and(|l| l.contains(&t.id));
            tile(c, app, t, x, yy, cw, is_sel, is_lit);
            let touch = touched(app, &t.id);
            if big {
                let mut word = t.word().to_string();
                if t.pushed()
                    && let Some(m) = t
                        .slice
                        .and_then(|i| app.snap.slices.get(i))
                        .and_then(|s| s.merge.as_ref())
                        .and_then(|m| m.when)
                {
                    word = format!("{word} {}", m.with_timezone(&chrono::Local).format("%a"));
                }
                let col = if t.is_planned() {
                    GHOST
                } else if t.half || t.active.is_some() {
                    AMBER
                } else {
                    FAINT
                };
                c.text_max(x, yy + 1, &word, st(col), tw as usize);
                if touch {
                    c.put(x + tw - 1, yy + 1, "•", st(YOU));
                }
            } else if touch {
                c.put(x + tw, yy, "•", st(YOU));
            }
            if is_sel {
                c.put(x - 1, yy, "▐", st(AMBER));
                c.put(x + tw, yy, "▌", st(AMBER));
            }
        }
        y += (tiles.len().div_ceil(per as usize) as i32) * row_h;
    }
    if let Some(s) = sel {
        let t = &app.cock.tiles[s];
        if dw > 0 {
            let dx = r.x + r.w - dw;
            c.vline(dx - 3, r.y + 2, r.h - 2, "│", st(LINE));
            detail(c, app, t, dx, r.y + 2, dw, r.h - 4);
            let mut keys = vec![("←→↑↓", "move", "")];
            if !t.is_planned() {
                keys.push(("Enter", "its flight (part 2)", "flight"));
            }
            keys.push(("Esc", "back", ""));
            c.segs(dx, r.y + r.h - 1, &key_hints(&keys, dw as usize), dw as usize);
        } else if y + 1 < r.y + r.h {
            detail(c, app, t, r.x, y + 1, r.w, r.y + r.h - y - 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use caster_contracts::config::ProjectConfig;
    use caster_contracts::owner::{NewQuestion, QuestionOption};

    fn locale(lang: &str) -> Locale {
        let mut p = ProjectConfig::default();
        p.project.owner_language = lang.into();
        caster_core::locale::resolve(&p)
    }

    /// The body of a question as `caster ask add` writes it into the questions file.
    fn asked(loc: &Locale, options: &[(&str, &str, bool)], default: Option<&str>) -> String {
        let mut q = NewQuestion::default();
        q.title = "Webhook retry schedule".into();
        q.question = "How long should a failing webhook be retried before it goes to the dead-letter queue?".into();
        q.context = "Customers asked for at least a day. Each retry costs one queue message.".into();
        for (k, t, rec) in options {
            let mut o = QuestionOption::default();
            o.key = (*k).into();
            o.text = (*t).into();
            o.recommended = *rec;
            q.options.push(o);
        }
        q.default = default.map(String::from);
        q.blocks = vec!["W1-DLQ".into()];
        q.source = Some("docs/design/queue.md".into());
        let (text, n) = caster_formats::questions::add("", &q, loc);
        caster_formats::questions::question_body(&text, n).expect("the question's body")
    }

    fn laid_out(loc: &Locale, body: &str) -> String {
        let f = Fields::new(loc);
        reflow(&f.layout(body.trim_matches('\n')), |l| f.starts(l).is_some())
    }

    fn rows(text: &str, w: usize) -> Vec<String> {
        let mut out = Vec::new();
        block(&mut out, text, w, |t| vec![seg(t, st(TEXT))]);
        out.iter()
            .map(|l| l.iter().map(|s| s.0.as_str()).collect::<String>())
            .collect()
    }

    #[test]
    fn reader_gives_each_field_of_an_asked_question_its_line() {
        let en = locale("en");
        let body = asked(
            &en,
            &[
                ("1", "Exponential backoff, 8 attempts over 24 h", true),
                ("2", "Every 15 minutes for 6 h, then stop", false),
            ],
            Some("1"),
        );
        assert_eq!(body.trim_end().lines().count(), 3, "ask add writes three lines: {body}");
        assert_eq!(
            laid_out(&en, &body),
            "**Question:** How long should a failing webhook be retried before it goes to the dead-letter queue?\n\
             \n\
             **Context:** Customers asked for at least a day. Each retry costs one queue message.\n\
             \n\
             **Options:**\n\
             (1) Exponential backoff, 8 attempts over 24 h (recommended)\n\
             (2) Every 15 minutes for 6 h, then stop\n\
             \n\
             **Default:** 1\n\
             **Blocks:** W1-DLQ\n\
             **Source:** docs/design/queue.md\n\
             **Answer:**"
        );

        // The project's locale names the markers.
        let pt = locale("pt-BR");
        let body = asked(&pt, &[("a", "Sim", false), ("b", "Não", false)], None);
        let laid = laid_out(&pt, &body);
        assert!(
            laid.contains(&format!("\n\n**{}:**\n(a) Sim\n(b) Não\n", pt.options)),
            "{laid}"
        );
        assert!(laid.ends_with(&format!("\n**{}:**", pt.answer)), "{laid}");
    }

    #[test]
    fn reader_wraps_an_asked_question_into_paragraphs_and_hanging_items() {
        let en = locale("en");
        let body = asked(
            &en,
            &[
                ("1", "Exponential backoff, 8 attempts over 24 h", true),
                ("2", "Stop", false),
            ],
            None,
        );
        let got = rows(&laid_out(&en, &body), 40);
        let at = |prefix: &str| {
            got.iter()
                .position(|r| r.starts_with(prefix))
                .unwrap_or_else(|| panic!("{prefix}: {got:#?}"))
        };
        // The question wraps over lines of its own, then a blank row before the context.
        let ctx = at("**Context:**");
        assert!(ctx >= 3 && got[ctx - 1].is_empty(), "{got:#?}");
        assert!(got[..ctx - 1].iter().all(|r| r.chars().count() <= 40), "{got:#?}");
        // Each option is an item; a wrapped option hangs under its text.
        let first = at("(1) Exponential");
        assert!(
            got[first + 1].starts_with("    ") && !got[first + 1].trim().is_empty(),
            "{got:#?}"
        );
        let second = at("(2) Stop");
        assert!(second > first + 1, "{got:#?}");
        assert!(
            got[second + 1].is_empty() && got[second + 2].starts_with("**Blocks:**"),
            "{got:#?}"
        );
        assert!(got.last().is_some_and(|r| r == "**Answer:**"), "{got:#?}");
    }

    #[test]
    fn reader_keeps_hand_written_text_as_before() {
        let en = locale("en");
        // Prose wrapped by hand joins into one paragraph; lists and blank lines stay; no marker, no change.
        let body =
            "Mid-cycle changes produce\nfractions of a cent.\n\n1. Round per line\n   item\n2. Round once\n\nAnswer:\n";
        assert_eq!(
            laid_out(&en, body),
            "Mid-cycle changes produce fractions of a cent.\n\n1. Round per line item\n2. Round once\n\nAnswer:"
        );
        // An options field without an `(a) …` run stays whole.
        assert_eq!(
            split_options("**Options:** see the list"),
            ["**Options:** see the list"]
        );
        assert_eq!(item_hang("(a) x"), 4);
        assert_eq!(item_hang("  (10) x"), 7);
        assert_eq!(item_hang("(abcd) x"), 0);
        assert_eq!(item_hang("- x"), 2);
    }

    #[test]
    fn reader_leaves_a_marker_quoted_in_a_sentence_where_it_is() {
        let en = locale("en");
        // Fields are cut where `caster ask add` leaves two spaces; a marker after one space is part of the text,
        // and `(e.g.)` inside an option is not the next option.
        let body = "**Question:** Should the bot fill **Answer:** by itself?  **Context:** It runs nightly.  \
                    **Options:** (a) Yes, with a, b; (e.g.) a note; (b) No\n**Blocks:** W1   **Answer:**\n";
        assert_eq!(
            laid_out(&en, body),
            "**Question:** Should the bot fill **Answer:** by itself?\n\
             \n\
             **Context:** It runs nightly.\n\
             \n\
             **Options:**\n\
             (a) Yes, with a, b; (e.g.) a note\n\
             (b) No\n\
             \n\
             **Blocks:** W1\n\
             **Answer:**"
        );
    }
}
