//! `STATUS.md` lines (architecture §6.6), one per merge:
//! `- 2026-11-01 G1-S2 merged (claude 9c1e2d4): <summary>. Review 47/60; 3 fixed, 1 later.`

use crate::FormatError;
use crate::secrets;
use caster_contracts::owner::StatusEntry;
use regex::Regex;
use std::sync::LazyLock;

static LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^- (\S+) (\S+) merged \((?:(\S+) )?(\S+)\): (.*?)\.(?: Review (\S+);)?(?: (\d+) fixed, (\d+) later\.)?\s*$",
    )
    .expect("status line")
});

/// The STATUS line of a merge. The review part is `Review <score>; <n> fixed, <m> later.` with a score, the
/// counts alone without one, and absent when there is neither. Secret values are redacted; [`line_checked`]
/// refuses them instead.
pub fn line(e: &StatusEntry) -> String {
    secrets::redact(&render(e))
}

/// [`line`], refusing with [`FormatError::Secret`] when the summary carries a secret.
pub fn line_checked(e: &StatusEntry) -> Result<String, FormatError> {
    let l = render(e);
    secrets::check(&l)?;
    Ok(l)
}

/// The file with `line` appended as its last line.
pub fn append(text: &str, line: &str) -> String {
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out = String::from(text);
    if !out.is_empty() && !out.ends_with('\n') {
        out.push_str(nl);
    }
    out.push_str(line.trim_end_matches(['\r', '\n']));
    out.push_str(nl);
    out
}

/// Reads a STATUS line written by [`line`]; `None` for any other line.
pub fn parse_line(l: &str) -> Option<StatusEntry> {
    let c = LINE.captures(l.trim_end())?;
    let mut e = StatusEntry::default();
    e.date = c[1].to_string();
    e.id = c[2].to_string();
    e.executor = c.get(3).map_or(String::new(), |m| m.as_str().to_string());
    e.sha7 = c[4].to_string();
    e.summary = c[5].to_string();
    e.review_score = c.get(6).map(|m| m.as_str().to_string());
    e.fixed = c.get(7).and_then(|m| m.as_str().parse().ok()).unwrap_or(0);
    e.later = c.get(8).and_then(|m| m.as_str().parse().ok()).unwrap_or(0);
    Some(e)
}

fn render(e: &StatusEntry) -> String {
    let who = if e.executor.is_empty() {
        e.sha7.clone()
    } else {
        format!("{} {}", e.executor, e.sha7)
    };
    let summary = one_line(&e.summary);
    let summary = summary.trim_end_matches('.');
    let mut s = format!("- {} {} merged ({who}): {summary}.", e.date, e.id);
    match e.review_score.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        Some(score) => s.push_str(&format!(" Review {score}; {} fixed, {} later.", e.fixed, e.later)),
        None if e.fixed + e.later > 0 => s.push_str(&format!(" {} fixed, {} later.", e.fixed, e.later)),
        None => {}
    }
    s
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}
