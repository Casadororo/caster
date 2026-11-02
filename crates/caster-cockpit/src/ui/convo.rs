//! The conversation as lines to draw: a time gutter, a reading measure, markdown-ish text (bold, code, lists), slice
//! IDs, short shas and question numbers coloured, the latest exchange (the owner's last message on) in full colour and
//! older turns calmer, the owner's words on a cyan band, runs of tool calls folded to one line, day dividers. Nothing
//! is cut: long answers wrap and the view scrolls. Each line knows whether it starts a message or a paragraph, so a
//! view that follows the newest can snap its top line to one.

use super::canvas::{Seg, St, fit, list_hang, seg, st, width, wrap, wrap_segs};
use super::theme::*;
use crate::model::{Feed, FeedItem};
use chrono::{DateTime, Local, Utc};
use regex::Regex;
use std::collections::HashSet;
use std::sync::LazyLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A gap between blocks (no gutter rule).
    Blank,
    /// "── Sun 01 Nov ────".
    Divider,
    Item(Feed),
}

#[derive(Clone, Debug)]
pub struct CLine {
    /// The time shown in the gutter ("" for none).
    pub time: String,
    /// The block's time, for a top line that has none.
    pub bt: String,
    pub segs: Vec<Seg>,
    pub kind: Kind,
    /// Part of the latest exchange.
    pub latest: bool,
    /// Starts a message, a paragraph or a list item: a top line the view may snap to.
    pub start: bool,
}

/// Local "HH:MM".
pub fn hm(t: Option<DateTime<Utc>>) -> String {
    t.map(|t| t.with_timezone(&Local).format("%H:%M").to_string())
        .unwrap_or_default()
}

/// "Sun 01 Nov".
pub fn day_long(t: DateTime<Utc>) -> String {
    t.with_timezone(&Local).format("%a %d %b").to_string()
}

enum Block<'a> {
    Item(&'a FeedItem),
    Tools {
        when: Option<DateTime<Utc>>,
        items: Vec<(String, String)>,
    },
    Agent {
        when: Option<DateTime<Utc>>,
        desc: String,
    },
}

impl Block<'_> {
    fn when(&self) -> Option<DateTime<Utc>> {
        match self {
            Block::Item(i) => i.when,
            Block::Tools { when, .. } | Block::Agent { when, .. } => *when,
        }
    }
    fn kind(&self) -> Feed {
        match self {
            Block::Item(i) => i.kind,
            _ => Feed::Tool,
        }
    }
}

/// "→ Read: C:\x" -> ("Read", "C:\x"); "→ TaskStop" -> ("TaskStop", "").
pub fn parse_tool(t: &str) -> (String, String) {
    let t = t.trim_start_matches('→').trim();
    match t.split_once(':') {
        Some((name, desc)) if !name.trim().contains(' ') => (name.trim().into(), desc.trim().into()),
        _ => (t.to_string(), String::new()),
    }
}

/// Runs of tool calls fold into one block; an Agent call stands alone.
fn blocks(feed: &[FeedItem]) -> Vec<Block<'_>> {
    let mut out: Vec<Block> = Vec::new();
    for it in feed {
        if it.kind == Feed::Tool {
            let (name, desc) = parse_tool(&it.text);
            if name == "Agent" {
                out.push(Block::Agent { when: it.when, desc });
                continue;
            }
            if let Some(Block::Tools { items, .. }) = out.last_mut() {
                items.push((name, desc));
                continue;
            }
            out.push(Block::Tools {
                when: it.when,
                items: vec![(name, desc)],
            });
            continue;
        }
        out.push(Block::Item(it));
    }
    out
}

fn compacted(text: &str) -> bool {
    text.starts_with("This session is being continued")
}

static HI: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?P<id>\bG\d+-[A-Z]\d+[A-Z]?\b|\bD\d\b)",
        r"|(?P<q>\b[Qq]uestions? \d+(?:(?:, | and |, and )\d+)*|\bQ\d+(?:-\d+)?\b)",
        r"|(?P<go>\b(?:go|stop)\b)",
        r"|(?P<sha>\b[0-9a-f]{7,12}\b)",
        r"|(?P<short>\b[A-Z]{1,2}\d+[A-Z]?\b)"
    ))
    .unwrap()
});

/// Highlights inside plain text: slice IDs, questions, the words go and stop, short shas.
pub fn hi(text: &str, base: St, latest: bool, known: &HashSet<String>) -> Vec<Seg> {
    let mut out = Vec::new();
    let mut last = 0;
    for c in HI.captures_iter(text) {
        let m = c.get(0).unwrap();
        let s = m.as_str();
        let style = if c.name("id").is_some() {
            Some(if latest { st(BRIGHT).b() } else { st(TEXT) })
        } else if c.name("q").is_some() {
            Some(st(if latest { YOU } else { YOU_DIM }))
        } else if c.name("go").is_some() {
            let next = text[m.end()..].chars().next();
            next.is_none_or(|n| matches!(n, ' ' | ',' | '.' | ';' | ')'))
                .then(|| if latest { st(YOU).b() } else { st(YOU_DIM) })
        } else if c.name("sha").is_some() {
            (s.chars().any(|c| c.is_ascii_digit()) && s.chars().any(|c| c.is_ascii_lowercase()))
                .then(|| st(if latest { DIM } else { FAINT }))
        } else {
            known.contains(s).then(|| st(if latest { BRIGHT } else { TEXT }))
        };
        let Some(style) = style else { continue };
        if m.start() > last {
            out.push(Seg(text[last..m.start()].to_string(), base));
        }
        out.push(Seg(s.to_string(), St { bg: base.bg, ..style }));
        last = m.end();
    }
    if last < text.len() {
        out.push(Seg(text[last..].to_string(), base));
    }
    out
}

/// **bold** and `code` inside a line, the rest highlighted.
pub fn inline(text: &str, base: St, latest: bool, known: &HashSet<String>) -> Vec<Seg> {
    let mut out = Vec::new();
    let mut rest = text;
    loop {
        let b = rest.find("**");
        let c = rest.find('`');
        let (at, mark) = match (b, c) {
            (Some(b), Some(c)) if c < b => (c, "`"),
            (Some(b), _) => (b, "**"),
            (None, Some(c)) => (c, "`"),
            (None, None) => break,
        };
        let after = &rest[at + mark.len()..];
        let Some(close) = after.find(mark).filter(|&i| i > 0) else {
            break;
        };
        out.extend(hi(&rest[..at], base, latest, known));
        let inner = &after[..close];
        if mark == "`" {
            out.push(seg(inner, St { fg: CODE, ..base }));
        } else {
            let strong = St {
                fg: BRIGHT,
                bold: true,
                ..base
            };
            out.extend(
                hi(inner, strong, latest, known)
                    .into_iter()
                    .map(|Seg(t, s)| Seg(t, St { bold: true, ..s })),
            );
        }
        rest = &after[close + mark.len()..];
    }
    out.extend(hi(rest, base, latest, known));
    out
}

/// One message of the orchestrator's: (line, starts a paragraph); an empty line is a gap inside the message.
fn said_lines(text: &str, w: usize, latest: bool, known: &HashSet<String>) -> Vec<(Vec<Seg>, bool)> {
    let base = st(if latest { TEXT } else { OLDER });
    let mut out = Vec::new();
    let mut fence = false;
    for para in text.split('\n') {
        if para.trim_start().starts_with("```") {
            fence = !fence;
            continue;
        }
        if para.trim().is_empty() {
            out.push((vec![], false));
            continue;
        }
        if fence {
            for (i, l) in wrap(para, w).into_iter().enumerate() {
                out.push((vec![seg(l, St { fg: CODE, ..base })], i == 0));
            }
            continue;
        }
        let (body, style) = match para.trim_start().strip_prefix('#') {
            Some(h) => (
                h.trim_start_matches('#').trim().to_string(),
                St {
                    fg: BRIGHT,
                    bold: true,
                    ..base
                },
            ),
            None => (para.to_string(), base),
        };
        let hang = list_hang(&body);
        let segs = inline(&body, style, latest, known);
        for (i, l) in wrap_segs(&segs, w, w.saturating_sub(hang)).into_iter().enumerate() {
            let mut line = l;
            if i > 0 && hang > 0 {
                line.insert(0, seg(" ".repeat(hang), base));
            }
            out.push((line, i == 0));
        }
    }
    while out.last().is_some_and(|(l, _)| l.is_empty()) {
        out.pop();
    }
    out
}

static NOTICE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"^(Agent|Background command) "(.+?)" (.*)$"#).unwrap());
static EXIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r" with exit code (\d+)").unwrap());
static EXIT2: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"completed \(exit code (\d+)\)").unwrap());
static LIMIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"hit your [\w-]+ limit").unwrap());

fn notice_line(text: &str, w: usize) -> Vec<Seg> {
    let Some(m) = NOTICE.captures(text) else {
        return vec![seg(fit(text, w), st(DIM))];
    };
    let verb = &m[3];
    let failed = verb.contains("fail");
    let v = if failed {
        if LIMIT.is_match(verb) {
            "failed: it hit the 5 h limit".to_string()
        } else {
            EXIT.replace(verb, ": exit $1").to_string()
        }
    } else if verb.contains("stopped") {
        "stopped".into()
    } else if &m[1] != "Agent" {
        EXIT2.replace(verb, "exit $1").to_string()
    } else {
        "finished".into()
    };
    vec![
        seg(
            fit(&m[2], w.saturating_sub(2 + width(&v))),
            st(if failed { TEXT } else { DIM }),
        ),
        seg(format!(" {v}"), st(if failed { RED } else { FAINT })),
    ]
}

fn tool_lines(items: &[(String, String)], w: usize, all: bool) -> Vec<(Vec<Seg>, bool)> {
    let flat = |d: &str| d.split_whitespace().collect::<Vec<_>>().join(" ");
    if all {
        let mut out = Vec::new();
        for (name, desc) in items {
            let segs = [seg(name, st(FAINT)), seg(format!("  {}", flat(desc)), st(GHOST))];
            let hang = (width(name) + 2).min(w / 2);
            for (i, l) in wrap_segs(&segs, w, w.saturating_sub(hang)).into_iter().enumerate() {
                let mut line = l;
                if i > 0 {
                    line.insert(0, seg(" ".repeat(hang), st(GHOST)));
                }
                out.push((line, i == 0));
            }
        }
        return out;
    }
    if items.len() == 1 {
        let (name, desc) = &items[0];
        let d = if desc.is_empty() {
            String::new()
        } else {
            format!("  {}", fit(&flat(desc), w.saturating_sub(2 + width(name))))
        };
        return vec![(vec![seg(name, st(FAINT)), seg(d, st(GHOST))], true)];
    }
    let mut counts: Vec<(String, usize)> = Vec::new();
    for (n, _) in items {
        match counts.iter_mut().find(|c| &c.0 == n) {
            Some(c) => c.1 += 1,
            None => counts.push((n.clone(), 1)),
        }
    }
    let names = counts
        .iter()
        .map(|(n, c)| if *c > 1 { format!("{n} ×{c}") } else { n.clone() })
        .collect::<Vec<_>>()
        .join(" · ");
    let last = items.last().map(|x| flat(&x.1)).unwrap_or_default();
    let room = w.saturating_sub(2 + width(&names));
    let tail = if last.is_empty() || room < 4 {
        String::new()
    } else {
        format!("  {}", fit(&last, room))
    };
    vec![(vec![seg(fit(&names, w), st(FAINT)), seg(tail, st(GHOST))], true)]
}

fn block_lines(
    b: &Block,
    w: usize,
    latest: bool,
    tools: bool,
    known: &HashSet<String>,
) -> Vec<Option<(Vec<Seg>, bool)>> {
    match b {
        Block::Tools { items, .. } => tool_lines(items, w, tools).into_iter().map(Some).collect(),
        Block::Agent { desc, .. } => {
            vec![Some((
                vec![
                    seg("subagent  ", st(FAINT)),
                    seg(fit(desc, w.saturating_sub(10)), st(DIM)),
                ],
                true,
            ))]
        }
        Block::Item(it) => match it.kind {
            Feed::Said => said_lines(&it.text, w, latest, known)
                .into_iter()
                .map(|(l, s)| Some((l, s)))
                .collect(),
            Feed::You if compacted(&it.text) => vec![Some((
                vec![seg(
                    "the context was compacted; the session continues from a summary",
                    st(FAINT).i(),
                )],
                true,
            ))],
            Feed::You => {
                let ls = wrap(&it.text, w.saturating_sub(4).clamp(4, 72));
                let bw = ls.iter().map(|l| width(l)).max().unwrap_or(0) + 2;
                let style = st(if latest { YOU_INK } else { YOU }).on(YOU_BG);
                ls.into_iter()
                    .enumerate()
                    .map(|(i, l)| {
                        let pad = bw.saturating_sub(width(&l) + 1);
                        Some((vec![seg(format!(" {l}{}", " ".repeat(pad)), style)], i == 0))
                    })
                    .collect()
            }
            Feed::Notice => vec![Some((notice_line(&it.text, w), true))],
            Feed::TurnEnd => vec![None],
            Feed::Error => wrap(&it.text, w)
                .into_iter()
                .enumerate()
                .map(|(i, l)| Some((vec![seg(l, st(RED))], i == 0)))
                .collect(),
            Feed::Tool => vec![],
        },
    }
}

/// The conversation at a measure of `w` columns (the gutter not included); `tools` shows every tool call.
pub fn lines(feed: &[FeedItem], w: usize, tools: bool, known: &HashSet<String>) -> Vec<CLine> {
    let bl = blocks(feed);
    let latest_at = bl
        .iter()
        .rposition(|b| matches!(b, Block::Item(i) if i.kind == Feed::You && !compacted(&i.text)))
        .unwrap_or(0);
    let mut out: Vec<CLine> = Vec::new();
    let blank = |out: &mut Vec<CLine>| {
        if out.last().is_some_and(|l| l.kind != Kind::Blank) {
            out.push(CLine {
                time: String::new(),
                bt: String::new(),
                segs: vec![],
                kind: Kind::Blank,
                latest: false,
                start: false,
            });
        }
    };
    let mut last_day = None;
    let mut last_min = String::new();
    for (bi, b) in bl.iter().enumerate() {
        let when = b.when();
        let latest = bi >= latest_at;
        let day = when.map(|t| t.with_timezone(&Local).date_naive());
        if day.is_some() && day != last_day {
            blank(&mut out);
            let s = day_long(when.unwrap_or_default());
            let rule = "─".repeat((w + 6).saturating_sub(width(&s) + 4));
            out.push(CLine {
                time: String::new(),
                bt: String::new(),
                segs: vec![
                    seg("── ", st(LINE)),
                    seg(s, st(FAINT)),
                    seg(format!(" {rule}"), st(LINE)),
                ],
                kind: Kind::Divider,
                latest: false,
                start: true,
            });
            out.push(CLine {
                time: String::new(),
                bt: String::new(),
                segs: vec![],
                kind: Kind::Blank,
                latest: false,
                start: false,
            });
            last_day = day;
            last_min.clear();
        }
        let mn = hm(when);
        let kind = b.kind();
        if kind == Feed::You {
            blank(&mut out);
        }
        for (i, l) in block_lines(b, w, latest, tools, known).into_iter().enumerate() {
            let Some((segs, start)) = l else {
                blank(&mut out);
                continue;
            };
            let show = i == 0 && (mn != last_min || kind == Feed::You);
            out.push(CLine {
                time: if show { mn.clone() } else { String::new() },
                bt: mn.clone(),
                start: (i == 0 || start) && !segs.is_empty(),
                segs,
                kind: Kind::Item(kind),
                latest,
            });
        }
        if kind == Feed::You {
            blank(&mut out);
        }
        if kind != Feed::TurnEnd {
            last_min = mn;
        }
    }
    out
}

/// The first line to show for `vis` rows, `scroll` lines up from the newest (clamped). Following the newest
/// (`scroll` 0), the top line snaps forward to the start of a message or paragraph, within half a view.
pub fn view(lines: &[CLine], vis: usize, scroll: usize) -> (usize, usize) {
    let max = lines.len().saturating_sub(vis);
    let scroll = scroll.min(max);
    let mut start = max - scroll;
    if scroll == 0
        && start > 0
        && let Some(i) = (start..(start + vis / 2 + 1).min(lines.len())).find(|&i| lines[i].start)
    {
        start = i;
    }
    (start, scroll)
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{Duration, TimeZone};

    fn feed() -> Vec<FeedItem> {
        let t0 = Utc.with_ymd_and_hms(2026, 11, 1, 17, 0, 0).unwrap();
        let mut n = 0;
        let mut it = |kind, text: &str| {
            n += 1;
            FeedItem {
                when: Some(t0 + Duration::minutes(n)),
                kind,
                text: text.into(),
            }
        };
        vec![
            it(Feed::Said, "Earlier: G28-E6B merged as ba9ef19."),
            it(Feed::You, "hoje não é para puxar trabalho"),
            it(Feed::Said, "Understood: nothing today. I'm stopping the agents."),
            it(Feed::Tool, "→ ToolSearch: select:TaskStop"),
            it(Feed::Tool, "→ TaskStop"),
            it(Feed::Tool, "→ TaskStop"),
            it(Feed::Tool, "→ Bash: Check the foundation tree after stopping"),
            it(Feed::Tool, "→ Agent: Merge E6B, E3C, K2"),
            it(
                Feed::Notice,
                "Agent \"Merge E6B, E3C, K2 (three commits)\" was stopped by Claude",
            ),
            it(
                Feed::Said,
                "First paragraph, long enough to wrap twice at a narrow measure of twenty.\n\nStill waiting on you:\n- **questions 21, 22** and `23`;\n- the W2 palette.",
            ),
            it(Feed::TurnEnd, "5m"),
        ]
    }

    fn text(l: &CLine) -> String {
        l.segs.iter().map(|s| s.0.as_str()).collect()
    }

    #[test]
    fn tool_runs_fold_and_unfold() {
        let known = HashSet::new();
        let folded = lines(&feed(), 100, false, &known);
        let t: Vec<String> = folded.iter().map(text).collect();
        assert!(
            t.contains(&"ToolSearch · TaskStop ×2 · Bash  Check the foundation tree after stopping".to_string()),
            "{t:#?}"
        );
        assert!(t.contains(&"subagent  Merge E6B, E3C, K2".to_string()));
        assert!(t.contains(&"Merge E6B, E3C, K2 (three commits) stopped".to_string()));
        let all = lines(&feed(), 100, true, &known);
        let n = |ls: &[CLine]| ls.iter().filter(|l| l.kind == Kind::Item(Feed::Tool)).count();
        assert_eq!(n(&folded), 2, "one folded run and the agent");
        assert_eq!(n(&all), 5, "four tool calls and the agent");
    }

    #[test]
    fn latest_exchange_and_the_owners_band() {
        let known = HashSet::new();
        let ls = lines(&feed(), 60, false, &known);
        let first = ls.iter().find(|l| text(l).starts_with("Earlier")).unwrap();
        assert!(!first.latest, "before the owner's last message");
        assert_eq!(first.segs[0].1.fg, OLDER);
        let you = ls.iter().find(|l| l.kind == Kind::Item(Feed::You)).unwrap();
        assert!(you.latest);
        assert_eq!(you.segs[0].1.bg, Some(YOU_BG));
        assert_eq!(text(you), " hoje não é para puxar trabalho ");
        assert!(!you.time.is_empty(), "the owner's message always shows its time");
        assert_eq!(ls[0].kind, Kind::Divider, "a day divider opens the day");
    }

    #[test]
    fn markdown_ish_and_highlights() {
        let known: HashSet<String> = ["E6B".to_string()].into();
        let s = inline("the **E6B merge** and `git status`, then go.", st(TEXT), true, &known);
        let bold: Vec<&Seg> = s.iter().filter(|x| x.1.bold && x.1.fg == BRIGHT).collect();
        assert_eq!(bold.iter().map(|x| x.0.as_str()).collect::<String>(), "E6B merge");
        assert!(s.iter().any(|x| x.0 == "git status" && x.1.fg == CODE));
        assert!(s.iter().any(|x| x.0 == "go" && x.1.fg == YOU));
        let h = hi(
            "G28-E6B merged as ba9ef19 for questions 21, 22 and 23; going",
            st(TEXT),
            true,
            &HashSet::new(),
        );
        let find = |t: &str| h.iter().find(|x| x.0 == t).map(|x| x.1.fg);
        assert_eq!(find("G28-E6B"), Some(BRIGHT));
        assert_eq!(find("ba9ef19"), Some(DIM));
        assert_eq!(find("questions 21, 22 and 23"), Some(YOU));
        assert!(
            h.iter()
                .all(|x| !x.0.starts_with("go") || x.0.starts_with("going") || x.0.contains(' '))
        );
        let plain = hi("deadbee is a word", st(TEXT), true, &HashSet::new());
        assert_eq!(plain.len(), 1, "a sha has a digit");
    }

    #[test]
    fn nothing_is_cut_lists_hang() {
        let ls = lines(&feed(), 20, false, &HashSet::new());
        let t: Vec<String> = ls.iter().map(text).collect();
        let joined = t.join("\n");
        assert!(!joined.contains("First paragraph, long enough to wrap twice…"));
        assert!(t.iter().any(|l| l == "First paragraph,"));
        let i = t.iter().position(|l| l.starts_with("- questions")).unwrap();
        assert!(
            t[i + 1].starts_with("  "),
            "a list item's next line hangs: {:?}",
            &t[i..i + 2]
        );
        assert!(ls[i].start && !ls[i + 1].start);
    }

    #[test]
    fn following_snaps_to_a_paragraph() {
        let ls = lines(&feed(), 30, false, &HashSet::new());
        for vis in 3..ls.len() {
            let (start, scroll) = view(&ls, vis, 0);
            assert_eq!(scroll, 0);
            let max = ls.len() - vis;
            let want = (max..=(max + vis / 2).min(ls.len() - 1))
                .find(|&i| ls[i].start)
                .unwrap_or(max);
            assert_eq!(start, want, "vis {vis}: top line {:?}", text(&ls[start]));
            assert!(ls[start].start || want == max);
        }
        let i = ls.iter().position(|l| text(l) == "Still waiting on you:").unwrap();
        let (start, _) = view(&ls, ls.len() - i, 0);
        assert_eq!(start, i, "a paragraph that fits starts the view");
        let (start, _) = view(&ls, ls.len() - i - 1, 0);
        assert!(
            ls[start].start && start > i,
            "mid-paragraph tops move to the next start"
        );
        let (start, scroll) = view(&ls, 5, 1_000);
        assert_eq!((start, scroll), (0, ls.len() - 5), "scrolling clamps to the top");
        let (start, _) = view(&ls, 5, 2);
        assert_eq!(start, ls.len() - 7, "a scrolled view does not snap");
    }
}
