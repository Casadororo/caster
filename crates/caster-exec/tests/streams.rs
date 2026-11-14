//! The adapters read their vendors' streams (architecture §12.1, §12.3): the synthetic fixtures in
//! `fixtures/exec/`, one per stream shape, parsed line by line and summarised.

use caster_contracts::economy::TokenUsage;
use caster_contracts::exec::{ExecEvent, RunSummary};
use caster_exec::{AdapterOpts, Executor, RunMeta, adapter_with};
use std::path::PathBuf;

fn fixture(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/exec")
        .join(name);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
}

fn summarize(adapter: &dyn Executor, text: &str) -> (Vec<ExecEvent>, RunSummary) {
    let events: Vec<ExecEvent> = text.lines().filter_map(|l| adapter.parse_line(l)).collect();
    let mut meta = RunMeta::default();
    meta.executor = adapter.kind().into();
    meta.id = "T7".into();
    meta.exit = Some(0);
    let s = adapter.summarize(&events, &meta);
    (events, s)
}

fn kinds(events: &[ExecEvent]) -> Vec<&str> {
    events.iter().map(|e| e.kind.as_str()).collect()
}

#[test]
fn exec_kimi_stream_fixture_summarises() {
    let kimi = adapter_with("kimi", AdapterOpts::default()).unwrap();
    let (events, s) = summarize(kimi.as_ref(), &fixture("kimi-stream.jsonl"));
    assert_eq!(
        kinds(&events),
        [
            "tool_call",
            "tool_result",
            "tool_call",
            "tool_result",
            "tool_result",
            "tool_call",
            "tool_result",
            "message"
        ]
    );
    assert_eq!(events[2].tool.as_deref(), Some("Shell,Shell"));
    assert_eq!((s.events, s.tool_calls), (8, 4));
    // OpenAI-style counts include the cached prompt tokens; the summary keeps them apart.
    assert_eq!(s.usage, Some(TokenUsage::new(1104, 0, 4096, 310)));
    assert!(s.last_message.starts_with("# T7 hand-off"), "{}", s.last_message);
    let h = s.handoff.unwrap();
    assert_eq!((h.accepted.as_str(), h.sha.as_str()), ("yes", "9c1d2e3"));
    assert!(
        h.text.starts_with("Task: T7 Commit: 9c1d2e3 Accepted: yes"),
        "{}",
        h.text
    );
    assert_eq!((s.executor.as_str(), s.id.as_str(), s.exit), ("kimi", "T7", Some(0)));
}

#[test]
fn exec_codex_stream_fixture_summarises() {
    let codex = adapter_with("codex", AdapterOpts::default()).unwrap();
    let (events, s) = summarize(codex.as_ref(), &fixture("codex-stream.jsonl"));
    assert_eq!(
        kinds(&events),
        [
            "init",
            "other",
            "other",
            "tool_call",
            "tool_result",
            "tool_result",
            "tool_call",
            "tool_result",
            "message",
            "usage"
        ]
    );
    assert_eq!(s.session_id.as_deref(), Some("0199a213-81c0-7800-8aa1-bbab2a035a53"));
    assert_eq!((s.events, s.tool_calls), (10, 3), "each tool item counts once");
    assert_eq!(s.usage, Some(TokenUsage::new(315, 0, 24448, 122)));
    let h = s.handoff.unwrap();
    assert_eq!((h.accepted.as_str(), h.sha.as_str()), ("partly", "9c1d2e3"));
    // The raw lines of unmodelled kinds keep only their type, never the command or its output.
    for e in &events {
        let raw = e.raw.as_ref().map(ToString::to_string).unwrap_or_default();
        assert!(
            !raw.contains("cargo test") && !raw.contains("Reading the task"),
            "{raw}"
        );
    }
}

#[test]
fn exec_generic_stream_fixture_summarises_with_a_field_map() {
    let mut opts = AdapterOpts::default();
    opts.fields.insert("text".into(), "/data/say".into());
    let generic = adapter_with("generic", opts).unwrap();
    let (events, s) = summarize(generic.as_ref(), &fixture("generic-stream.jsonl"));
    assert_eq!(
        kinds(&events),
        ["message", "message", "tool_call", "tool_result", "message", "end"]
    );
    assert_eq!(events[1].text.as_deref(), Some("Looking at the task."));
    assert_eq!(s.session_id.as_deref(), Some("g-1"));
    assert_eq!((s.events, s.tool_calls), (6, 1));
    assert_eq!(s.usage, Some(TokenUsage::new(900, 0, 0, 40)));
    assert_eq!(s.last_message, "Commit: 9c1d2e3\nAccepted: no");
    let h = s.handoff.unwrap();
    assert_eq!((h.accepted.as_str(), h.sha.as_str()), ("no", "9c1d2e3"));
}
