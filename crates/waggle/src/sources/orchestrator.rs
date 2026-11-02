//! The orchestrator: the background job named in the config (by name or short id) and the tail of its own transcript
//! (`<claude_home>/projects/<project>/<session>.jsonl`), turned into a feed: what the owner wrote, what the
//! orchestrator answered, its tool calls, agents reporting back, turns ending. The transcript grows to hundreds of
//! megabytes, so only its last megabytes are read at first; after that only what was appended is parsed, from the
//! byte where the last read stopped. A transcript that shrank or was replaced is read again from its tail.

use super::agents::describe_tool;
use super::parse_time;
use crate::model::{Feed, FeedItem, Job};
use crate::report::span;
use chrono::{DateTime, Duration, Utc};
use serde_json::Value;
use std::collections::HashMap;

/// Notification key ("<task id>/<status>") -> when it was last seen.
type Seen = HashMap<String, Option<DateTime<Utc>>>;
use std::path::{Path, PathBuf};

/// How much of the transcript's end is read at first.
const TAIL_BYTES: u64 = 16 * 1024 * 1024;
/// How many feed items are kept.
const FEED_MAX: usize = 400;
/// How many of the owner's and the orchestrator's messages are kept apart from the feed, so tool calls never crowd
/// out what the asks are read from.
const TALK_MAX: usize = 1500;

/// The orchestrator's job: `jobs` come sorted live first, newest first, so a restarted orchestrator wins.
pub fn pick<'a>(jobs: &'a [Job], name: &str) -> Option<&'a Job> {
    jobs.iter().find(|j| is_orchestrator(j, name))
}

pub fn is_orchestrator(j: &Job, name: &str) -> bool {
    !name.is_empty() && (j.name == name || j.short == name)
}

#[derive(Debug, Clone, Default)]
pub struct Parsed {
    pub feed: Vec<FeedItem>,
    /// The owner's and the orchestrator's messages only (You and Said): a longer window than the feed.
    pub talk: Vec<FeedItem>,
    pub recap: String,
    pub recap_at: Option<DateTime<Utc>>,
    pub model: String,
    pub context: u64,
    pub last: Option<DateTime<Utc>>,
    pub turn_since: Option<DateTime<Utc>>,
    /// Task id (a subagent's id) -> when it last reported that it ended (finished, stopped, failed). A subagent
    /// stopped by the orchestrator never marks itself finished; this is how waggle knows it no longer runs.
    pub ended: HashMap<String, DateTime<Utc>>,
}

/// Has this subagent ended? It reported an end, and wrote nothing after it (a resumed agent writes again).
pub fn has_ended(ended: &HashMap<String, DateTime<Utc>>, id: &str, last: Option<DateTime<Utc>>) -> bool {
    ended
        .get(id)
        .is_some_and(|t| last.is_none_or(|l| l <= *t + Duration::minutes(1)))
}

/// A parse in progress: what was read so far, and what reading on needs to remember.
#[derive(Default)]
struct Parser {
    p: Parsed,
    seen: Seen,
}

/// Where the last read of a transcript stopped.
struct Cursor {
    path: PathBuf,
    /// The byte after the last whole line parsed.
    offset: u64,
    /// The file's creation time: a replaced transcript has a new one.
    created: Option<std::time::SystemTime>,
    parser: Parser,
}

#[derive(Default)]
pub struct TranscriptReader {
    paths: HashMap<String, Option<PathBuf>>,
    cursor: Option<Cursor>,
}

impl TranscriptReader {
    pub fn read(&mut self, claude_home: &Path, session_id: &str) -> Parsed {
        let Some(path) = self.path(claude_home, session_id) else {
            return Parsed::default();
        };
        let Ok(meta) = std::fs::metadata(&path) else {
            return Parsed::default();
        };
        let (len, created) = (meta.len(), meta.created().ok());
        let same = self
            .cursor
            .as_ref()
            .is_some_and(|c| c.path == path && c.created == created && len >= c.offset);
        if !same {
            // Another transcript, or this one shrank or was replaced: start over from its tail.
            let offset = len.saturating_sub(TAIL_BYTES);
            let mut c = Cursor {
                path,
                offset,
                created,
                parser: Parser::default(),
            };
            c.read_on(offset > 0);
            self.cursor = Some(c);
        } else if let Some(c) = self.cursor.as_mut()
            && len > c.offset
        {
            c.read_on(false);
        }
        self.cursor.as_ref().map(|c| c.parser.p.clone()).unwrap_or_default()
    }

    fn path(&mut self, claude_home: &Path, session_id: &str) -> Option<PathBuf> {
        if session_id.is_empty() {
            return None;
        }
        let found = self
            .paths
            .entry(session_id.to_string())
            .or_insert_with(|| find(claude_home, session_id))
            .clone();
        // A transcript can move (Claude Code relocates sessions); look again if it vanished.
        if found.as_ref().is_some_and(|p| !p.is_file()) {
            let again = find(claude_home, session_id);
            self.paths.insert(session_id.to_string(), again.clone());
            return again;
        }
        found
    }
}

impl Cursor {
    /// Parses the whole lines written since `offset`; a line still being written waits for the next read.
    /// `cut_first`: the read starts mid-file, so its first line is a fragment and is dropped.
    fn read_on(&mut self, cut_first: bool) {
        let Ok(bytes) = read_from(&self.path, self.offset) else {
            return;
        };
        let begin = if cut_first {
            match bytes.iter().position(|b| *b == b'\n') {
                Some(i) => i + 1,
                None => return,
            }
        } else {
            0
        };
        let Some(end) = bytes.iter().rposition(|b| *b == b'\n').filter(|e| *e + 1 >= begin) else {
            return;
        };
        for line in bytes[begin..=end].split(|b| *b == b'\n') {
            if line.is_empty() {
                continue;
            }
            if only_tool_results(line) {
                // Not parsed, but it is still the last thing written.
                if let Some(t) = timestamp_of(line).filter(|t| self.parser.p.last < Some(*t)) {
                    self.parser.p.last = Some(t);
                }
                continue;
            }
            if let Ok(v) = serde_json::from_slice::<Value>(line) {
                self.parser.line(&v);
            }
        }
        self.parser.trim();
        self.offset += end as u64 + 1;
    }
}

/// The line's `"timestamp":"..."` value, read without parsing the line.
fn timestamp_of(line: &[u8]) -> Option<DateTime<Utc>> {
    const KEY: &[u8] = br#""timestamp":""#;
    let at = line.windows(KEY.len()).rposition(|w| w == KEY)? + KEY.len();
    let len = line[at..].iter().position(|b| *b == b'"')?;
    parse_time(std::str::from_utf8(&line[at..at + len]).ok()?)
}

fn read_from(p: &Path, from: u64) -> std::io::Result<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(p)?;
    f.seek(SeekFrom::Start(from))?;
    let mut buf = Vec::new();
    f.read_to_end(&mut buf)?;
    Ok(buf)
}

/// A line that only carries tool results back, most of a transcript's bytes: nothing in it is shown, so it is
/// skipped before parsing. One that also carries a notification or an interruption is parsed.
fn only_tool_results(line: &[u8]) -> bool {
    let has = |n: &[u8]| line.windows(n.len()).any(|w| w == n);
    (has(br#""content":[{"tool_use_id""#) || has(br#""content":[{"type":"tool_result""#))
        && !has(b"<task-notification>")
        && !has(b"[Request interrupted")
}

fn find(claude_home: &Path, session_id: &str) -> Option<PathBuf> {
    std::fs::read_dir(claude_home.join("projects"))
        .ok()?
        .flatten()
        .map(|e| e.path().join(format!("{session_id}.jsonl")))
        .find(|p| p.is_file())
}

#[cfg(test)]
pub fn parse(lines: &[Value]) -> Parsed {
    let mut parser = Parser::default();
    for v in lines {
        parser.line(v);
    }
    parser.trim();
    parser.p
}

impl Parser {
    fn trim(&mut self) {
        let p = &mut self.p;
        if p.feed.len() > FEED_MAX {
            p.feed.drain(..p.feed.len() - FEED_MAX);
        }
        if p.talk.len() > TALK_MAX {
            p.talk.drain(..p.talk.len() - TALK_MAX);
        }
    }

    fn line(&mut self, v: &Value) {
        let (p, seen) = (&mut self.p, &mut self.seen);
        let when = v["timestamp"].as_str().and_then(parse_time);
        if when.is_some() {
            p.last = when;
        }
        match v["type"].as_str() {
            Some("user") if !v["isMeta"].as_bool().unwrap_or(false) => {
                let text = match &v["message"]["content"] {
                    Value::String(s) => s.clone(),
                    Value::Array(blocks) => blocks
                        .iter()
                        .filter(|b| b["type"] == "text")
                        .filter_map(|b| b["text"].as_str())
                        .collect::<Vec<_>>()
                        .join("\n"),
                    _ => return,
                };
                prompt(p, when, &text, seen);
            }
            Some("attachment") => {
                let a = &v["attachment"];
                if a["type"] == "queued_command"
                    && let Some(t) = a["prompt"].as_str()
                {
                    prompt(p, when, t, seen);
                }
            }
            Some("assistant") => {
                let msg = &v["message"];
                if v["isApiErrorMessage"].as_bool().unwrap_or(false) {
                    let t = blocks_text(msg);
                    push(p, when, Feed::Error, if t.is_empty() { "API error".into() } else { t });
                    return;
                }
                if let Some(m) = msg["model"].as_str().filter(|m| !m.starts_with('<')) {
                    p.model = m.to_string();
                }
                let u = &msg["usage"];
                let ctx: u64 = ["input_tokens", "cache_read_input_tokens", "cache_creation_input_tokens"]
                    .iter()
                    .map(|k| u[*k].as_u64().unwrap_or(0))
                    .sum();
                if ctx > 0 {
                    p.context = ctx;
                }
                for b in msg["content"].as_array().into_iter().flatten() {
                    match b["type"].as_str() {
                        Some("text") => {
                            let t = clean(b["text"].as_str().unwrap_or(""));
                            if !t.is_empty() {
                                push(p, when, Feed::Said, t);
                            }
                        }
                        Some("tool_use") => push(p, when, Feed::Tool, describe_tool(b)),
                        _ => {}
                    }
                }
            }
            Some("system") => match v["subtype"].as_str() {
                Some("turn_duration") => {
                    let secs = v["durationMs"].as_i64().unwrap_or(0) / 1000;
                    push(p, when, Feed::TurnEnd, span(secs));
                    p.turn_since = None;
                }
                Some("away_summary") => {
                    let c = v["content"].as_str().unwrap_or("");
                    let c = c.split(" (disable recaps").next().unwrap_or(c).trim();
                    if !c.is_empty() {
                        p.recap = c.to_string();
                        p.recap_at = when;
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }
}

/// A user-side message: the owner's prompt, or a task notification; harness wrappers are skipped.
fn prompt(p: &mut Parsed, when: Option<DateTime<Utc>>, text: &str, seen: &mut Seen) {
    let t = text.trim();
    if let Some(body) = t.strip_prefix("<task-notification>") {
        let (id, status) = (tag(body, "task-id"), tag(body, "status"));
        if let Some(w) = when
            && !id.is_empty()
            && status != "running"
        {
            p.ended.insert(id.to_string(), w);
        }
        // The same notification shows once queued and once delivered; a resumed task may notify again later.
        let key = format!("{id}/{status}");
        if let Some(prev) = seen.insert(key, when)
            && matches!((prev, when), (Some(a), Some(b)) if b - a < Duration::minutes(10))
        {
            return;
        }
        let summary = tag(body, "summary");
        let line = if summary.is_empty() {
            format!("task {} {}", tag(body, "task-id"), tag(body, "status"))
        } else {
            summary.to_string()
        };
        push(p, when, Feed::Notice, line);
        p.turn_since = p.turn_since.or(when);
        return;
    }
    if t.starts_with('<') {
        return;
    }
    let t = t.split("<system-reminder>").next().unwrap_or(t).trim();
    if t.is_empty() {
        return;
    }
    // A queued prompt can show both as an attachment and as the next turn's message.
    if let Some(last) = p.talk.iter().rev().find(|f| f.kind == Feed::You)
        && last.text == t
        && matches!((last.when, when), (Some(a), Some(b)) if b - a < Duration::minutes(10))
    {
        return;
    }
    push(p, when, Feed::You, t.to_string());
    p.turn_since = p.turn_since.or(when);
}

fn push(p: &mut Parsed, when: Option<DateTime<Utc>>, kind: Feed, text: String) {
    if matches!(kind, Feed::You | Feed::Said) {
        p.talk.push(FeedItem {
            when,
            kind,
            text: text.clone(),
        });
    }
    p.feed.push(FeedItem { when, kind, text });
}

/// The text between `<name>` and `</name>`, or "".
fn tag<'a>(s: &'a str, name: &str) -> &'a str {
    let open = format!("<{name}>");
    let close = format!("</{name}>");
    s.split_once(&open)
        .and_then(|(_, r)| r.split_once(&close))
        .map(|(v, _)| v.trim())
        .unwrap_or("")
}

fn blocks_text(msg: &Value) -> String {
    msg["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|b| b["text"].as_str())
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .to_string()
}

/// Markdown emphasis and inline code marks out; line breaks kept, runs of blank lines folded to one.
fn clean(s: &str) -> String {
    let s = s.replace("**", "").replace('`', "");
    let mut out = String::new();
    let mut blank = false;
    for line in s.trim().lines() {
        if line.trim().is_empty() {
            if !blank && !out.is_empty() {
                out.push('\n');
            }
            blank = true;
            continue;
        }
        blank = false;
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out.trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(s: &str) -> Vec<Value> {
        s.lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
    }

    const T: &str = r#"{"type":"user","timestamp":"2026-11-01T17:20:00Z","message":{"role":"user","content":"hoje não é para puxar trabalho"}}
{"type":"user","timestamp":"2026-11-01T17:20:00Z","isMeta":true,"message":{"role":"user","content":"<system-reminder>x</system-reminder>"}}
{"type":"assistant","timestamp":"2026-11-01T17:20:05Z","message":{"model":"claude-opus-5-5","usage":{"input_tokens":5,"cache_read_input_tokens":280000,"cache_creation_input_tokens":995},"content":[{"type":"thinking","thinking":"hm"},{"type":"text","text":"Understood: **nothing** today.\n\n\n\nStopping `two` agents."},{"type":"tool_use","name":"TaskStop","input":{"task_id":"a77"}},{"type":"tool_use","name":"Bash","input":{"command":"git status","description":"Check the tree"}}]}}
{"type":"user","timestamp":"2026-11-01T17:20:06Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t","content":"ok"}]}}
{"type":"attachment","timestamp":"2026-11-01T17:20:07Z","attachment":{"type":"queued_command","prompt":"<task-notification>\n<task-id>a77</task-id>\n<status>killed</status>\n<summary>Agent \"Merge E6B, E3C, K2\" was stopped by Claude</summary>\n</task-notification>"}}
{"type":"user","timestamp":"2026-11-01T17:20:08Z","message":{"role":"user","content":"<task-notification>\n<task-id>a77</task-id>\n<status>killed</status>\n<summary>Agent \"Merge E6B, E3C, K2\" was stopped by Claude</summary>\n</task-notification>"}}
{"type":"system","subtype":"turn_duration","durationMs":317502,"timestamp":"2026-11-01T17:25:00Z"}
{"type":"system","subtype":"away_summary","content":"O objetivo é entregar o alpha 0.1. (disable recaps in /config)","timestamp":"2026-11-01T17:26:00Z"}
{"type":"queue-operation","operation":"enqueue","timestamp":"2026-11-01T17:27:00Z","content":"go"}
{"type":"attachment","timestamp":"2026-11-01T17:27:01Z","attachment":{"type":"queued_command","prompt":"go"}}
{"type":"user","timestamp":"2026-11-01T17:27:02Z","message":{"role":"user","content":"go"}}
{"type":"assistant","timestamp":"2026-11-01T17:27:03Z","isApiErrorMessage":true,"message":{"model":"<synthetic>","content":[{"type":"text","text":"You've hit your 5-hour limit"}]}}"#;

    #[test]
    fn feed_from_a_transcript() {
        let p = parse(&lines(T));
        let kinds: Vec<Feed> = p.feed.iter().map(|f| f.kind).collect();
        assert_eq!(
            kinds,
            [
                Feed::You,
                Feed::Said,
                Feed::Tool,
                Feed::Tool,
                Feed::Notice,
                Feed::TurnEnd,
                Feed::You,
                Feed::Error
            ],
            "meta, thinking, tool results and the repeated notification and prompt drop out"
        );
        assert_eq!(p.feed[1].text, "Understood: nothing today.\n\nStopping two agents.");
        let stop = parse_time("2026-11-01T17:20:08Z");
        assert_eq!(
            p.ended.get("a77").copied(),
            stop,
            "the delivered copy is the latest end"
        );
        assert!(has_ended(&p.ended, "a77", parse_time("2026-11-01T17:20:30Z")));
        assert!(
            !has_ended(&p.ended, "a77", parse_time("2026-11-01T17:40:00Z")),
            "it wrote after the stop: resumed"
        );
        assert!(!has_ended(&p.ended, "b12", stop), "no notification, still running");
        assert_eq!(p.feed[2].text, "→ TaskStop");
        assert_eq!(p.feed[3].text, "→ Bash: Check the tree");
        assert_eq!(p.feed[4].text, "Agent \"Merge E6B, E3C, K2\" was stopped by Claude");
        assert_eq!(p.feed[5].text, "5m");
        assert_eq!(p.feed[7].text, "You've hit your 5-hour limit");
        assert_eq!(p.recap, "O objetivo é entregar o alpha 0.1.");
        assert_eq!(p.model, "claude-opus-5-5", "the synthetic error keeps the real model");
        assert_eq!(p.context, 281_000);
        assert_eq!(
            p.turn_since,
            parse_time("2026-11-01T17:27:01Z"),
            "a turn opened with the queued go"
        );
        assert_eq!(p.last, parse_time("2026-11-01T17:27:03Z"));
    }

    #[test]
    fn reads_on_from_where_it_stopped() {
        use std::io::Write;
        let home = std::env::temp_dir().join(format!("waggle-transcript-{}", std::process::id()));
        let dir = home.join("projects").join("p");
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("s1.jsonl");
        let said = |t: &str| {
            format!(
                r#"{{"type":"assistant","timestamp":"2026-11-01T17:20:05Z","message":{{"content":[{{"type":"text","text":"{t}"}}]}}}}"#
            )
        };
        let tool = r#"{"type":"user","timestamp":"2026-11-01T17:20:06Z","message":{"role":"user","content":[{"tool_use_id":"t","type":"tool_result","content":"ok"}]}}"#;
        std::fs::write(&f, format!("{}\n{tool}\n", said("one"))).unwrap();
        let mut r = TranscriptReader::default();
        let texts = |p: &Parsed| p.talk.iter().map(|f| f.text.clone()).collect::<Vec<_>>();
        let first = r.read(&home, "s1");
        assert_eq!(texts(&first), ["one"]);
        assert_eq!(
            first.last,
            parse_time("2026-11-01T17:20:06Z"),
            "a skipped tool result still counts as written"
        );

        // A whole line and half of the next: the half waits for the rest.
        let two = said("two");
        let three = said("three");
        let (a, b) = three.split_at(20);
        let mut h = std::fs::OpenOptions::new().append(true).open(&f).unwrap();
        write!(h, "{two}\n{a}").unwrap();
        h.flush().unwrap();
        assert_eq!(texts(&r.read(&home, "s1")), ["one", "two"]);
        writeln!(h, "{b}").unwrap();
        h.flush().unwrap();
        drop(h);
        let p = r.read(&home, "s1");
        assert_eq!(texts(&p), ["one", "two", "three"], "appended, not parsed again");
        assert_eq!(p.feed.len(), 3, "the tool result line is skipped");

        // Shrunk (rewritten shorter): read again from scratch.
        std::fs::write(&f, format!("{}\n", said("fresh"))).unwrap();
        assert_eq!(texts(&r.read(&home, "s1")), ["fresh"]);
        std::fs::remove_dir_all(&home).ok();
    }

    #[test]
    fn talk_outlives_the_feed() {
        let mut parser = Parser::default();
        let at = parse_time("2026-11-01T17:20:00Z");
        push(&mut parser.p, at, Feed::Said, "Q22 waits for you".into());
        for i in 0..FEED_MAX + 50 {
            push(&mut parser.p, at, Feed::Tool, format!("→ Bash {i}"));
        }
        parser.trim();
        assert_eq!(parser.p.feed.len(), FEED_MAX);
        assert!(parser.p.feed.iter().all(|f| f.kind == Feed::Tool));
        assert_eq!(parser.p.talk.len(), 1, "tool calls never push the asks out");
    }

    #[test]
    fn picks_by_name_or_short_id() {
        let job = |short: &str, name: &str| Job {
            short: short.into(),
            name: name.into(),
            ..Job::default()
        };
        let jobs = vec![job("1b83faf0", "cinderhive ⑂"), job("4bac125b", "cinderhive")];
        assert_eq!(pick(&jobs, "cinderhive").map(|j| j.short.as_str()), Some("4bac125b"));
        assert_eq!(pick(&jobs, "1b83faf0").map(|j| j.short.as_str()), Some("1b83faf0"));
        assert!(pick(&jobs, "").is_none());
    }
}
