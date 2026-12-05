//! Lane reports (architecture §6.6), parsed with lenient keys.
//!
//! A report is the lane's final message: at most `report_max_lines` lines of `Key: value`. Keys are matched
//! without case, list markers or bold marks, with common synonyms (`ID` for `Slice`, `SHA` for `Commit` …). Text
//! before the report is skipped: the report starts at its last `Slice:` line, or at its first known key. A
//! line that is not `Key: value` continues the value above it, and a blank line followed by prose ends the
//! report.

use crate::FormatError;
use caster_contracts::report::{Accepted, LaneReport};
use regex::Regex;
use std::sync::LazyLock;

/// The report's fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Key {
    Slice,
    Commit,
    Accepted,
    Changed,
    Numbers,
    Deviations,
    Open,
    Gate,
}

fn key_of(raw: &str) -> Option<Key> {
    let k = raw
        .trim()
        .trim_matches(|c: char| c == '*' || c == '_' || c == '`')
        .trim()
        .to_ascii_lowercase();
    Some(match k.as_str() {
        "slice" | "id" | "lane" | "slice id" => Key::Slice,
        "commit" | "sha" | "head" | "commits" => Key::Commit,
        "accepted" | "acceptance" | "accept" => Key::Accepted,
        "changed" | "changes" | "files" | "files changed" => Key::Changed,
        "numbers" | "number" | "metrics" | "measurements" | "tests" => Key::Numbers,
        "deviations" | "deviation" => Key::Deviations,
        "open" | "open items" | "blockers" | "open questions" => Key::Open,
        "gate" => Key::Gate,
        _ => return None,
    })
}

/// `Key: value`, with an optional list marker and bold key.
static KEY_LINE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*(?:[-*+]\s+)?(\*\*|__)?([A-Za-z][A-Za-z ]{0,24}?)(?:\*\*|__)?\s*:(?:\*\*|__)?\s*(.*)$")
        .expect("key line")
});
static DIFFSTAT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(\s*\+\d+\s*-\d+\s*\)").expect("diffstat"));

/// Parses a lane report of at most `max_lines` lines (0: no limit).
pub fn parse_lane_report(text: &str, max_lines: usize) -> Result<LaneReport, FormatError> {
    parse_lane_report_with_problems(text, max_lines).map(|(r, _)| r)
}

/// [`parse_lane_report`], with the problems the lenient reading met: unknown keys, an `Accepted:` value that is
/// not yes, partly or no, a `Commit:` that is not a SHA. A problem does not fail the parse.
pub fn parse_lane_report_with_problems(text: &str, max_lines: usize) -> Result<(LaneReport, Vec<String>), FormatError> {
    parse_lane_report_stated(text, max_lines).map(|(r, problems, _)| (r, problems))
}

/// [`parse_lane_report_with_problems`], with whether the report states its acceptance in the contract's words: it
/// has an `Accepted:` line, and the first word of each is yes, partly or no. A report that does not keeps the
/// default `no`, or a synonym's reading (`none` and `not` read `no`), which its lane may never have meant.
pub fn parse_lane_report_stated(text: &str, max_lines: usize) -> Result<(LaneReport, Vec<String>, bool), FormatError> {
    let text = text.replace("\r\n", "\n");
    let lines: Vec<&str> = text.lines().collect();
    let parsed: Vec<Option<(Option<Key>, &str, String)>> = lines
        .iter()
        .map(|l| {
            KEY_LINE.captures(l).map(|c| {
                (
                    key_of(&c[2]),
                    c.get(2).map_or("", |m| m.as_str()),
                    c[3].trim().to_string(),
                )
            })
        })
        .collect();
    let is_key = |i: usize| matches!(&parsed[i], Some((Some(_), _, _)));
    let start = (0..lines.len())
        .rev()
        .find(|&i| matches!(&parsed[i], Some((Some(Key::Slice), _, _))))
        .or_else(|| (0..lines.len()).find(|&i| is_key(i)))
        .ok_or_else(|| FormatError::Missing("a lane report (`Slice:` … `Gate:` lines)".into()))?;

    // The report's lines: from `start` to a blank line that is not followed by another known key.
    let mut end = lines.len();
    let mut i = start;
    while i < lines.len() {
        if lines[i].trim().is_empty() {
            let next = (i + 1..lines.len()).find(|&j| !lines[j].trim().is_empty());
            match next {
                Some(j) if is_key(j) => i = j,
                _ => {
                    end = i;
                    break;
                }
            }
            continue;
        }
        i += 1;
    }
    let count = lines[start..end].iter().filter(|l| !l.trim().is_empty()).count();
    if max_lines > 0 && count > max_lines {
        return Err(FormatError::Invalid(format!(
            "the report has {count} lines, over the limit of {max_lines}"
        )));
    }

    let mut fields: Vec<(Key, String)> = Vec::new();
    let mut problems: Vec<String> = Vec::new();
    for (idx, (line, p)) in lines.iter().zip(parsed.iter()).enumerate().take(end).skip(start) {
        if line.trim().is_empty() {
            continue;
        }
        match p {
            Some((Some(k), _, v)) => fields.push((*k, v.clone())),
            Some((None, raw, _)) if raw.split_whitespace().count() <= 2 => {
                problems.push(format!("unknown key `{}`", raw.trim()));
            }
            _ => match fields.last_mut() {
                Some((_, v)) => {
                    if !v.is_empty() {
                        v.push(' ');
                    }
                    v.push_str(line.trim());
                }
                None => problems.push(format!("line {} is not `Key: value`", idx + 1)),
            },
        }
    }

    let mut r = LaneReport::default();
    let mut stated = None;
    for (k, v) in fields {
        match k {
            Key::Slice => {
                let t = first_token(&v).trim_matches(|c: char| "*`'\",;".contains(c));
                r.slice = if is_none(t) { String::new() } else { t.to_string() };
            }
            Key::Commit => {
                let t = first_token(&v).trim_matches(|c: char| !c.is_ascii_alphanumeric());
                if is_none(t) {
                    r.sha = String::new();
                } else if t.len() >= 7 && t.len() <= 64 && t.chars().all(|c| c.is_ascii_hexdigit()) {
                    r.sha = t.to_ascii_lowercase();
                } else {
                    problems.push(format!("`Commit:` value `{t}` is not a SHA"));
                }
            }
            Key::Accepted => {
                match accepted_of(&v) {
                    Some(a) => r.accepted = a,
                    None => problems.push("`Accepted:` is not yes, partly or no".into()),
                }
                let word = matches!(first_word(&v).as_str(), "yes" | "partly" | "no");
                stated = Some(stated.unwrap_or(true) && word);
            }
            Key::Changed => r.changed = list(&DIFFSTAT.replace_all(&v, ""), &[',', ';']),
            Key::Numbers => r.numbers = list(&v, &[';']),
            Key::Deviations => r.deviations = list(&v, &[';']),
            Key::Open => r.open = list(&v, &[';']),
            Key::Gate => {
                r.gate = if is_none(v.trim()) {
                    String::new()
                } else {
                    v.trim().to_string()
                };
            }
        }
    }
    Ok((r, problems, stated == Some(true)))
}

/// The report in its canonical layout, which [`parse_lane_report`] reads back.
pub fn render(r: &LaneReport) -> String {
    let or_none = |s: String| if s.is_empty() { "none".to_string() } else { s };
    let accepted = match r.accepted {
        Accepted::Yes => "yes",
        Accepted::Partly => "partly",
        _ => "no",
    };
    format!(
        "Slice: {}\nCommit: {}\nAccepted: {accepted}\nChanged: {}\nNumbers: {}\nDeviations: {}\nOpen: {}\nGate: {}\n",
        or_none(r.slice.clone()),
        or_none(r.sha.clone()),
        or_none(r.changed.join(", ")),
        or_none(r.numbers.join("; ")),
        or_none(r.deviations.join("; ")),
        or_none(r.open.join("; ")),
        or_none(r.gate.clone()),
    )
}

fn first_token(v: &str) -> &str {
    v.split_whitespace().next().unwrap_or("")
}

fn is_none(v: &str) -> bool {
    let v = v.trim().trim_end_matches('.').to_ascii_lowercase();
    matches!(
        v.as_str(),
        "" | "none" | "-" | "—" | "n/a" | "na" | "nothing" | "no commit"
    )
}

/// The first word of a value, in lower case: its leading run of ASCII letters.
fn first_word(v: &str) -> String {
    v.trim()
        .split(|c: char| !c.is_ascii_alphabetic())
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn accepted_of(v: &str) -> Option<Accepted> {
    match first_word(v).as_str() {
        "yes" | "y" | "true" | "passed" | "pass" | "ok" | "accepted" | "full" | "fully" => Some(Accepted::Yes),
        "partly" | "partial" | "partially" | "some" => Some(Accepted::Partly),
        "no" | "n" | "false" | "failed" | "fail" | "not" | "none" => Some(Accepted::No),
        _ => None,
    }
}

fn list(v: &str, seps: &[char]) -> Vec<String> {
    if is_none(v) {
        return Vec::new();
    }
    v.split(|c| seps.contains(&c))
        .map(|s| s.trim().trim_end_matches('.').trim())
        .filter(|s| !s.is_empty() && !is_none(s))
        .map(str::to_string)
        .collect()
}
