//! Incremental transcript reading: from the byte where the last read stopped, re-reading the tail when the file
//! shrank or was replaced (the cockpit's reader).
//!
//! A session's transcript (`<claude home>/projects/<project>/<session>.jsonl`) grows to hundreds of megabytes, so
//! only its last megabytes are read at first; after that only what was appended is parsed. A line still being
//! written waits for the next read.

use crate::ClaudeHome;
use crate::orchestrator::{Feed, Parser};
use crate::util::{mtime, parse_time, read_from, tail};
use chrono::{DateTime, Utc};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// How much of the transcript's end is read at first.
const TAIL_BYTES: u64 = 16 * 1024 * 1024;
/// How much of a transcript's end [`idle_minutes`] looks at for the last timestamp.
const IDLE_TAIL_BYTES: u64 = 64 * 1024;

/// Where the last read of a transcript stopped.
#[derive(Debug)]
struct Cursor {
    path: PathBuf,
    /// The byte after the last whole line parsed.
    offset: u64,
    /// The file's creation time: a replaced transcript has a new one.
    created: Option<std::time::SystemTime>,
    parser: Parser,
}

/// A reader that remembers where it stopped in one session's transcript.
#[derive(Debug, Default)]
pub struct TranscriptReader {
    paths: HashMap<String, Option<PathBuf>>,
    cursor: Option<Cursor>,
}

impl TranscriptReader {
    pub fn new() -> Self {
        Self::default()
    }

    /// The session's feed, parsing only what was appended since the last call.
    pub fn read(&mut self, home: &ClaudeHome, session_id: &str) -> Feed {
        let Some(path) = self.path(home, session_id) else {
            return Feed::default();
        };
        self.read_path(&path)
    }

    /// The feed of the transcript at `path`, parsing only what was appended since the last call on it.
    pub fn read_path(&mut self, path: &Path) -> Feed {
        let Ok(meta) = std::fs::metadata(path) else {
            return Feed::default();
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
                path: path.to_path_buf(),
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
        self.cursor.as_ref().map(|c| c.parser.feed.clone()).unwrap_or_default()
    }

    fn path(&mut self, home: &ClaudeHome, session_id: &str) -> Option<PathBuf> {
        if session_id.is_empty() {
            return None;
        }
        let found = self
            .paths
            .entry(session_id.to_string())
            .or_insert_with(|| home.transcript(session_id))
            .clone();
        // A transcript can move (Claude Code relocates sessions); look again if it vanished.
        if found.as_ref().is_some_and(|p| !p.is_file()) {
            let again = home.transcript(session_id);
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
            if line.iter().all(u8::is_ascii_whitespace) {
                continue;
            }
            if only_tool_results(line) {
                // Not parsed, but it is still the last thing written.
                if let Some(t) = timestamp_of(line).filter(|t| self.parser.feed.last < Some(*t)) {
                    self.parser.feed.last = Some(t);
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

/// A line that only carries tool results back, most of a transcript's bytes: nothing in it is shown, so it is
/// skipped before parsing. One that also carries a notification or an interruption is parsed.
fn only_tool_results(line: &[u8]) -> bool {
    let has = |n: &[u8]| line.windows(n.len()).any(|w| w == n);
    (has(br#""content":[{"tool_use_id""#) || has(br#""content":[{"type":"tool_result""#))
        && !has(b"<task-notification>")
        && !has(b"[Request interrupted")
}

/// Minutes since the transcript was last written: its last timestamped line, else its modification time.
/// `None` when the file cannot be read.
pub fn idle_minutes(path: &Path, now: DateTime<Utc>) -> Option<f64> {
    let text = tail(path, IDLE_TAIL_BYTES).ok()?;
    let last = text
        .lines()
        .rev()
        .find_map(|l| timestamp_of(l.as_bytes()))
        .or_else(|| mtime(path))?;
    Some(((now - last).num_milliseconds() as f64 / 60_000.0).max(0.0))
}

/// How much of a transcript [`texts`] reads at most.
const TEXTS_MAX_BYTES: u64 = 256 * 1024 * 1024;

/// The text values in the transcript at `path`: every JSON string of more than 20 characters on its lines, in file
/// order. An unreadable file has none.
pub fn texts(path: &Path) -> Vec<String> {
    use std::io::Read;
    let Ok(f) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let mut buf = Vec::new();
    if f.take(TEXTS_MAX_BYTES).read_to_end(&mut buf).is_err() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&buf);
    let mut out = Vec::new();
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        if let Ok(v) = serde_json::from_str::<Value>(line) {
            collect_strings(&v, &mut out);
        }
    }
    out
}

fn collect_strings(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) if s.len() > 20 => out.push(s.clone()),
        Value::Array(a) => a.iter().for_each(|x| collect_strings(x, out)),
        Value::Object(m) => m.values().for_each(|x| collect_strings(x, out)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::util::parse_time;

    #[test]
    fn texts_lists_long_strings_in_order_and_skips_bad_lines() {
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("t.jsonl");
        std::fs::write(
            &f,
            "{\"a\":\"first string that is long enough\",\"b\":[\"short\",\"second string that is long enough\"]}\nnot json\n",
        )
        .unwrap();
        assert_eq!(
            texts(&f),
            ["first string that is long enough", "second string that is long enough"]
        );
        assert!(texts(&tmp.path().join("missing.jsonl")).is_empty());
    }

    #[test]
    fn reads_on_from_where_it_stopped() {
        use std::io::Write;
        let tmp = tempfile::tempdir().unwrap();
        let home = ClaudeHome::at(tmp.path());
        let dir = tmp.path().join("projects").join("p");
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
        let texts = |p: &Feed| p.talk.iter().map(|f| f.text.clone()).collect::<Vec<_>>();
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
        assert_eq!(r.read(&home, "missing"), Feed::default());
    }

    #[test]
    fn claude_transcript_idle_minutes() {
        let tmp = tempfile::tempdir().unwrap();
        let f = tmp.path().join("t.jsonl");
        std::fs::write(
            &f,
            "{\"type\":\"user\",\"timestamp\":\"2026-11-01T17:00:00Z\"}\n{\"type\":\"summary\"}\n",
        )
        .unwrap();
        let now = parse_time("2026-11-01T17:30:00Z").unwrap();
        assert_eq!(idle_minutes(&f, now), Some(30.0));
        std::fs::write(&f, "{\"type\":\"summary\"}\n").unwrap();
        assert!(
            idle_minutes(&f, Utc::now()).is_some_and(|m| m < 5.0),
            "no timestamp: the file's age"
        );
        assert_eq!(idle_minutes(&tmp.path().join("none.jsonl"), now), None);
    }
}
