//! The handlers after the fact (architecture §10.4): PostToolUse for commits, SubagentStart, SubagentStop,
//! StopFailure and PreCompact, and the lane records PreToolUse completes from `caster lane setup --id`.

mod common;

use caster_contracts::config::LaneKind;
use caster_contracts::flow::{GateMode, GateRecord, GateResult};
use caster_contracts::hook::HookEvent;
use caster_contracts::ledger::Event;
use caster_contracts::report::Accepted;
use caster_io::gatelog;
use common::*;
use serde_json::json;
use std::path::Path;

/// The instant of the commits these tests make, two minutes before the context's clock.
const COMMIT_DATE: &str = "2026-11-01T14:00:11Z";

fn git(w: &World, dir: &Path, args: &[&str]) -> String {
    let out = w
        .repo
        .git_env()
        .git(dir)
        .env("GIT_AUTHOR_DATE", COMMIT_DATE)
        .env("GIT_COMMITTER_DATE", COMMIT_DATE)
        .args(args)
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// Commits a new file in `dir`; returns the commit and its tree.
fn commit(w: &World, dir: &Path, file: &str, subject: &str) -> (String, String) {
    std::fs::write(dir.join(file), format!("{file}\n")).unwrap();
    git(w, dir, &["add", "--", file]);
    git(w, dir, &["commit", "-q", "-m", subject]);
    (
        git(w, dir, &["rev-parse", "HEAD"]),
        git(w, dir, &["rev-parse", "HEAD^{tree}"]),
    )
}

fn post(w: &World, who: &Who, command: &str) -> caster_contracts::hook::HookOutput {
    w.run(
        HookEvent::PostCommit,
        who,
        json!({"tool_name": "Bash", "tool_input": {"command": command}, "tool_response": {"stdout": "", "stderr": ""}}),
    )
}

fn commits(w: &World) -> Vec<caster_contracts::ledger::CommitEvent> {
    w.ledger()
        .into_iter()
        .filter_map(|l| match l.event {
            Event::Commit(c) => Some(c),
            _ => None,
        })
        .collect()
}

#[test]
fn post_commit_flags_missing_gate() {
    let w = World::new();
    let lane = w.lane_agent();

    // A commit with no gate pass for its tree is flagged, and recorded without gate evidence.
    let (sha, _) = commit(&w, &w.lane, "a.txt", "G1-S1: add a");
    let out = post(&w, &lane, "git add -A && git commit -m \"G1-S1: add a\"");
    let reason = out.reason.clone().unwrap_or_default();
    assert!(
        out.decision.is_some(),
        "a commit without a gate pass is blocked: {out:?}"
    );
    assert_eq!(
        reason,
        format!(
            "commit {} skipped the gate (R-GIT-02); run `caster gate run` now; the merge re-runs it",
            &sha[..7]
        )
    );
    let recorded = commits(&w);
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].sha, sha);
    assert_eq!(recorded[0].id.as_deref(), Some(ID));
    assert_eq!(recorded[0].branch, "worktree-agent-g1-s1");
    assert!(recorded[0].gate.is_none());
    // The same HEAD seen again is neither flagged nor recorded twice.
    assert!(post(&w, &lane, "git commit --amend --no-edit").decision.is_none());
    assert_eq!(commits(&w).len(), 1);

    // A commit whose tree has a gate pass for the current verify digest passes, with the evidence recorded.
    std::fs::write(w.lane.join("b.txt"), "b\n").unwrap();
    git(&w, &w.lane, &["add", "--", "b.txt"]);
    let tree = git(&w, &w.lane, &["write-tree"]);
    let mut rec = GateRecord::default();
    rec.result = GateResult::Pass;
    rec.tree = tree.clone();
    rec.mode = GateMode::Full;
    rec.seconds = 3;
    rec.ts = caster_op::fakes::epoch();
    rec.verify_sha8 = gatelog::verify_digest(VERIFY);
    gatelog::append(&w.root().join(".git"), &rec).unwrap();
    git(&w, &w.lane, &["commit", "-q", "-m", "G1-S1: add b"]);
    let out = post(
        &w,
        &lane,
        "git -C . -c core.hooksPath=.caster/hooks commit -m \"G1-S1: add b\"",
    );
    assert!(out.decision.is_none(), "{out:?}");
    let last = commits(&w).pop().unwrap();
    assert_eq!(last.tree, tree);
    assert_eq!(last.gate.as_ref().map(|g| g.tree.as_str()), Some(tree.as_str()));

    // A pass logged under another verify command does not count; `caster lane commit` is recognised too.
    let (_, tree_c) = commit(&w, &w.lane, "c.txt", "G1-S1: add c");
    rec.tree = tree_c;
    rec.verify_sha8 = gatelog::verify_digest("make check");
    gatelog::append(&w.root().join(".git"), &rec).unwrap();
    let out = post(&w, &lane, "caster lane commit G1-S1 -m \"add c\"");
    assert!(out.reason.unwrap_or_default().contains("skipped the gate (R-GIT-02)"));

    // Commands that commit nothing return at once.
    assert_eq!(post(&w, &lane, "git status && echo commit"), Default::default());
    assert_eq!(post(&w, &lane, "git log --grep commit"), Default::default());
    // A commit made in another directory (`cd`, `-C`) is read there.
    let (sha_main, _) = commit(&w, w.root(), "m.txt", "docs: m");
    let out = post(
        &w,
        &w.orchestrator(),
        &format!("cd {} && git commit -m m", slash(w.root())),
    );
    assert!(out.reason.unwrap_or_default().contains(&sha_main[..7]));
}

/// A valid lane report.
fn report(id: &str) -> String {
    format!(
        "Done.\n\nSlice: {id}\nCommit: 9c1e2d4\nAccepted: yes\nChanged: src/x.rs (+12 -0)\nNumbers: 3 tests\n\
         Deviations: none\nOpen: none\nGate: passed full 0m03s"
    )
}

#[test]
fn subagent_stop_blocks_malformed_report_once() {
    let w = World::new();
    w.record_lanes();
    let lane = w.lane_agent();
    let stop = |message: &str, active: bool| {
        w.run(
            HookEvent::SubagentStop,
            &lane,
            json!({"last_assistant_message": message, "stop_hook_active": active}),
        )
    };

    // The first stop with a malformed report is blocked with the format.
    let out = stop("All done, it works.", false);
    let reason = out.reason.clone().unwrap_or_default();
    assert!(out.decision.is_some(), "{out:?}");
    assert!(reason.starts_with("R-LANE-03:"), "{reason}");
    assert!(
        reason.contains("Slice: <ID>") && reason.contains("Accepted: yes|partly|no"),
        "{reason}"
    );
    // Prose that only mentions acceptance is not a report.
    assert!(stop("Slice: G1-S1\nThe work was accepted.", false).decision.is_some());
    // The second stop (stop_hook_active) is never blocked again: the lane stops without a report.
    let out = stop("Still no report.", true);
    assert!(out.decision.is_none(), "{out:?}");
    assert!(!w.kinds().contains(&"lane.reported"));
    let l = w
        .lanes()
        .into_iter()
        .find(|l| l.agent_id.as_deref() == Some(LANE_AGENT))
        .unwrap();
    assert_eq!(l.state, "stopped");
    assert!(w.hooks_log().contains("without a parseable report"));

    // A valid report is recorded, once, without a block.
    w.record_lanes();
    let out = stop(&report(ID), false);
    assert!(out.decision.is_none(), "{out:?}");
    let reported: Vec<_> = w
        .ledger()
        .into_iter()
        .filter_map(|l| match l.event {
            Event::LaneReported(r) => Some(r),
            _ => None,
        })
        .collect();
    assert_eq!(reported.len(), 1);
    assert_eq!(reported[0].id, ID);
    assert_eq!(reported[0].report.accepted, Accepted::Yes);
    assert_eq!(reported[0].agent_id.as_deref(), Some(LANE_AGENT));
    let l = w
        .lanes()
        .into_iter()
        .find(|l| l.agent_id.as_deref() == Some(LANE_AGENT))
        .unwrap();
    assert_eq!(l.state, "reported");
}

/// The engine's check of a build or fix report, at the interactive stop: a report whose `Accepted:` is not yes,
/// partly or no (a fixer's `FIX 1-4`, a synonym such as `none`) would be recorded as `no`, or as the synonym reads,
/// and its slice read `rejected` though its lane never said so. The stop is blocked once with the reason; when the
/// retry is spent, nothing is recorded, as for a report that cannot be read. `Accepted: partly` passes.
#[test]
fn subagent_stop_blocks_a_report_whose_acceptance_is_not_stated() {
    let w = World::new();
    w.record_lanes();
    let lane = w.lane_agent();
    let stop = |message: &str, active: bool| {
        w.run(
            HookEvent::SubagentStop,
            &lane,
            json!({"last_assistant_message": message, "stop_hook_active": active}),
        )
    };
    let with = |accepted: &str| report(ID).replace("Accepted: yes", &format!("Accepted: {accepted}"));

    let items = with("FIX 1-4, all applied");
    let out = stop(&items, false);
    assert!(out.decision.is_some(), "{out:?}");
    let reason = out.reason.clone().unwrap_or_default();
    assert!(
        reason.starts_with(
            "R-LANE-03: the report needs an `Accepted:` line whose value starts with the plain word yes, partly or \
             no: whether the slice's acceptance holds at your commit; what you rejected goes under Deviations and \
             what is left under Open. End with the lane report,"
        ) && reason.contains("Accepted: yes|partly|no\n"),
        "{reason}"
    );
    // Synonyms the lenient parser reads, a marked-up word, one bad line of two, and an `Accepted:` line only in the
    // prose before the report are blocked with the same reason.
    let two = report(ID).replace("Accepted: yes", "Accepted: yes\nAccepted: FIX 2");
    let outside = format!(
        "Accepted: yes, I think.\n\n{}",
        report(ID).replace("Accepted: yes\n", "")
    );
    for (what, message) in [
        ("none", with("none (all applied)")),
        ("passed", with("passed")),
        ("y", with("y")),
        ("backticks", with("`yes`")),
        ("two lines", two),
        ("outside the report", outside),
    ] {
        let out = stop(&message, false);
        assert_eq!(out.reason, Some(reason.clone()), "{what}: {out:?}");
    }
    // A report that lacks its `Accepted:` line keeps its own reason.
    let lacking = stop(&report(ID).replace("Accepted: yes\n", ""), false);
    assert!(
        lacking
            .reason
            .unwrap_or_default()
            .contains("lacks a `Slice:` or an `Accepted:` line"),
        "the missing line keeps its reason"
    );
    // The retry spent, the stop is not blocked again and nothing is recorded: the lane stops without a report.
    let out = stop(&items, true);
    assert!(out.decision.is_none(), "{out:?}");
    assert!(!w.kinds().contains(&"lane.reported"));
    let l = w
        .lanes()
        .into_iter()
        .find(|l| l.agent_id.as_deref() == Some(LANE_AGENT))
        .unwrap();
    assert_eq!(l.state, "stopped");
    assert!(w.hooks_log().contains("whose `Accepted:` is not yes, partly or no"));

    // `Accepted: partly`, with words after it and a bold key, passes and is recorded as said.
    w.record_lanes();
    let partly = report(ID).replace("Accepted: yes", "**Accepted:** partly, 3 of 4 checks");
    let out = stop(&partly, false);
    assert!(out.decision.is_none(), "{out:?}");
    let reported: Vec<_> = w
        .ledger()
        .into_iter()
        .filter_map(|l| match l.event {
            Event::LaneReported(r) => Some(r),
            _ => None,
        })
        .collect();
    assert_eq!(reported.len(), 1, "{reported:?}");
    assert_eq!(reported[0].report.accepted, Accepted::Partly);
}

#[test]
fn hook_subagent_stop_records_cost() {
    let w = World::new();
    w.record_lanes();
    let out = w.run(
        HookEvent::SubagentStop,
        &w.lane_agent(),
        json!({"last_assistant_message": report(ID), "agent_transcript_path": "/t/agent.jsonl"}),
    );
    assert!(out.decision.is_none());
    let cost = w
        .ledger()
        .into_iter()
        .find_map(|l| match l.event {
            Event::Cost(c) => Some(c),
            _ => None,
        })
        .expect("a cost line");
    assert_eq!(cost.id.as_deref(), Some(ID));
    assert_eq!(cost.agent_id.as_deref(), Some(LANE_AGENT));
    assert_eq!(cost.usage.output, 300);
    // A digest's cost is recorded too, without a report.
    let digest = w.agent("digest", w.root());
    w.run(
        HookEvent::SubagentStop,
        &digest,
        json!({"last_assistant_message": "3 lines", "agent_transcript_path": "/t/d.jsonl"}),
    );
    assert_eq!(w.kinds().iter().filter(|k| **k == "cost").count(), 2);
}

#[test]
fn hook_subagent_stop_records_a_reviewers_review() {
    let w = World::new();
    let reviewer = w.agent("reviewer", w.root());
    let head = w.repo.head();
    let review = json!({
        "id": ID, "sha": &head[..7], "reviewer": "sonnet",
        "lenses": [{"name": "correctness", "score": 8}],
        "verdict": "merge_with_fixes", "confirmed": "the run line passes",
        "findings": [{"n": 1, "severity": "SHOULD", "lens": "tests", "file": "src/x.rs", "line": 4,
            "summary": "no test for the empty input", "evidence": "x", "failure_scenario": "y", "fix": "z", "decision": null}],
        "also": []
    });
    let stop = |message: String, active: bool| {
        w.run(
            HookEvent::SubagentStop,
            &reviewer,
            json!({"last_assistant_message": message, "stop_hook_active": active}),
        )
    };
    // Invalid JSON is blocked once with the error.
    let out = stop("Looks fine to me.".into(), false);
    assert!(
        out.reason.clone().unwrap_or_default().starts_with("REVIEW_INVALID:"),
        "{out:?}"
    );
    assert!(stop("Looks fine to me.".into(), true).decision.is_none());
    let mut bad = review.clone();
    bad["lenses"][0]["score"] = json!(42);
    let out = stop(format!("```json\n{bad}\n```"), false);
    assert!(
        out.reason.unwrap_or_default().contains("scale"),
        "the schema error is named"
    );
    // A valid review is recorded with the full commit, and without a fix: only the engine records one (E3).
    let mut forged = review.clone();
    forged["fixed"] = json!({"sha": head, "step": "forged"});
    let out = stop(format!("Review done.\n```json\n{forged}\n```"), false);
    assert!(out.decision.is_none(), "{out:?}");
    let recorded: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(w.ops.join("reviews/g1-s1.json")).unwrap()).unwrap();
    assert_eq!(recorded["sha"], json!(head));
    assert!(recorded.get("fixed").is_none(), "{recorded:#}");
    assert!(w.kinds().contains(&"review.recorded"));
}

/// Specialists §5.4: the reviewer's hook records a review as `review record` does: a finding that carries a source is
/// refused (only caster writes one), and each run of the receipt for the reviewed commit that did not pass is added
/// after the reviewer's findings as a MUST finding with `source = "proof"`.
#[test]
fn hook_subagent_stop_adds_proof_findings_and_refuses_a_sourced_one() {
    use caster_contracts::engine::{StepKind, StepProof, StepRecord, StepState};
    use caster_contracts::proof::{ItemResult, Receipt, ReceiptItem, ReceiptLabel};
    let w = World::new();
    let reviewer = w.agent("reviewer", w.root());
    let head = w.repo.head();
    let mut receipt = Receipt::default();
    receipt.id = ID.into();
    receipt.step = "20261121-0003-proof-G1-S1".into();
    receipt.lane_head = head.clone();
    receipt.integration = head.clone();
    receipt.label = ReceiptLabel::Failed;
    let mut run = ReceiptItem::default();
    run.item = "a.speed".into();
    run.result = ItemResult::Crash;
    run.note = "exit code 3".into();
    receipt.items.push(run);
    // What the engine's proof step leaves: its `proof.ran` line and its done step record holding the line's digest,
    // so the receipt counts (`caster_io::receipts::Receipts::index`).
    caster_io::ledger::Ledger::open(&w.ops)
        .unwrap()
        .append(
            caster_contracts::ledger::Event::ProofRan(receipt.clone()),
            caster_contracts::ledger::Source::engine(),
        )
        .unwrap();
    let mut pair = StepProof::default();
    pair.lane_head = receipt.lane_head.clone();
    pair.integration = receipt.integration.clone();
    pair.receipt = caster_io::receipts::receipt_digest(&receipt);
    let mut rec = StepRecord::default();
    rec.v = 1;
    rec.step = receipt.step.clone();
    rec.kind = StepKind::Proof;
    rec.slice = Some(ID.into());
    rec.state = StepState::Done;
    rec.proof = Some(pair);
    let path = caster_io::opsfs::steps_dir(&w.ops).join(format!("{}.json", rec.step));
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    caster_io::opsfs::write_json(&path, &rec).unwrap();
    let ctx = w.ctx_at(&reviewer.cwd, &reviewer.env_refs());
    let review = json!({
        "id": ID, "sha": &head[..7], "reviewer": "sonnet",
        "lenses": [{"name": "correctness", "score": 8}],
        "verdict": "merge", "confirmed": "the run line passes",
        "findings": [{"n": 1, "severity": "NICE", "lens": "tests", "file": "src/x.rs", "line": 4,
            "summary": "a name could be clearer", "evidence": "x", "failure_scenario": "y", "fix": "z", "decision": null}],
        "also": []
    });
    let stop = |review: &serde_json::Value| {
        let fields = json!({"last_assistant_message": format!("```json
{review}
```"), "stop_hook_active": false});
        w.run_with(
            HookEvent::SubagentStop,
            &ctx,
            reviewer.input(HookEvent::SubagentStop, fields),
        )
    };
    let mut forged = review.clone();
    forged["findings"][0]["source"] = json!("proof");
    let out = stop(&forged);
    let reason = out.reason.unwrap_or_default();
    assert!(
        reason.starts_with("REVIEW_INVALID:") && reason.contains("source"),
        "{reason}"
    );
    assert!(!w.ops.join("reviews/g1-s1.json").exists());
    let out = stop(&review);
    assert!(out.decision.is_none(), "{out:?}");
    let recorded: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(w.ops.join("reviews/g1-s1.json")).unwrap()).unwrap();
    let findings = recorded["findings"].as_array().unwrap();
    assert_eq!(findings.len(), 2, "{recorded:#}");
    assert!(findings[0].get("source").is_none(), "{recorded:#}");
    assert_eq!(findings[1]["n"], json!(2));
    assert_eq!(findings[1]["severity"], json!("MUST"));
    assert_eq!(findings[1]["source"], json!("proof"));
    assert!(
        findings[1]["summary"]
            .as_str()
            .unwrap()
            .contains("proof item a.speed crashed"),
        "{recorded:#}"
    );
}

/// E3: an engine step's session records no review and no lane report of its subagents: the engine applies its
/// steps' outputs in its own process, and a step's subagent could otherwise forge a review of its own lane.
#[test]
fn hook_subagent_stop_records_nothing_in_an_engine_step() {
    let w = World::new();
    let step = "20261121-0004-fix-G1-S1";
    let head = w.repo.head();
    let review = json!({
        "id": ID, "sha": &head[..7], "reviewer": "sonnet",
        "lenses": [{"name": "correctness", "score": 8}],
        "verdict": "merge", "confirmed": "the run line passes", "findings": [], "also": []
    });
    let reviewer = w.agent("reviewer", w.root()).with_env("CASTER_ENGINE_STEP", step);
    let out = w.run(
        HookEvent::SubagentStop,
        &reviewer,
        json!({"last_assistant_message": format!("```json\n{review}\n```"), "stop_hook_active": false}),
    );
    assert!(out.decision.is_none(), "{out:?}");
    assert!(!w.ops.join("reviews/g1-s1.json").exists());
    assert!(!w.kinds().contains(&"review.recorded"));
    w.record_lanes();
    let lane = w.lane_agent().with_env("CASTER_ENGINE_STEP", step);
    let out = w.run(
        HookEvent::SubagentStop,
        &lane,
        json!({"last_assistant_message": report(ID)}),
    );
    assert!(out.decision.is_none(), "{out:?}");
    assert!(!w.kinds().contains(&"lane.reported"));
}

#[test]
fn hook_subagent_start_matches_the_pending_launch() {
    let w = World::new();
    let orch = w.orchestrator();
    let prompt = format!("Slice {ID}. Brief docs/process/briefs/{ID}.md (sha 3f2a91c0). Base 4be1c07. Picks: none.");
    assert_passed(&w.pre(
        &orch,
        "Agent",
        json!({"subagent_type": "caster:lane", "prompt": prompt}),
    ));
    // SubagentStart without the prompt (V11) matches the only pending launch of its agent type.
    let out = w.run(HookEvent::SubagentStart, &w.lane_agent(), json!({}));
    let c = context(&out);
    assert!(
        c.contains("caster lane setup --id G1-S1") && c.contains("build/G1-S1"),
        "{c}"
    );
    let lanes = w.lanes();
    assert_eq!(lanes.len(), 1, "{lanes:?}");
    let l = &lanes[0];
    assert_eq!(l.id.as_deref(), Some(ID));
    assert_eq!(l.agent_id.as_deref(), Some(LANE_AGENT));
    assert_eq!(l.state, "running");
    assert_eq!(l.branch.as_deref(), Some("worktree-agent-g1-s1"));
    assert_eq!(l.base.as_deref(), Some(w.repo.head().as_str()));
    assert_eq!(l.kind, LaneKind::Agent);
    let started = w
        .ledger()
        .into_iter()
        .find_map(|l| match l.event {
            Event::LaneStarted(s) => Some(s),
            _ => None,
        })
        .unwrap();
    assert_eq!(started.id.as_deref(), Some(ID));
    assert_eq!(started.agent_type, "caster:lane");
    // The merger gets its facts; a reviewer is not a lane.
    let out = w.run(HookEvent::SubagentStart, &w.agent("merger", w.root()), json!({}));
    assert!(
        context(&out).starts_with("Merger: the integration worktree is"),
        "{out:?}"
    );
    let out = w.run(HookEvent::SubagentStart, &w.agent("reviewer", w.root()), json!({}));
    assert_eq!(out, Default::default());
    assert_eq!(w.lanes().len(), 1);
}

#[test]
fn hook_lane_setup_command_completes_the_record() {
    let w = World::new();
    // A lane the hooks could not match (no pending launch, no prompt): its first command names its ID.
    let sub = Who::agent("a-inline-00000001", "general-purpose", &w.lane);
    w.run(HookEvent::SubagentStart, &sub, json!({}));
    let l = w.lanes().pop().unwrap();
    assert_eq!(l.id, None, "the branch makes it a lane, but its ID is not known yet");
    assert_passed(&w.bash(&sub, "caster lane setup --id G1-S1"));
    let l = w.lanes().pop().unwrap();
    assert_eq!(l.id.as_deref(), Some(ID));
    assert_eq!(l.agent_id.as_deref(), Some("a-inline-00000001"));
    let ids: Vec<Option<String>> = w
        .ledger()
        .into_iter()
        .filter_map(|l| match l.event {
            Event::LaneStarted(s) => Some(s.id),
            _ => None,
        })
        .collect();
    assert_eq!(ids, vec![None, Some(ID.to_string())]);
    // Seeing the command again records nothing new.
    assert_passed(&w.bash(&sub, "caster lane setup --id G1-S1"));
    assert_eq!(w.kinds().iter().filter(|k| **k == "lane.started").count(), 2);
}

#[test]
fn hook_stop_failure_records_the_cut() {
    let w = World::new();
    w.record_lanes();
    let out = w.run(
        HookEvent::StopFailure,
        &w.orchestrator(),
        json!({"error": {"type": "rate_limit_error", "message": "usage limit reached for sk-not-a-key"}}),
    );
    assert_eq!(out, Default::default());
    let cut = w
        .ledger()
        .into_iter()
        .find_map(|l| match l.event {
            Event::Cut(c) => Some(c),
            _ => None,
        })
        .unwrap();
    assert_eq!(cut.error, "rate_limit", "a fixed class, never the error text");
    assert_eq!(cut.lanes, vec![ID.to_string(), "G1-S2".to_string()]);
    assert!(w.lanes().iter().all(|l| l.state == "cut"));
}

#[test]
fn hook_pre_compact_refreshes_the_snapshot() {
    let w = World::new();
    std::fs::remove_file(w.ops.join("snapshot.json")).unwrap();
    let out = w.run(HookEvent::PreCompact, &w.orchestrator(), json!({"trigger": "auto"}));
    assert_eq!(out, Default::default());
    assert_eq!(w.card_calls(), 1);
    assert!(w.ops.join("snapshot.json").exists());
    // A failing card is logged, never shown.
    w.set_card(CardMode::Fail);
    assert_eq!(
        w.run(HookEvent::PreCompact, &w.orchestrator(), json!({})),
        Default::default()
    );
    assert!(w.hooks_log().contains("pre-compact"), "{}", w.hooks_log());
}
