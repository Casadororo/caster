//! One stdin fixture per event and role (`fixtures/hooks/stdin/<handler>.<role>[.<case>].json`), run through the
//! handler in a fresh fixture world, with its stdout as a golden (architecture §17). The goldens are the JSON the
//! `caster hook` binary prints (pretty-printed here), with the temporary paths redacted; an empty answer prints
//! nothing.

mod common;

use caster_contracts::hook::{HookEvent, HookInput, HookOutput};
use common::*;
use std::path::{Path, PathBuf};

/// The packet `review packet G1-S1` recorded in every fixture world.
const PACKET: &str = "Review G1-S1 at 9c1e2d4.\nClaims:\n- run: git status --short\nReturn caster.review/1 JSON.";

fn fixture_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/hooks/stdin")
}

/// Every fixture: its file stem and its event.
fn fixtures() -> Vec<(String, HookEvent)> {
    let mut out: Vec<(String, HookEvent)> = std::fs::read_dir(fixture_dir())
        .expect("fixtures/hooks/stdin exists")
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .map(|p| {
            let stem = p.file_stem().unwrap().to_string_lossy().into_owned();
            let handler = stem.split('.').next().unwrap_or("");
            let event =
                HookEvent::from_handler(handler).unwrap_or_else(|| panic!("{stem}: `{handler}` is not a hook handler"));
            (stem, event)
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// A world with the records the fixtures refer to: the default lanes, a review packet, an old rendered review and
/// one open question.
fn world() -> World {
    let w = World::new();
    w.record_lanes();
    w.record_packet(ID, PACKET);
    std::fs::create_dir_all(w.root().join("docs/process/reviews")).unwrap();
    std::fs::write(w.root().join("docs/process/reviews/g1-s0.md"), "# G1-S0 blind review\n").unwrap();
    std::fs::write(
        w.ops.join("questions.md"),
        "## A. Blocks the milestone\n\n### 1. Retry policy\n**Question:** Retry flaky tests?  **Context:** CI  \
         **Options:** (a) yes; (b) no\n**Default:** a   **Blocks:** G1-S1   **Source:** docs/x.md ~1\n**Answer:**\n",
    )
    .unwrap();
    w
}

/// The forms a temporary path takes in output: as given and canonical, with either separator, JSON-escaped or not.
fn path_forms(p: &Path) -> Vec<String> {
    let mut bases = vec![p.to_string_lossy().into_owned()];
    if let Ok(c) = std::fs::canonicalize(p) {
        let c = c.to_string_lossy().into_owned();
        bases.push(c.strip_prefix(r"\\?\").map(str::to_string).unwrap_or(c));
    }
    let mut out = Vec::new();
    for b in bases {
        for v in [b.clone(), b.replace('\\', "/"), b.replace('\\', "\\\\")] {
            if !out.contains(&v) {
                out.push(v);
            }
        }
    }
    out.sort_by_key(|s| std::cmp::Reverse(s.len()));
    out
}

/// What the binary prints, pretty-printed, with the world's paths redacted.
///
/// The policy engine compares paths in a key form, which is lowercase on Windows, so its messages may name a path
/// in any case: the temporary prefix is matched ignoring ASCII case, and the rest of a redacted path is lowercased,
/// so the goldens read the same on every OS.
fn render(w: &World, out: &HookOutput) -> String {
    if *out == HookOutput::default() {
        return "(no output)\n".to_string();
    }
    let mut text = serde_json::to_string_pretty(out).unwrap() + "\n";
    for form in path_forms(w.scratch()) {
        text = replace_ignoring_ascii_case(&text, &form, REDACTED);
    }
    lowercase_redacted_paths(&text)
}

const REDACTED: &str = "[scratch]";

fn replace_ignoring_ascii_case(text: &str, from: &str, to: &str) -> String {
    let (hay, needle) = (text.to_ascii_lowercase(), from.to_ascii_lowercase());
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while let Some(i) = hay[at..].find(&needle) {
        out.push_str(&text[at..at + i]);
        out.push_str(to);
        at += i + needle.len();
    }
    out.push_str(&text[at..]);
    out
}

fn lowercase_redacted_paths(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find(REDACTED) {
        let (head, tail) = rest.split_at(i + REDACTED.len());
        out.push_str(head);
        let end = tail.find(|c: char| "`\"' ),;\n".contains(c)).unwrap_or(tail.len());
        out.push_str(&tail[..end].to_ascii_lowercase());
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

/// Runs every fixture of `event` in a fresh world and compares its stdout with the golden.
fn run_event(event: HookEvent) {
    let mut seen = 0;
    for (stem, ev) in fixtures().into_iter().filter(|(_, e)| *e == event) {
        let w = world();
        let raw = std::fs::read_to_string(fixture_dir().join(format!("{stem}.json"))).unwrap();
        let text = raw
            .replace("{root}", &slash(w.root()))
            .replace("{lane}", &slash(&w.lane));
        let input: HookInput = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{stem}: {e}"));
        assert_eq!(input.hook_event_name, ev.event_name(), "{stem}: hook_event_name");
        let cwd = PathBuf::from(input.cwd.clone().unwrap_or_default());
        let ctx = w.ctx_at(&cwd, &[]);
        let out = w.run_with(ev, &ctx, input);
        let mut settings = insta::Settings::clone_current();
        settings.set_snapshot_suffix(stem.replace('.', "__"));
        settings.set_description(format!("fixtures/hooks/stdin/{stem}.json"));
        settings.set_omit_expression(true);
        settings.bind(|| insta::assert_snapshot!("stdout", render(&w, &out)));
        seen += 1;
    }
    assert!(seen > 0, "no stdin fixture for {}", event.handler());
}

#[test]
fn hook_stdin_fixtures_cover_every_event_and_role() {
    let all = fixtures();
    for event in HookEvent::ALL {
        assert!(
            all.iter().any(|(_, e)| e == event),
            "no fixture for {}",
            event.handler()
        );
    }
    let roles: std::collections::BTreeSet<&str> = all.iter().filter_map(|(s, _)| s.split('.').nth(1)).collect();
    for role in [
        "orchestrator",
        "interactive",
        "lane",
        "reviewer",
        "merger",
        "fixer",
        "brief-writer",
        "scribe",
        "digest",
        "subagent",
    ] {
        assert!(roles.contains(role), "no fixture for the {role} role");
    }
}

#[test]
fn hook_stdin_session_start() {
    run_event(HookEvent::SessionStart);
}

#[test]
fn hook_stdin_user_prompt() {
    run_event(HookEvent::UserPrompt);
}

#[test]
fn hook_stdin_pre_tool_use() {
    run_event(HookEvent::PreToolUse);
}

#[test]
fn hook_stdin_post_commit() {
    run_event(HookEvent::PostCommit);
}

#[test]
fn hook_stdin_subagent_start() {
    run_event(HookEvent::SubagentStart);
}

#[test]
fn hook_stdin_subagent_stop() {
    run_event(HookEvent::SubagentStop);
}

#[test]
fn hook_stdin_stop_failure() {
    run_event(HookEvent::StopFailure);
}

#[test]
fn hook_stdin_pre_compact() {
    run_event(HookEvent::PreCompact);
}
