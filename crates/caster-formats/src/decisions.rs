//! The append-only `DECISIONS.md` (architecture §6.6). An entry is a heading
//! `## 2026-11-01 — Q3 Retry policy` and a line
//! `Decision: b — <text>. Source: owner prompt (session 1a2b…). Affects: G2-S4.`
//!
//! The file only grows: [`append`] adds bytes after the existing ones and never rewrites them, and `doctor DEC001`
//! checks the history with [`is_append_only`].

use crate::FormatError;
use crate::secrets;
use caster_contracts::owner::DecisionEntry;
use regex::Regex;
use std::sync::LazyLock;

static HEADING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^##\s+(\d{4}-\d{2}-\d{2})\s+(?:—|–|--?)\s+(?:Q(\d+)\s+)?(.*?)\s*$").expect("heading")
});
static BODY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^Decision:\s*(?:([A-Za-z0-9_\-]{1,12})\s+—\s+)?(.*?)(?:\s+Source:\s*(.*?))?(?:\s+Affects:\s*(.*?))?\s*$",
    )
    .expect("body")
});

/// The file with the entry appended. Secret values are redacted; [`append_checked`] refuses them instead.
pub fn append(text: &str, e: &DecisionEntry) -> String {
    join(text, &secrets::redact(&render_entry(e)))
}

/// [`append`], refusing with [`FormatError::Secret`] when the entry carries a secret.
pub fn append_checked(text: &str, e: &DecisionEntry) -> Result<String, FormatError> {
    let entry = render_entry(e);
    secrets::check(&entry)?;
    Ok(join(text, &entry))
}

/// `text`, a separator and the entry, in the file's line endings.
fn join(text: &str, entry: &str) -> String {
    let mut out = String::from(text);
    out.push_str(&separator(text));
    if text.contains("\r\n") {
        out.push_str(&entry.replace('\n', "\r\n"));
    } else {
        out.push_str(entry);
    }
    out
}

/// The entries of the file, in order. Headings that are not dated entries (the file's title) are skipped.
pub fn parse(text: &str) -> Vec<DecisionEntry> {
    let norm = text.replace("\r\n", "\n");
    let mut out: Vec<DecisionEntry> = Vec::new();
    let mut body: Option<String> = None;
    let mut cur: Option<DecisionEntry> = None;
    let finish = |cur: &mut Option<DecisionEntry>, body: &mut Option<String>, out: &mut Vec<DecisionEntry>| {
        if let Some(mut e) = cur.take() {
            if let Some(b) = body.take() {
                read_body(&mut e, &b);
            }
            out.push(e);
        }
        *body = None;
    };
    for line in norm.lines() {
        if line.starts_with("## ") || line.starts_with("# ") {
            finish(&mut cur, &mut body, &mut out);
            if let Some(c) = HEADING.captures(line) {
                let mut e = DecisionEntry::default();
                e.date = c[1].to_string();
                e.question = c.get(2).and_then(|m| m.as_str().parse().ok());
                e.title = c[3].to_string();
                cur = Some(e);
            }
            continue;
        }
        if cur.is_none() {
            continue;
        }
        let t = line.trim();
        match body.as_mut() {
            None if t.starts_with("Decision:") => body = Some(t.to_string()),
            Some(b) if !t.is_empty() => {
                b.push(' ');
                b.push_str(t);
            }
            _ => {}
        }
    }
    finish(&mut cur, &mut body, &mut out);
    out
}

/// Whether `new` only appends to `old`: `old` (line endings normalised, trailing blank space ignored) is a prefix
/// of `new` that ends at a line boundary, so no existing line was edited.
pub fn is_append_only(old: &str, new: &str) -> bool {
    let old = old.replace("\r\n", "\n");
    let new = new.replace("\r\n", "\n");
    let kept = old.trim_end();
    if kept.is_empty() {
        return true;
    }
    match new.strip_prefix(kept) {
        Some(rest) => rest.is_empty() || rest.starts_with('\n'),
        None => false,
    }
}

/// One entry: its heading and its `Decision:` line, followed by a newline.
pub fn render_entry(e: &DecisionEntry) -> String {
    let mut h = format!("## {} — ", one_line(&e.date));
    if let Some(q) = e.question {
        h.push_str(&format!("Q{q} "));
    }
    h.push_str(&one_line(&e.title));
    let mut b = String::from("Decision: ");
    if let Some(c) = e.choice.as_deref().map(one_line).filter(|c| !c.is_empty()) {
        b.push_str(&c);
        b.push_str(" — ");
    }
    b.push_str(&sentence(&e.text));
    let source = one_line(&e.source);
    if !source.is_empty() {
        b.push_str(" Source: ");
        b.push_str(&sentence(&source));
    }
    let affects: Vec<String> = e
        .affects
        .iter()
        .map(|a| one_line(a))
        .filter(|a| !a.is_empty())
        .collect();
    if !affects.is_empty() {
        b.push_str(" Affects: ");
        b.push_str(&affects.join(", "));
        b.push('.');
    }
    format!("{}\n{}\n", h.trim_end(), b)
}

/// What goes between the existing text and a new entry: a newline to end the last line, then one blank line.
fn separator(text: &str) -> String {
    if text.trim().is_empty() {
        return String::new();
    }
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    if text.ends_with("\n\n") || text.ends_with("\r\n\r\n") {
        String::new()
    } else if text.ends_with('\n') {
        nl.to_string()
    } else {
        format!("{nl}{nl}")
    }
}

fn read_body(e: &mut DecisionEntry, b: &str) {
    let Some(c) = BODY.captures(b) else { return };
    e.choice = c.get(1).map(|m| m.as_str().to_string());
    e.text = strip_period(&c[2]);
    e.source = c.get(3).map_or(String::new(), |m| strip_period(m.as_str()));
    e.affects = c.get(4).map_or(Vec::new(), |m| {
        strip_period(m.as_str())
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect()
    });
}

/// The text as a sentence: one line, ending with a period unless it already ends with `.`, `!` or `?`.
fn sentence(s: &str) -> String {
    let s = one_line(s);
    if s.ends_with(['.', '!', '?']) {
        s
    } else {
        format!("{s}.")
    }
}

fn strip_period(s: &str) -> String {
    let s = s.trim();
    s.strip_suffix('.').unwrap_or(s).trim_end().to_string()
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}
