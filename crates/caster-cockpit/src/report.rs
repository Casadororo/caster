//! Plain-text rendering of a snapshot (`caster cockpit --print`), and the wording helpers the UI shares (times, the
//! orchestrator's status, how a quota window is going; the pace arithmetic is caster-core's).

use crate::config::Config;
use crate::model::{Feed, FeedItem, Orchestrator, QuotaPoint, Snapshot, Usage, Window};
use caster_core::economy::pace as limits;
use caster_io::text::one_line;
use chrono::{DateTime, Duration, Local, Utc};
use std::fmt::Write;

/// "3m", "2h05", "4d" since `t`.
pub fn ago(t: Option<DateTime<Utc>>) -> String {
    let Some(t) = t else { return "-".into() };
    span((Utc::now() - t).num_seconds())
}

/// "in 2h05" until `t`.
pub fn until(t: Option<DateTime<Utc>>) -> String {
    let Some(t) = t else { return "-".into() };
    let s = (t - Utc::now()).num_seconds();
    if s <= 0 { "now".into() } else { span(s) }
}

pub fn span(s: i64) -> String {
    let s = s.max(0);
    if s < 60 {
        format!("{s}s")
    } else if s < 3600 {
        format!("{}m", s / 60)
    } else if s < 86_400 {
        format!("{}h{:02}", s / 3600, (s % 3600) / 60)
    } else {
        format!("{}d{:02}h", s / 86_400, (s % 86_400) / 3600)
    }
}

pub fn clock(t: Option<DateTime<Utc>>) -> String {
    t.map(|t| t.with_timezone(&Local).format("%d/%m %H:%M").to_string())
        .unwrap_or_else(|| "-".into())
}

/// "17:26" for today, "31/10 17:26" otherwise.
pub fn clock_short(t: Option<DateTime<Utc>>) -> String {
    let Some(t) = t else { return "-".into() };
    let l = t.with_timezone(&Local);
    if l.date_naive() == Local::now().date_naive() {
        l.format("%H:%M").to_string()
    } else {
        l.format("%d/%m %H:%M").to_string()
    }
}

pub fn tokens(n: u64) -> String {
    if n >= 1_000_000 {
        format!("{:.1}M", n as f64 / 1e6)
    } else if n >= 1000 {
        format!("{}k", n / 1000)
    } else {
        n.to_string()
    }
}

/// The orchestrator's state in a word or three.
pub fn status(o: &Orchestrator) -> &'static str {
    if o.job.busy {
        "working"
    } else if o.job.needs_input() {
        "waiting for you"
    } else if o.job.live {
        "idle"
    } else {
        "off"
    }
}

/// "claude-opus-5-5" -> "opus 5.5".
pub fn short_model(m: &str) -> String {
    let m = m.trim_start_matches("claude-");
    match m.rsplit_once('-') {
        Some((head, minor)) if !minor.is_empty() && minor.chars().all(|c| c.is_ascii_digit()) => {
            match head.rsplit_once('-') {
                Some((name, major)) if !major.is_empty() && major.chars().all(|c| c.is_ascii_digit()) => {
                    format!("{name} {major}.{minor}")
                }
                _ => m.to_string(),
            }
        }
        _ => m.to_string(),
    }
}

/// How a window is going: for the 5 h window the burn over the last hour and where it lands at the reset (or when it
/// fills); for a week or a month, how much of it is gone, to set against the percentage used.
pub fn pace(source: &str, w: &Window, h: &[QuotaPoint], now: DateTime<Utc>) -> Option<String> {
    if w.label != "5h" {
        let gone = limits::elapsed(w, now)? * 100.0;
        let unit = if w.label == "month" { "month" } else { "week" };
        return Some(format!("{gone:.0}% of the {unit} gone"));
    }
    let s = limits::series(h, source, &w.label, now - Duration::hours(2));
    let b = limits::burn(&s, now, Duration::hours(1))?;
    let p = limits::project(w, b, now)?;
    Some(match p.full_in {
        Some(d) => format!("+{b:.1}%/h · full in {}", span(d.num_seconds())),
        None => format!("+{b:.1}%/h · ≈{:.0}% at reset", p.at_reset),
    })
}

/// The weekly percentage the current 5 h window used, with a sentence for it ("this 5 h window used 3% of the
/// week (budget 17%)"; the budget only once calibrated), when both windows and a reading near the window's start
/// exist.
pub fn window_budget(source: &str, u: &Usage, h: &[QuotaPoint], budget: Option<f64>) -> Option<(f64, String)> {
    let five = u.windows.iter().find(|w| w.label == "5h")?;
    let week = u.windows.iter().find(|w| w.label == "week")?;
    let (used, since) = limits::week_used_this_window(h, source, five, week)?;
    let since = since
        .map(|t| format!(" since {}", clock_short(Some(t))))
        .unwrap_or_default();
    let budget = budget.map(|b| format!(" (budget {b:.0}%)")).unwrap_or_default();
    Some((
        used,
        format!("this 5 h window used {used:.0}% of the week{since}{budget}"),
    ))
}

fn usage_lines(name: &str, u: &Option<Usage>, h: &[QuotaPoint], budget: Option<f64>, o: &mut String) {
    let Some(u) = u else {
        let _ = writeln!(o, "  {name}: no reading yet");
        return;
    };
    let now = Utc::now();
    for w in &u.windows {
        let pace = pace(name, w, h, now).map(|p| format!("  {p}")).unwrap_or_default();
        let _ = writeln!(
            o,
            "  {name:<6} {:<5} {:>3.0}%  resets in {}{pace}",
            w.label,
            w.used,
            until(w.resets)
        );
    }
    if name == "claude"
        && let Some((_, text)) = window_budget(name, u, h, budget)
    {
        let _ = writeln!(o, "  {name:<6} {text}");
    }
    if let Some(n) = &u.note {
        if u.windows.is_empty() {
            let _ = writeln!(o, "  {name:<6} [{n}; no reading cached yet]");
        } else {
            let _ = writeln!(o, "  {name:<6} [{n}; last reading {} ago]", ago(Some(u.read_at)));
        }
    }
}

/// The tag a feed item shows before its text.
pub fn feed_tag(kind: Feed) -> &'static str {
    match kind {
        Feed::You => "you ",
        Feed::Said => "orch",
        Feed::Tool => "    ",
        Feed::Notice => "  ◆ ",
        Feed::TurnEnd => "  ─ ",
        Feed::Error => "  ! ",
        _ => "    ",
    }
}

/// The text a feed item shows ("turn done in 5m" for a turn's end).
pub fn feed_text(f: &FeedItem) -> String {
    match f.kind {
        Feed::TurnEnd => format!("turn done in {}", f.text),
        _ => f.text.clone(),
    }
}

/// One feed item on one line: "17:26 you  hoje não é ...".
pub fn feed_line(f: &FeedItem, width: usize) -> String {
    format!(
        "{} {} {}",
        clock_short(f.when),
        feed_tag(f.kind),
        one_line(&feed_text(f), width)
    )
}

pub fn render(s: &Snapshot, cfg: &Config) -> String {
    let budget = cfg.window_budget;
    let mut o = String::new();
    let _ = writeln!(o, "caster cockpit · {} · {}", cfg.project, clock(s.taken));
    match &s.orchestrator {
        Some(orc) => {
            let j = &orc.job;
            let _ = writeln!(
                o,
                "\norchestrator {} ({}): {} · state {} · last {} ago · {} · context {} · {} task(s) in flight",
                j.name,
                j.short,
                status(orc),
                j.state,
                ago(orc.last.or(j.updated)),
                short_model(&orc.model),
                tokens(orc.context),
                j.tasks
            );
            if !j.needs.is_empty() {
                let _ = writeln!(o, "  needs: {}", j.needs);
            }
            if !j.detail.is_empty() {
                let _ = writeln!(o, "  detail: {}", j.detail);
            }
            if !orc.recap.is_empty() {
                let _ = writeln!(o, "  recap ({}): {}", clock_short(orc.recap_at), orc.recap);
            }
            for a in &orc.working {
                let _ = writeln!(
                    o,
                    "  working: {} · {}",
                    one_line(&a.description, 50),
                    one_line(&a.activity, 70)
                );
            }
            let _ = writeln!(o, "  conversation (last 12):");
            let n = orc.feed.len();
            for f in &orc.feed[n.saturating_sub(12)..] {
                let _ = writeln!(o, "    {}", feed_line(f, 100));
            }
        }
        None => {
            let _ = writeln!(o, "\norchestrator: no session found");
        }
    }
    let _ = writeln!(o, "\nlimits");
    usage_lines("claude", &s.claude, &s.history, budget, &mut o);
    if let Some(u) = &s.exec {
        usage_lines(&u.provider, &s.exec, &s.history, budget, &mut o);
    }
    if let Some(i) = &s.integration {
        let _ = writeln!(
            o,
            "\n{} {} {}  ahead {} behind {}  dirty {}",
            i.branch,
            i.head,
            one_line(&i.subject, 90),
            i.ahead,
            i.behind,
            i.dirty
        );
    }
    // The asks as the cockpit ranks them: what each unblocks, and since when.
    let cock = crate::derive::Cockpit::build(s, cfg);
    let _ = writeln!(o, "\nneeds you: {}", cock.need_count());
    for a in &cock.asks {
        let since = if a.since.is_some() {
            format!(" ({} ago)", ago(a.since))
        } else {
            String::new()
        };
        let _ = writeln!(o, "  {:<9} {}{since}", a.key, one_line(&a.line, 90));
    }
    if let Some(orc) = s.orchestrator.as_ref().filter(|o| o.job.needs_input()) {
        let _ = writeln!(o, "  the orchestrator waits: {}", orc.job.needs);
    }
    for q in s.questions.iter().filter(|q| q.open > 0) {
        let _ = writeln!(
            o,
            "  Q{} {} ({} of {} open)",
            q.number,
            one_line(&q.title, 80),
            q.open,
            q.total
        );
    }
    let _ = writeln!(o, "\npipeline ({} slices)", s.slices.len());
    for sl in &s.slices {
        let _ = writeln!(
            o,
            "  {:<9} {:<8} {:<6} {:<7} {:>6}  {}{}",
            sl.id,
            sl.stage.label(),
            sl.who,
            sl.active.as_deref().unwrap_or(""),
            ago(sl.updated),
            one_line(sl.subject(), 70),
            flags(&sl.flags)
        );
    }
    let _ = writeln!(o, "\nexecutor runs ({})", s.runs.len());
    for k in &s.runs {
        let _ = writeln!(
            o,
            "  {:<9} {:<8} {} exit={:?} wall={} accepted={}  {}",
            k.slice,
            k.executor,
            if k.running { "RUNNING" } else { "done   " },
            k.exit_code,
            k.wall_s.map(|w| span(w as i64)).unwrap_or_else(|| "-".into()),
            k.accepted.as_deref().unwrap_or("-"),
            one_line(&k.last, 60)
        );
    }
    for e in &s.errors {
        let _ = writeln!(o, "! {e}");
    }
    o
}

/// The flags of a slice as a suffix: " [stalled, stale_review]", or "".
fn flags(f: &[caster_contracts::state::Flag]) -> String {
    if f.is_empty() {
        return String::new();
    }
    let words: Vec<String> = f
        .iter()
        .map(|x| {
            serde_json::to_value(x)
                .ok()
                .and_then(|v| v.as_str().map(String::from))
                .unwrap_or_default()
        })
        .collect();
    format!("  [{}]", words.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_names_shorten() {
        assert_eq!(short_model("claude-opus-5-5"), "opus 5.5");
        assert_eq!(short_model("claude-haiku-5-5"), "haiku 5.5");
        assert_eq!(short_model("kimi-k2"), "kimi-k2");
        assert_eq!(short_model(""), "");
    }
}
