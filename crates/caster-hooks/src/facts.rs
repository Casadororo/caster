//! Fact sentences for `additionalContext` (architecture §6.4, §10.4): states, counts and IDs, never a `do`
//! payload or an imperative. The StatusCard comes from the injected `card` function; this module only words it.

use caster_contracts::economy::Verdict;
use caster_contracts::state::{ActionKind, HoldState, NextAction, RunKind, StatusCard};
use chrono::{DateTime, Utc};

/// The most characters of the card's text (architecture §6.4, R-CTX-01).
pub(crate) const CARD_TEXT_MAX: usize = 1500;
/// The most IDs one list of the text names.
const LIST_MAX: usize = 6;

/// The hold as one sentence: "Work on hold since 14:05 (reason)."
pub(crate) fn hold_sentence(h: &HoldState) -> Option<String> {
    if !h.active {
        return None;
    }
    let since = h
        .since
        .map(|t| format!(" since {}", t.format("%H:%M UTC")))
        .unwrap_or_default();
    let reason = h
        .reason
        .as_deref()
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .map(|r| format!(" ({})", caster_io::text::one_line(r, 120)))
        .unwrap_or_default();
    Some(format!("Work on hold{since}{reason}."))
}

fn verdict_word(v: Verdict) -> &'static str {
    match v {
        Verdict::Slow => "slow",
        Verdict::Hold => "hold",
        _ => "go",
    }
}

fn kind_word(k: RunKind) -> &'static str {
    match k {
        RunKind::Workflow => "workflow",
        RunKind::Executor => "executor",
        _ => "agent",
    }
}

/// `a, b, c +2 more`.
fn list(ids: &[String]) -> String {
    let shown: Vec<&str> = ids.iter().take(LIST_MAX).map(String::as_str).collect();
    let mut s = shown.join(", ");
    if ids.len() > LIST_MAX {
        s.push_str(&format!(" +{} more", ids.len() - LIST_MAX));
    }
    s
}

/// The fact a `next` action stands for, without its payload.
pub(crate) fn action_fact(a: &NextAction) -> String {
    let id = a.id.as_deref().unwrap_or("");
    let why = caster_io::text::one_line(&a.why, 100);
    match a.kind {
        ActionKind::Push => format!("Commits are ready to push ({why})."),
        ActionKind::Merge => format!("{id} is ready to merge ({why})."),
        ActionKind::Decide => format!("{id} has findings to decide ({why})."),
        ActionKind::Review => format!("{id} is ready for review ({why})."),
        ActionKind::Resume | ActionKind::Relaunch => format!("{id} was cut ({why})."),
        ActionKind::CheckStalled => format!("{id} is stalled ({why})."),
        ActionKind::CheckRun => format!("The executor run of {id} needs a check ({why})."),
        ActionKind::Launch => format!("{id} is ready to launch ({why})."),
        ActionKind::LaunchExecutor => format!("{id} is ready for its executor ({why})."),
        ActionKind::Brief => format!("{id} has no brief yet ({why})."),
        ActionKind::AskOwner => format!("The owner is needed: {why}."),
        _ => format!("{id}: {why}."),
    }
}

fn plural<'a>(n: u32, one: &'a str, many: &'a str) -> &'a str {
    if n == 1 { one } else { many }
}

fn at(t: DateTime<Utc>) -> String {
    t.format("%Y-%m-%d %H:%M UTC").to_string()
}

/// The card as fact sentences, at most [`CARD_TEXT_MAX`] characters with `extra` facts appended; lines are dropped
/// from the least important up when the text would be longer.
pub(crate) fn card_text(c: &StatusCard, extra: &[String]) -> String {
    let mut lines: Vec<(u8, String)> = Vec::new();
    let i = &c.integration;
    lines.push((
        0,
        format!(
            "Project {} at {}: {} at {}, {} ahead and {} behind the remote, {} changed {}.",
            c.project,
            at(c.at),
            i.branch,
            if i.head.is_empty() { "(none)" } else { i.head.as_str() },
            i.ahead,
            i.behind,
            i.dirty,
            plural(i.dirty, "path", "paths")
        ),
    ));
    if let Some(h) = hold_sentence(&c.hold) {
        lines.push((0, h));
    }
    let b = &c.budget;
    let mut budget = format!("Budget verdict: {}", verdict_word(b.verdict));
    if let Some(p) = b.window_used_pct {
        budget.push_str(&format!(", window {p} % used"));
    }
    if !b.pace.is_empty() {
        budget.push_str(&format!(", pace {}", b.pace));
    }
    if let Some(m) = b.resets_in_min {
        budget.push_str(&format!(", resets in {m} min"));
    }
    budget.push('.');
    lines.push((1, budget));
    if c.running.is_empty() {
        lines.push((2, "Nothing is running.".into()));
    } else {
        let items: Vec<String> = c
            .running
            .iter()
            .take(LIST_MAX)
            .map(|r| {
                let stalled = if r.stalled { ", stalled" } else { "" };
                format!(
                    "{} ({}, {} min, {}{stalled})",
                    r.id,
                    kind_word(r.kind),
                    r.age_min,
                    r.state
                )
            })
            .collect();
        lines.push((2, format!("Running: {}.", items.join("; "))));
    }
    let r = &c.ready;
    let mut ready: Vec<String> = Vec::new();
    for (word, ids) in [
        ("to merge", &r.merge),
        ("to decide", &r.decide),
        ("to review", &r.review),
        ("to launch", &r.launch),
        ("to brief", &r.brief),
    ] {
        if !ids.is_empty() {
            ready.push(format!("{word} {}", list(ids)));
        }
    }
    if r.push > 0 {
        ready.push(format!("{} {} to push", r.push, plural(r.push, "commit", "commits")));
    }
    if !ready.is_empty() {
        lines.push((2, format!("Ready: {}.", ready.join("; "))));
    }
    let o = &c.owner;
    if o.open_questions > 0 || !o.gates_waiting.is_empty() || !o.protected_waiting.is_empty() {
        let mut s = format!(
            "Owner: {} open {}",
            o.open_questions,
            plural(o.open_questions, "question", "questions")
        );
        if !o.gates_waiting.is_empty() {
            s.push_str(&format!("; gates waiting for sign-off: {}", list(&o.gates_waiting)));
        }
        if !o.protected_waiting.is_empty() {
            s.push_str(&format!(
                "; protected paths waiting for allow-protected: {}",
                list(&o.protected_waiting)
            ));
        }
        s.push('.');
        lines.push((3, s));
    }
    for e in &c.executors {
        let mut s = format!("Executor {}", e.name);
        match &e.running {
            Some(id) => s.push_str(&format!(" runs {id}")),
            None => s.push_str(" is idle"),
        }
        if let Some(p) = e.window_used_pct {
            s.push_str(&format!(", window {p} % used"));
        }
        s.push('.');
        lines.push((4, s));
    }
    for a in &c.next {
        lines.push((3, action_fact(a)));
    }
    for w in c.warnings.iter().take(LIST_MAX) {
        lines.push((
            5,
            format!("Warning: {}.", caster_io::text::one_line(w.trim_end_matches('.'), 120)),
        ));
    }
    for e in extra {
        lines.push((1, e.clone()));
    }
    fit(lines, CARD_TEXT_MAX)
}

/// Joins the lines, dropping the least important (highest rank, latest first) until the text fits.
fn fit(mut lines: Vec<(u8, String)>, max: usize) -> String {
    loop {
        let text = lines.iter().map(|(_, l)| l.as_str()).collect::<Vec<_>>().join("\n");
        if text.chars().count() <= max || lines.len() <= 1 {
            return if text.chars().count() <= max {
                text
            } else {
                caster_io::text::one_line(&text, max)
            };
        }
        let Some(worst) = lines
            .iter()
            .enumerate()
            .max_by_key(|(i, (rank, _))| (*rank, *i))
            .map(|(i, _)| i)
        else {
            return caster_io::text::one_line(&text, max);
        };
        if lines[worst].0 == 0 {
            // Only the headline facts are left; cut the text instead of dropping them.
            return caster_io::text::one_line(&text, max);
        }
        lines.remove(worst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use caster_contracts::state::{ActionDo, RunningItem};

    fn card() -> StatusCard {
        let mut c = StatusCard::default();
        c.project = "acme".into();
        c.at = caster_op::fakes::epoch();
        c.integration.branch = "main".into();
        c.integration.head = "4be1c07".into();
        c.hold.active = true;
        c.hold.since = Some(caster_op::fakes::epoch());
        c.hold.reason = Some("ci red".into());
        let mut r = RunningItem::default();
        r.id = "G2-S3".into();
        r.age_min = 74;
        r.state = "working".into();
        c.running.push(r);
        c.ready.merge = vec!["G1-S4".into()];
        c.ready.push = 1;
        let mut a = NextAction::default();
        a.kind = ActionKind::Merge;
        a.id = Some("G1-S4".into());
        a.why = "reviewed, 3/3 decided".into();
        let mut d = ActionDo::default();
        d.agent = Some("caster:merger".into());
        d.prompt = Some("Merge G1-S4: caster merge stage G1-S4".into());
        a.do_ = d;
        c.next.push(a);
        c
    }

    #[test]
    fn card_text_states_facts_without_payloads() {
        let t = card_text(&card(), &[]);
        assert!(t.contains("Work on hold since 14:02 UTC (ci red)."), "{t}");
        assert!(t.contains("G1-S4 is ready to merge (reviewed, 3/3 decided)."), "{t}");
        assert!(t.contains("Running: G2-S3 (agent, 74 min, working)."), "{t}");
        assert!(!t.contains("caster merge stage"), "no do payload: {t}");
        assert!(!t.contains("caster:merger"), "no do payload: {t}");
    }

    #[test]
    fn card_text_names_protected_waiting() {
        let mut c = card();
        c.owner.protected_waiting = vec!["G2-S6".into()];
        c.owner.needs_owner = true;
        let t = card_text(&c, &[]);
        assert!(
            t.contains("Owner: 0 open questions; protected paths waiting for allow-protected: G2-S6."),
            "{t}"
        );
        c.owner.open_questions = 1;
        c.owner.gates_waiting = vec!["release-1".into()];
        let t = card_text(&c, &[]);
        assert!(
            t.contains(
                "Owner: 1 open question; gates waiting for sign-off: release-1; protected paths waiting for \
                 allow-protected: G2-S6."
            ),
            "{t}"
        );
        assert!(!card_text(&card(), &[]).contains("protected"));
    }

    #[test]
    fn card_text_fits_the_budget() {
        let mut c = card();
        c.warnings = (0..50)
            .map(|i| format!("warning number {i} with some padding text"))
            .collect();
        c.ready.launch = (0..40).map(|i| format!("G9-S{i}")).collect();
        c.owner.open_questions = 12;
        c.owner.gates_waiting = (0..40).map(|i| format!("release-{i}")).collect();
        c.owner.protected_waiting = (0..40).map(|i| format!("G8-S{i}")).collect();
        let t = card_text(&c, &["A cut was recorded.".into()]);
        assert!(t.chars().count() <= CARD_TEXT_MAX, "{}", t.len());
        assert!(t.contains("Work on hold"));
        assert!(t.contains("A cut was recorded."));
    }
}
