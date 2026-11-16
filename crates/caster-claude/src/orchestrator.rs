//! The orchestrator session and its transcript feed: what the owner wrote, what the orchestrator answered, its
//! tool calls, agents reporting back, turns ending (ported from the cockpit's `orchestrator.rs`; the reader that
//! feeds it incrementally is [`crate::transcript::TranscriptReader`]).

use crate::subagents::describe_tool;
use crate::util::{context_tokens, parse_time, span};
use caster_contracts::session::SessionInfo;
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;

/// How many feed items are kept.
pub const FEED_MAX: usize = 400;
/// How many of the owner's and the orchestrator's messages are kept apart from the feed, so tool calls never
/// crowd out what the owner's questions are read from.
pub const TALK_MAX: usize = 1500;

/// The kind of one feed item.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum FeedKind {
    /// The owner wrote.
    You,
    /// The orchestrator answered.
    Said,
    /// The orchestrator called a tool.
    Tool,
    /// A background agent or task reported (finished, stopped, failed).
    Notice,
    /// A turn ended (the text is its duration).
    TurnEnd,
    /// An API error (a usage limit, an overload).
    Error,
}

/// One feed item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct FeedItem {
    pub when: Option<DateTime<Utc>>,
    pub kind: FeedKind,
    pub text: String,
}

impl FeedItem {
    pub fn new(when: Option<DateTime<Utc>>, kind: FeedKind, text: impl Into<String>) -> Self {
        Self {
            when,
            kind,
            text: text.into(),
        }
    }
}

/// A transcript's feed.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct Feed {
    pub feed: Vec<FeedItem>,
    /// The owner's and the orchestrator's messages only, over a longer window than `feed`.
    pub talk: Vec<FeedItem>,
    pub recap: String,
    pub recap_at: Option<DateTime<Utc>>,
    pub model: String,
    /// Context tokens of the last turn.
    pub context: u64,
    pub last: Option<DateTime<Utc>>,
    pub turn_since: Option<DateTime<Utc>>,
    /// Subagent ID to when it last reported that it ended.
    pub ended: HashMap<String, DateTime<Utc>>,
}

/// Has this subagent ended? It reported an end, and wrote nothing after it (a resumed agent writes again).
pub fn has_ended(ended: &HashMap<String, DateTime<Utc>>, id: &str, last: Option<DateTime<Utc>>) -> bool {
    ended
        .get(id)
        .is_some_and(|t| last.is_none_or(|l| l <= *t + Duration::minutes(1)))
}

/// The orchestrator's session: by name or short ID (live first, newest first), else the one running in `repo`.
///
/// An empty name, or `auto`, picks by `repo` only. A session runs in `repo` when its working directory is the
/// repository or inside it.
pub fn pick<'a>(s: &'a [SessionInfo], name: &str, repo: &Path) -> Option<&'a SessionInfo> {
    let name = name.trim();
    let by_name = !name.is_empty() && name != "auto";
    if by_name && let Some(found) = best(s.iter().filter(|x| x.name == name || x.short_id == name)) {
        return Some(found);
    }
    if repo.as_os_str().is_empty() {
        return None;
    }
    best(
        s.iter()
            .filter(|x| !x.cwd.is_empty() && caster_op::is_within(Path::new(&x.cwd), repo)),
    )
}

/// The live one first, then the newest; the first listed on a tie.
fn best<'a>(it: impl Iterator<Item = &'a SessionInfo>) -> Option<&'a SessionInfo> {
    let mut out: Option<&'a SessionInfo> = None;
    for c in it {
        let key = |x: &SessionInfo| (x.live, x.updated.or(x.started));
        if out.is_none_or(|b| key(c) > key(b)) {
            out = Some(c);
        }
    }
    out
}

/// The feed of transcript lines.
pub fn parse_feed(lines: &[Value]) -> Feed {
    let mut parser = Parser::default();
    for v in lines {
        parser.line(v);
    }
    parser.trim();
    parser.feed
}

/// Notification key (`<task id>/<status>`) to when it was last seen.
type Seen = HashMap<String, Option<DateTime<Utc>>>;

/// How long after its first copy a repeated notification or prompt is the same one, shown once.
pub(crate) const REPEAT_MINUTES: i64 = 10;

/// How many numbers one transcript line has: an item's `seq` is its line's byte offset times this, plus one, plus
/// its place among the line's items (crate::feed), so no item is numbered 0.
pub(crate) const SEQ_STRIDE: u64 = 1024;

/// Where a feed item came from, kept beside `Feed::feed` (same length, same order) for crate::feed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Mark {
    /// The line's byte offset times [`SEQ_STRIDE`], plus one, plus the item's place among the line's items; `None`
    /// for an item past the stride, which has no number of its own.
    pub seq: Option<u64>,
    /// The model's text with its Markdown, for a `Said` item (its feed text has the marks taken out).
    pub markdown: Option<String>,
}

/// A parse in progress: what was read so far, and what reading on needs to remember.
#[derive(Debug, Clone, Default)]
pub(crate) struct Parser {
    pub feed: Feed,
    seen: Seen,
    /// The byte offset of the line being parsed.
    pub at: u64,
    /// One mark per item of `feed.feed`.
    pub marks: Vec<Mark>,
    /// Items were dropped from the front of `feed.feed`.
    pub dropped: bool,
    /// The Markdown of the `Said` items of the line being parsed, by their index in `feed.feed`.
    markdown: Vec<(usize, String)>,
    /// The owner's last prompt before this parse started, from [`Parser::primer`]: checked for a repeat while
    /// `feed.talk` has no prompt of its own.
    prior_you: Option<(String, Option<DateTime<Utc>>)>,
}

impl Parser {
    /// A fresh parser that keeps only what this one saw for dropping repeats: the notifications and the owner's
    /// last prompt. A parse that starts mid-file, primed with the lines just before its start, drops the same
    /// repeats as a parse of the whole file (crate::transcript::primed).
    pub fn primer(self) -> Parser {
        let prior_you = self
            .feed
            .talk
            .iter()
            .rev()
            .find(|f| f.kind == FeedKind::You)
            .map(|f| (f.text.clone(), f.when))
            .or(self.prior_you);
        Parser {
            seen: self.seen,
            prior_you,
            ..Parser::default()
        }
    }

    pub fn trim(&mut self) {
        let p = &mut self.feed;
        if p.feed.len() > FEED_MAX {
            let cut = p.feed.len() - FEED_MAX;
            p.feed.drain(..cut);
            self.marks.drain(..cut.min(self.marks.len()));
            self.dropped = true;
        }
        if p.talk.len() > TALK_MAX {
            p.talk.drain(..p.talk.len() - TALK_MAX);
        }
    }

    /// Parses one transcript line, numbering the items it adds from [`Parser::at`].
    pub fn line(&mut self, v: &Value) {
        let before = self.feed.feed.len();
        self.markdown.clear();
        self.parse(v);
        let base = self.at.saturating_mul(SEQ_STRIDE).saturating_add(1);
        for i in before..self.feed.feed.len() {
            let place = (i - before) as u64;
            let markdown = self.markdown.iter().find(|(at, _)| *at == i).map(|(_, m)| m.clone());
            self.marks.push(Mark {
                seq: (place + 1 < SEQ_STRIDE).then(|| base.saturating_add(place)),
                markdown,
            });
        }
    }

    fn parse(&mut self, v: &Value) {
        let (p, seen, prior) = (&mut self.feed, &mut self.seen, &self.prior_you);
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
                prompt(p, when, &text, seen, prior);
            }
            Some("attachment") => {
                let a = &v["attachment"];
                if a["type"] == "queued_command"
                    && let Some(t) = a["prompt"].as_str()
                {
                    prompt(p, when, t, seen, prior);
                }
            }
            Some("assistant") => {
                let msg = &v["message"];
                if v["isApiErrorMessage"].as_bool().unwrap_or(false) {
                    let t = blocks_text(msg);
                    push(
                        p,
                        when,
                        FeedKind::Error,
                        if t.is_empty() { "API error".into() } else { t },
                    );
                    return;
                }
                if let Some(m) = msg["model"].as_str().filter(|m| !m.starts_with('<')) {
                    p.model = m.to_string();
                }
                let ctx = context_tokens(&msg["usage"]);
                if ctx > 0 {
                    p.context = ctx;
                }
                for b in msg["content"].as_array().into_iter().flatten() {
                    match b["type"].as_str() {
                        Some("text") => {
                            let raw = b["text"].as_str().unwrap_or("");
                            let t = clean(raw);
                            if !t.is_empty() {
                                self.markdown.push((p.feed.len(), raw.trim().to_string()));
                                push(p, when, FeedKind::Said, t);
                            }
                        }
                        Some("tool_use") => push(p, when, FeedKind::Tool, describe_tool(b)),
                        _ => {}
                    }
                }
            }
            Some("system") => match v["subtype"].as_str() {
                Some("turn_duration") => {
                    let secs = v["durationMs"].as_i64().unwrap_or(0) / 1000;
                    push(p, when, FeedKind::TurnEnd, span(secs));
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
fn prompt(
    p: &mut Feed,
    when: Option<DateTime<Utc>>,
    text: &str,
    seen: &mut Seen,
    prior: &Option<(String, Option<DateTime<Utc>>)>,
) {
    let repeat =
        |a: Option<DateTime<Utc>>| matches!((a, when), (Some(a), Some(b)) if b - a < Duration::minutes(REPEAT_MINUTES));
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
            && repeat(prev)
        {
            return;
        }
        let summary = tag(body, "summary");
        let line = if summary.is_empty() {
            format!("task {id} {status}")
        } else {
            summary.to_string()
        };
        push(p, when, FeedKind::Notice, line);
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
    let last = p
        .talk
        .iter()
        .rev()
        .find(|f| f.kind == FeedKind::You)
        .map(|f| (f.text.as_str(), f.when))
        .or_else(|| prior.as_ref().map(|(t, w)| (t.as_str(), *w)));
    if let Some((said, at)) = last
        && said == t
        && repeat(at)
    {
        return;
    }
    push(p, when, FeedKind::You, t.to_string());
    p.turn_since = p.turn_since.or(when);
}

pub(crate) fn push(p: &mut Feed, when: Option<DateTime<Utc>>, kind: FeedKind, text: String) {
    if matches!(kind, FeedKind::You | FeedKind::Said) {
        p.talk.push(FeedItem::new(when, kind, text.clone()));
    }
    p.feed.push(FeedItem::new(when, kind, text));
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

    const T: &str = r#"{"type":"user","timestamp":"2026-11-01T17:20:00Z","message":{"role":"user","content":"no new work today"}}
{"type":"user","timestamp":"2026-11-01T17:20:00Z","isMeta":true,"message":{"role":"user","content":"<system-reminder>x</system-reminder>"}}
{"type":"assistant","timestamp":"2026-11-01T17:20:05Z","message":{"model":"claude-opus-5-5","usage":{"input_tokens":5,"cache_read_input_tokens":280000,"cache_creation_input_tokens":995},"content":[{"type":"thinking","thinking":"hm"},{"type":"text","text":"Understood: **nothing** today.\n\n\n\nStopping `two` agents."},{"type":"tool_use","name":"TaskStop","input":{"task_id":"a77"}},{"type":"tool_use","name":"Bash","input":{"command":"git status","description":"Check the tree"}}]}}
{"type":"user","timestamp":"2026-11-01T17:20:06Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t","content":"ok"}]}}
{"type":"attachment","timestamp":"2026-11-01T17:20:07Z","attachment":{"type":"queued_command","prompt":"<task-notification>\n<task-id>a77</task-id>\n<status>killed</status>\n<summary>Agent \"Merge A1, B2, C3\" was stopped by Claude</summary>\n</task-notification>"}}
{"type":"user","timestamp":"2026-11-01T17:20:08Z","message":{"role":"user","content":"<task-notification>\n<task-id>a77</task-id>\n<status>killed</status>\n<summary>Agent \"Merge A1, B2, C3\" was stopped by Claude</summary>\n</task-notification>"}}
{"type":"system","subtype":"turn_duration","durationMs":317502,"timestamp":"2026-11-01T17:25:00Z"}
{"type":"system","subtype":"away_summary","content":"The goal is to ship the first release. (disable recaps in /config)","timestamp":"2026-11-01T17:26:00Z"}
{"type":"queue-operation","operation":"enqueue","timestamp":"2026-11-01T17:27:00Z","content":"go"}
{"type":"attachment","timestamp":"2026-11-01T17:27:01Z","attachment":{"type":"queued_command","prompt":"go"}}
{"type":"user","timestamp":"2026-11-01T17:27:02Z","message":{"role":"user","content":"go"}}
{"type":"assistant","timestamp":"2026-11-01T17:27:03Z","isApiErrorMessage":true,"message":{"model":"<synthetic>","content":[{"type":"text","text":"You've hit your 5-hour limit"}]}}"#;

    #[test]
    fn feed_from_a_transcript() {
        let p = parse_feed(&lines(T));
        let kinds: Vec<FeedKind> = p.feed.iter().map(|f| f.kind).collect();
        assert_eq!(
            kinds,
            [
                FeedKind::You,
                FeedKind::Said,
                FeedKind::Tool,
                FeedKind::Tool,
                FeedKind::Notice,
                FeedKind::TurnEnd,
                FeedKind::You,
                FeedKind::Error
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
        assert_eq!(p.feed[4].text, "Agent \"Merge A1, B2, C3\" was stopped by Claude");
        assert_eq!(p.feed[5].text, "5m");
        assert_eq!(p.feed[7].text, "You've hit your 5-hour limit");
        assert_eq!(p.recap, "The goal is to ship the first release.");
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
    fn talk_outlives_the_feed() {
        let mut parser = Parser::default();
        let at = parse_time("2026-11-01T17:20:00Z");
        push(&mut parser.feed, at, FeedKind::Said, "Q22 waits for you".into());
        for i in 0..FEED_MAX + 50 {
            push(&mut parser.feed, at, FeedKind::Tool, format!("→ Bash {i}"));
        }
        parser.trim();
        assert_eq!(parser.feed.feed.len(), FEED_MAX);
        assert!(parser.feed.feed.iter().all(|f| f.kind == FeedKind::Tool));
        assert_eq!(parser.feed.talk.len(), 1, "tool calls never push the asks out");
    }

    #[test]
    fn picks_by_name_or_short_id() {
        let job = |short: &str, name: &str, cwd: &str, live: bool| {
            let mut s = SessionInfo::default();
            s.short_id = short.into();
            s.name = name.into();
            s.cwd = cwd.into();
            s.live = live;
            s
        };
        let tmp = tempfile::tempdir().unwrap();
        let repo = tmp.path().join("repo");
        let elsewhere = tmp.path().join("elsewhere");
        std::fs::create_dir_all(repo.join("sub")).unwrap();
        let repo_s = repo.to_string_lossy().into_owned();
        let sub_s = repo.join("sub").to_string_lossy().into_owned();
        let jobs = vec![
            job("1b83faf0", "acme ⑂", "", false),
            job("4bac125b", "acme", "", false),
            job("77aa00bb", "acme", "", true),
            job("0c0c0c0c", "other", &sub_s, false),
            job("0d0d0d0d", "other 2", &repo_s, true),
        ];
        let short = |s: Option<&SessionInfo>| s.map(|j| j.short_id.clone());
        assert_eq!(
            short(pick(&jobs, "acme", &elsewhere)).as_deref(),
            Some("77aa00bb"),
            "an exact name, live first"
        );
        assert_eq!(short(pick(&jobs[..2], "acme", &elsewhere)).as_deref(), Some("4bac125b"));
        assert_eq!(short(pick(&jobs, "1b83faf0", &elsewhere)).as_deref(), Some("1b83faf0"));
        assert!(pick(&jobs, "", &elsewhere).is_none());
        assert!(pick(&jobs[..3], "", &repo).is_none(), "no session runs in the repo");
        assert_eq!(
            short(pick(&jobs, "auto", &repo)).as_deref(),
            Some("0d0d0d0d"),
            "auto picks the live one running in the repo"
        );
        assert_eq!(
            short(pick(&jobs, "nobody", &repo)).as_deref(),
            Some("0d0d0d0d"),
            "else the one in the repo"
        );
    }
}
