//! The longest waits of a transcript, by configurable categories.
//!
//! Every gap between two consecutive conversation lines (user, assistant, queued prompts) is a wait, named by
//! what ended it:
//!
//! - a tool result ends a **tool** wait, detailed as `<tool>: <command, path or pattern>` of the calls it
//!   answers;
//! - an assistant line ends a **model** wait;
//! - a prompt (the owner's, a queued one, or a task notification) ends an **idle** wait, detailed with its
//!   first words.
//!
//! Bookkeeping lines (system, summaries, snapshots, queue operations) are skipped. Consecutive waits of the same
//! category and detail merge. `categories` maps a regular expression over the detail to a category name; the
//! first match wins, and a wait no pattern matches keeps its kind as its category. A pattern that is not a
//! valid expression matches as plain text.

use crate::util::{json_lines, one_line, parse_time};
use caster_contracts::measure::{Timeline, Wait};
use chrono::{DateTime, Utc};
use regex::Regex;
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;

/// The categories `measure timeline` uses: builds and tests, git, subagents, reads, edits and the web.
pub const DEFAULT_CATEGORIES: &[(&str, &str)] = &[
    (
        r"^Bash: .*\b(cargo|npm|npx|pnpm|yarn|pytest|tox|go (test|build)|make|gradle|mvn|dotnet|xtask)\b",
        "build",
    ),
    (r"^Bash: .*\bgit\b", "git"),
    (r"^(Agent|Task)\b", "agent"),
    (r"^(Read|Grep|Glob|LS)\b", "read"),
    (r"^(Edit|Write|MultiEdit|NotebookEdit)\b", "edit"),
    (r"^(WebFetch|WebSearch)\b", "web"),
];

/// [`DEFAULT_CATEGORIES`] as owned pairs.
pub fn default_categories() -> Vec<(String, String)> {
    DEFAULT_CATEGORIES
        .iter()
        .map(|(p, c)| ((*p).to_string(), (*c).to_string()))
        .collect()
}

/// The `n` longest waits; `categories` maps a pattern to a category name.
pub fn longest_waits(path: &Path, n: usize, categories: &[(String, String)]) -> Timeline {
    let mut t = Timeline::default();
    t.path = crate::util::display_path(path);
    let Ok(lines) = json_lines(path) else {
        return t;
    };
    let matchers: Vec<(Matcher, &str)> = categories.iter().map(|(p, c)| (Matcher::new(p), c.as_str())).collect();
    let mut waits = waits_of(&lines);
    for w in &mut waits {
        if let Some((_, c)) = matchers
            .iter()
            .find(|(m, _)| !w.detail.is_empty() && m.is_match(&w.detail))
        {
            w.category = (*c).to_string();
        }
    }
    let stamps: Vec<DateTime<Utc>> = lines
        .iter()
        .filter_map(|v| v["timestamp"].as_str().and_then(parse_time))
        .collect();
    if let (Some(first), Some(last)) = (stamps.iter().min(), stamps.iter().max()) {
        t.total_minutes = minutes(*first, *last);
    }
    waits.sort_by(|a, b| b.minutes.total_cmp(&a.minutes).then(a.start.cmp(&b.start)));
    waits.truncate(n);
    t.waits = waits;
    t
}

enum Matcher {
    Re(Regex),
    Text(String),
}

impl Matcher {
    fn new(p: &str) -> Self {
        Regex::new(p).map_or_else(|_| Matcher::Text(p.to_string()), Matcher::Re)
    }

    fn is_match(&self, s: &str) -> bool {
        match self {
            Matcher::Re(r) => r.is_match(s),
            Matcher::Text(t) => s.contains(t.as_str()),
        }
    }
}

/// What ended a gap.
fn ended_by(v: &Value, tools: &HashMap<String, String>) -> Option<(&'static str, String)> {
    match v["type"].as_str()? {
        "assistant" => Some(("model", String::new())),
        "attachment" => {
            let a = &v["attachment"];
            (a["type"] == "queued_command").then(|| ("idle", one_line(a["prompt"].as_str().unwrap_or(""), 80)))
        }
        "user" => match &v["message"]["content"] {
            Value::Array(blocks) if blocks.iter().any(|b| b["type"] == "tool_result") => {
                let mut names: Vec<String> = blocks
                    .iter()
                    .filter_map(|b| b["tool_use_id"].as_str())
                    .map(|id| tools.get(id).cloned().unwrap_or_else(|| "tool".to_string()))
                    .collect();
                names.dedup();
                Some(("tool", names.join(", ")))
            }
            Value::Array(blocks) => {
                let text: Vec<&str> = blocks.iter().filter_map(|b| b["text"].as_str()).collect();
                Some(("idle", one_line(&text.join(" "), 80)))
            }
            Value::String(s) => Some(("idle", one_line(s, 80))),
            _ => None,
        },
        _ => None,
    }
}

/// Every wait, in order, merged where consecutive waits share a category and detail.
fn waits_of(lines: &[Value]) -> Vec<Wait> {
    let mut tools: HashMap<String, String> = HashMap::new();
    let mut out: Vec<Wait> = Vec::new();
    let mut prev: Option<DateTime<Utc>> = None;
    for v in lines {
        if v["type"] == "assistant" {
            for b in v["message"]["content"].as_array().into_iter().flatten() {
                if b["type"] == "tool_use"
                    && let Some(id) = b["id"].as_str()
                {
                    tools.insert(id.to_string(), describe(b));
                }
            }
        }
        let Some(when) = v["timestamp"].as_str().and_then(parse_time) else {
            continue;
        };
        let Some((kind, detail)) = ended_by(v, &tools) else {
            continue;
        };
        if let Some(start) = prev
            && when > start
        {
            match out.last_mut() {
                Some(last) if last.category == kind && last.detail == detail && last.end == Some(start) => {
                    last.end = Some(when);
                    last.minutes = minutes(last.start.unwrap_or(start), when);
                }
                _ => {
                    let mut w = Wait::default();
                    w.start = Some(start);
                    w.end = Some(when);
                    w.minutes = minutes(start, when);
                    w.category = kind.to_string();
                    w.detail = detail;
                    out.push(w);
                }
            }
        }
        prev = Some(prev.map_or(when, |p| p.max(when)));
    }
    out
}

/// `<tool>: <what>` for a tool call: the command first (it is what a category matches), then a path, a
/// pattern, a description.
fn describe(b: &Value) -> String {
    let name = b["name"].as_str().unwrap_or("tool");
    let i = &b["input"];
    let what = [
        "command",
        "file_path",
        "path",
        "pattern",
        "url",
        "query",
        "description",
        "subagent_type",
    ]
    .iter()
    .find_map(|k| i[*k].as_str().filter(|s| !s.trim().is_empty()))
    .unwrap_or("");
    if what.is_empty() {
        name.to_string()
    } else {
        one_line(&format!("{name}: {what}"), 120)
    }
}

fn minutes(a: DateTime<Utc>, b: DateTime<Utc>) -> f64 {
    (b - a).num_milliseconds() as f64 / 60_000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/transcripts")
            .join(name)
    }

    #[test]
    fn claude_timeline_longest_waits_by_category() {
        let t = longest_waits(&fixture("lane.jsonl"), 3, &default_categories());
        assert!((t.total_minutes - 30.0).abs() < 1e-9, "{}", t.total_minutes);
        let got: Vec<(&str, &str, f64)> = t
            .waits
            .iter()
            .map(|w| (w.category.as_str(), w.detail.as_str(), (w.minutes * 60.0).round()))
            .collect();
        assert_eq!(
            got,
            [
                ("idle", "go on", 1230.0),
                ("build", "Bash: cargo test --workspace", 480.0),
                ("model", "", 38.0),
            ]
        );
        assert_eq!(t.waits[0].start, parse_time("2026-11-01T10:09:30Z"));
        assert_eq!(t.waits[0].end, parse_time("2026-11-01T10:30:00Z"));

        let plain = longest_waits(&fixture("lane.jsonl"), 10, &[]);
        assert_eq!(plain.waits[1].category, "tool", "no pattern: the kind is the category");
        assert_eq!(plain.waits.len(), 6);
        let custom = [("cargo test".to_string(), "tests".to_string())];
        assert_eq!(
            longest_waits(&fixture("lane.jsonl"), 2, &custom).waits[1].category,
            "tests"
        );
        let bad = [("(".to_string(), "x".to_string())];
        assert_eq!(longest_waits(&fixture("lane.jsonl"), 2, &bad).waits[1].category, "tool");
    }

    #[test]
    fn claude_timeline_of_a_missing_file_is_empty() {
        let t = longest_waits(Path::new("no-such-transcript.jsonl"), 5, &[]);
        assert!(t.waits.is_empty());
        assert_eq!(t.total_minutes, 0.0);
    }
}
