//! Parsing executor streams into [`ExecEvent`]s, and the run summary (architecture §12.3).
//!
//! Event kinds: `init` (the session starts), `message` (assistant text), `tool_call`, `tool_result`, `usage`,
//! `end` (the final result line, with the run's usage), `error`, and `other` for a JSON line no rule models
//! (kept in `raw`). A `tool_call` event's `tool` holds the names of every call of its line, comma-separated.
//!
//! Two stream shapes are read by [`parse_json`]: the role-based one (`{"role": "assistant", "content": …,
//! "tool_calls": […]}`, then `{"role": "tool", …}`), which is how print-mode CLIs such as Kimi Code write
//! their messages, and the typed one (`{"type": "assistant", "message": {"content": [...]}}`,
//! `{"type": "result", …}`). Codex's `exec --json` events have their own parser in the codex adapter.

use caster_contracts::economy::TokenUsage;
use caster_contracts::exec::{ExecEvent, Handoff, RunSummary};
pub(crate) use caster_formats::stream::{content_text, event, parse_json, usage};
use caster_io::text::one_line;

/// The longest `last_message` a summary keeps, in characters.
pub const LAST_MESSAGE_MAX: usize = 2000;

/// The number of tool calls an event stands for.
pub(crate) fn calls_of(e: &ExecEvent) -> u64 {
    if e.kind != "tool_call" {
        return 0;
    }
    match &e.tool {
        Some(t) if !t.is_empty() => t.split(',').count() as u64,
        _ => 1,
    }
}

/// The usage of a run: the `end` event's when it has one (a final total), else the sum of every event's.
pub(crate) fn total_usage(events: &[ExecEvent]) -> Option<TokenUsage> {
    if let Some(u) = events
        .iter()
        .rev()
        .find(|e| e.kind == "end")
        .and_then(|e| e.usage.clone())
    {
        return Some(u);
    }
    let mut sum: Option<TokenUsage> = None;
    for u in events.iter().filter_map(|e| e.usage.as_ref()) {
        let s = sum.get_or_insert_with(TokenUsage::default);
        s.input += u.input;
        s.cache_write += u.cache_write;
        s.cache_read += u.cache_read;
        s.output += u.output;
    }
    sum
}

/// The run's last message: the `end` event's text, else the last `message` (or `tool_call`) text, cut to
/// [`LAST_MESSAGE_MAX`] characters.
pub(crate) fn last_message(events: &[ExecEvent]) -> String {
    let end = events
        .iter()
        .rev()
        .find(|e| e.kind == "end")
        .and_then(|e| e.text.as_deref())
        .filter(|t| !t.trim().is_empty());
    let text = end.or_else(|| {
        events
            .iter()
            .rev()
            .filter(|e| matches!(e.kind.as_str(), "message" | "tool_call" | "error"))
            .find_map(|e| e.text.as_deref().filter(|t| !t.trim().is_empty()))
    });
    cut(text.unwrap_or(""), LAST_MESSAGE_MAX)
}

/// The first `n` characters of `s`.
pub(crate) fn cut(s: &str, n: usize) -> String {
    match s.char_indices().nth(n) {
        Some((i, _)) => s[..i].to_string(),
        None => s.to_string(),
    }
}

/// The summary every adapter writes from its events and the run's facts.
pub(crate) fn summarize(events: &[ExecEvent], meta: &crate::RunMeta) -> RunSummary {
    let mut s = RunSummary::default();
    s.executor = meta.executor.clone();
    s.id = meta.id.clone();
    s.session_id = events.iter().find_map(|e| e.session_id.clone());
    s.started_at = meta.started_at;
    s.ended_at = meta.ended_at;
    s.exit = meta.exit;
    s.timed_out = meta.timed_out;
    s.events = events.len() as u64;
    s.tool_calls = events.iter().map(calls_of).sum();
    s.usage = total_usage(events);
    s.last_message = last_message(events);
    let h = handoff_from_text(&s.last_message);
    if !h.accepted.is_empty() || !h.sha.is_empty() {
        s.handoff = Some(h);
    }
    s.branch_head = meta.branch_head.clone();
    s
}

/// The hand-off a final message or a `handoff.md` states (ported from the legacy terminal UI's run summary reader):
///
/// - `accepted`: the word after the first `accepted` (`yes`, `partly`, `no`, `true`, `false` …), lowercased;
/// - `sha`: the first hex word of 7 to 40 digits on a `Commit:` or `sha:` line;
/// - `text`: the first six non-empty lines that are not headings, on one line, at most 400 characters.
pub fn handoff_from_text(text: &str) -> Handoff {
    let accepted = text
        .lines()
        .find_map(|l| {
            let l = l.to_lowercase();
            let i = l.find("accepted")?;
            let word: String = l[i + "accepted".len()..]
                .trim_start_matches(|c: char| !c.is_alphanumeric())
                .chars()
                .take_while(|c| c.is_alphanumeric())
                .collect();
            (!word.is_empty()).then_some(word)
        })
        .unwrap_or_default();
    let sha = text
        .lines()
        .filter_map(|l| {
            let t = l.trim().trim_start_matches(['-', '*', ' ']).to_lowercase();
            ["commit", "sha"]
                .iter()
                .find_map(|k| t.strip_prefix(k).map(str::to_string))
        })
        .find_map(|rest| {
            rest.split(|c: char| !c.is_ascii_alphanumeric())
                .find(|w| (7..=40).contains(&w.len()) && w.chars().all(|c| c.is_ascii_hexdigit()))
                .map(str::to_string)
        })
        .unwrap_or_default();
    let body = text
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .take(6)
        .collect::<Vec<_>>()
        .join(" ");
    let mut h = Handoff::default();
    h.accepted = accepted;
    h.sha = sha;
    h.text = one_line(&body, 400);
    h
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RunMeta;

    #[test]
    fn stream_reads_role_based_lines() {
        let e = parse_json(r#"{"role":"assistant","content":"Reading the brief."}"#).unwrap();
        assert_eq!(
            (e.kind.as_str(), e.text.as_deref()),
            ("message", Some("Reading the brief."))
        );
        let e = parse_json(
            r#"{"role":"assistant","content":[{"type":"text","text":"two calls"}],
                "tool_calls":[{"id":"a","type":"function","function":{"name":"Shell","arguments":"{}"}},
                              {"id":"b","type":"function","function":{"name":"ReadFile","arguments":"{}"}}]}"#,
        )
        .unwrap();
        assert_eq!(e.kind, "tool_call");
        assert_eq!(e.tool.as_deref(), Some("Shell,ReadFile"));
        assert_eq!(calls_of(&e), 2);
        let e = parse_json(r#"{"role":"tool","tool_call_id":"a","content":"ok"}"#).unwrap();
        assert_eq!(e.kind, "tool_result");
        let e = parse_json(
            r#"{"role":"assistant","content":"done","usage":{"prompt_tokens":100,"completion_tokens":7,
                "prompt_tokens_details":{"cached_tokens":60}}}"#,
        )
        .unwrap();
        assert_eq!(e.usage, Some(TokenUsage::new(40, 0, 60, 7)));
        assert!(parse_json("progress: 40%").is_none());
        assert!(parse_json("[1,2]").is_none());
    }

    #[test]
    fn stream_reads_typed_lines() {
        let e = parse_json(r#"{"type":"system","subtype":"init","session_id":"s-1"}"#).unwrap();
        assert_eq!((e.kind.as_str(), e.session_id.as_deref()), ("init", Some("s-1")));
        let e =
            parse_json(r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"Bash","input":{}}]}}"#)
                .unwrap();
        assert_eq!((e.kind.as_str(), e.tool.as_deref()), ("tool_call", Some("Bash")));
        let e = parse_json(r#"{"type":"user","message":{"content":[{"type":"tool_result"}]}}"#).unwrap();
        assert_eq!(e.kind, "tool_result");
        let e = parse_json(
            r#"{"type":"result","result":"Accepted: yes","usage":{"input_tokens":12,"output_tokens":3,
                "cache_read_input_tokens":5}}"#,
        )
        .unwrap();
        assert_eq!(e.kind, "end");
        assert_eq!(e.usage, Some(TokenUsage::new(12, 0, 5, 3)));
        let e = parse_json(r#"{"type":"mystery","x":1}"#).unwrap();
        assert_eq!(e.kind, "other");
        assert!(e.raw.is_some());
    }

    #[test]
    fn stream_summary_counts_and_cuts() {
        let lines = [
            r#"{"type":"system","subtype":"init","session_id":"s-9"}"#,
            r#"{"role":"assistant","content":"x","tool_calls":[{"function":{"name":"Shell"}}]}"#,
            r#"{"role":"tool","content":"ok"}"#,
            r#"{"role":"assistant","content":"Commit: `a23db0e`\nAccepted: yes"}"#,
        ];
        let events: Vec<ExecEvent> = lines.iter().filter_map(|l| parse_json(l)).collect();
        let meta = RunMeta {
            executor: "kimi".into(),
            id: "T5".into(),
            exit: Some(0),
            ..RunMeta::default()
        };
        let s = summarize(&events, &meta);
        assert_eq!((s.events, s.tool_calls), (4, 1));
        assert_eq!(s.session_id.as_deref(), Some("s-9"));
        let h = s.handoff.unwrap();
        assert_eq!((h.accepted.as_str(), h.sha.as_str()), ("yes", "a23db0e"));
        let long = "é".repeat(LAST_MESSAGE_MAX + 10);
        let mut e = event("message");
        e.text = Some(long);
        assert_eq!(last_message(&[e]).chars().count(), LAST_MESSAGE_MAX);
    }

    /// Ported from the legacy terminal UI's run summary reader, under its name: the hand-off's verdict and text come from
    /// the run's last message, whose heading is dropped.
    #[test]
    fn summary_gives_accepted_and_text() {
        let last = "# G28-E3C hand-off\n\n- branch: `kimi/G28-E3C`\n- sha: `a23db0e`\n- accepted: true\n";
        let line = serde_json::json!({"role": "assistant", "content": last}).to_string();
        let events: Vec<ExecEvent> = parse_json(&line).into_iter().collect();
        let meta = RunMeta {
            executor: "kimi".into(),
            id: "G28-E3C".into(),
            exit: Some(0),
            ..RunMeta::default()
        };
        let s = summarize(&events, &meta);
        assert_eq!(s.exit, Some(0));
        let h = s.handoff.expect("a hand-off");
        assert_eq!(h.accepted, "true");
        assert_eq!(h.sha, "a23db0e");
        assert!(h.text.contains("a23db0e"));
        assert!(!h.text.contains("hand-off"));
        let h = handoff_from_text("accepted: **false** - t1 missed");
        assert_eq!(h.accepted, "false");
    }

    #[test]
    fn stream_usage_prefers_the_final_total() {
        let mut a = event("message");
        a.usage = Some(TokenUsage::new(1, 0, 0, 1));
        let mut b = event("message");
        b.usage = Some(TokenUsage::new(2, 0, 0, 2));
        assert_eq!(total_usage(&[a.clone(), b.clone()]), Some(TokenUsage::new(3, 0, 0, 3)));
        let mut end = event("end");
        end.usage = Some(TokenUsage::new(10, 0, 0, 10));
        assert_eq!(total_usage(&[a, b, end]), Some(TokenUsage::new(10, 0, 0, 10)));
        assert_eq!(total_usage(&[]), None);
    }
}
