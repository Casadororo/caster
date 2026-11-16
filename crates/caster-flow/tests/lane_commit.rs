//! `lane commit` and the gate (architecture §8.3): the gate runs (or is waited on) before the commit, so the
//! commit's hook only finds the pass and git's timeout never covers a long gate; a failed gate names its step and
//! keeps its log, and so does a commit its hook refuses; hooks generated for another verify are refused up front;
//! a fast pass never answers a code change, a gate that dirties the worktree commits nothing, and a paused gate
//! resumes on the next call.

mod common;

use caster_contracts::CasterError;
use caster_contracts::ErrorCode;
use caster_contracts::flow::{GateMode, GateRecord, GateResult, LaneCommitOutput};
use caster_contracts::input::{GateInstallInput, LaneCommitInput, LaneSetupInput};
use caster_flow::{GateInstallOp, LaneCommitOp, LaneSetupOp};
use caster_io::gatelog;
use caster_op::Op;
use common::{ID, World, config_full, config_with, err, make_executable};
use std::path::{Path, PathBuf};

/// A world whose main root has the generated hooks committed and in use, and a lane worktree for [`ID`] with one
/// change in it.
fn lane_world(cfg: &str, chained: Option<&str>) -> (World, PathBuf) {
    let w = World::with_config(cfg);
    if let Some(script) = chained {
        w.repo.write(".caster/hooks/pre-commit.d/after", script);
        make_executable(&w.root().join(".caster/hooks/pre-commit.d/after"));
    }
    GateInstallOp::run(&w.ctx(), GateInstallInput::default()).expect("gate install");
    w.repo.git(&["add", "--all"]);
    w.repo.git(&["commit", "-q", "--no-verify", "-m", "hooks"]);
    w.repo.git(&["config", "core.hooksPath", ".caster/hooks"]);
    let wt = w.worktree(ID);
    let mut i = LaneSetupInput::default();
    i.id = Some(ID.into());
    LaneSetupOp::run(&w.ctx_at(&wt), i).expect("lane setup");
    std::fs::write(wt.join("work.txt"), "lane work\n").unwrap();
    (w, wt)
}

fn commit(w: &World, wt: &Path) -> Result<LaneCommitOutput, CasterError> {
    let mut i = LaneCommitInput::default();
    i.id = ID.into();
    i.summary = "lane work".into();
    LaneCommitOp::run(&w.ctx_at(wt), i).map(|o| o.0)
}

/// The run logs under `<common>/caster/gate/`, as text.
fn run_logs(w: &World) -> Vec<String> {
    let dir = w.common().join("caster").join("gate");
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.path().extension().is_some_and(|x| x == "log"))
                .filter_map(|e| std::fs::read_to_string(e.path()).ok())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

/// The log path an error names (`; log <path>`).
fn log_of(message: &str) -> PathBuf {
    let rest = message.split("; log ").nth(1).expect("the error names a log");
    PathBuf::from(rest.lines().next().unwrap().trim())
}

#[test]
fn lane_commit_runs_the_gate_before_the_commit() {
    let (w, wt) = lane_world(&config_with("\"sleep 1 && echo verify-ran\"", ""), None);
    let c = commit(&w, &wt).expect("lane commit");
    let tree = w.git_in(&wt, &["rev-parse", "HEAD^{tree}"]);
    let g = c.gate.expect("the commit's gate record");
    assert_eq!(
        (g.result, g.mode, g.tree.as_str()),
        (GateResult::Pass, GateMode::Full, tree.as_str())
    );
    // caster ran the gate (its run log has the step), and the commit's hook found the pass: one line in gate.log.
    assert_eq!(
        w.gate_log(),
        vec![gatelog::format(&g)],
        "the hook did not run the gate again"
    );
    assert!(
        run_logs(&w)
            .iter()
            .any(|l| l.contains("caster: step 1/1") && l.contains("verify-ran")),
        "{:?}",
        run_logs(&w)
    );
}

/// A single-command gate whose recent runs are slow runs detached, and `lane commit` waits on it in the same call.
#[test]
fn lane_commit_waits_on_a_detached_gate() {
    let verify = "sleep 1 && echo detached-ran";
    let (w, wt) = lane_world(
        &config_full(&format!("\"{verify}\""), "", "detach_after_min = 1\n", ""),
        None,
    );
    for n in 1..=3u8 {
        let mut r = GateRecord::default();
        r.result = GateResult::Pass;
        r.tree = format!("{n:040x}");
        r.mode = GateMode::Full;
        r.seconds = 900;
        r.verify_sha8 = gatelog::verify_digest(verify);
        gatelog::append(&w.common(), &r).expect("a seeded record");
    }
    let c = commit(&w, &wt).expect("lane commit");
    let g = c.gate.expect("the commit's gate record");
    assert_eq!(g.result, GateResult::Pass);
    let dir = w.common().join("caster").join("gate");
    let scripts = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "sh"))
        .count();
    assert_eq!(scripts, 1, "the gate ran detached");
    assert!(run_logs(&w).iter().any(|l| l.contains("detached-ran")));
    assert_eq!(w.gate_records().iter().filter(|r| r.tree == g.tree).count(), 1);
}

#[test]
fn lane_commit_failed_gate_names_the_step_and_keeps_the_log() {
    let (w, wt) = lane_world(
        &config_with("[\"echo fine\", \"echo lane-broken >&2; exit 7\"]", ""),
        None,
    );
    let before = w.git_in(&wt, &["rev-parse", "HEAD"]);
    let e = err(commit(&w, &wt));
    assert_eq!(e.code, ErrorCode::GateFailed, "{}", e.message);
    assert!(
        e.message.contains("at step 2 of 2 (exit 7): echo lane-broken"),
        "{}",
        e.message
    );
    assert!(e.message.contains("lane-broken"), "the log's tail: {}", e.message);
    let log = std::fs::read_to_string(log_of(&e.message)).expect("the failed run's log is kept");
    assert!(log.contains("caster: step 2 ended: exit 7"), "{log}");
    assert_eq!(w.git_in(&wt, &["rev-parse", "HEAD"]), before, "nothing was committed");
    assert_eq!(w.gate_records().last().map(|r| r.result), Some(GateResult::Fail));
}

#[test]
fn lane_commit_keeps_the_log_of_a_commit_its_hook_refuses() {
    let (w, wt) = lane_world(
        &config_with("\"echo verify\"", ""),
        Some("#!/bin/sh\necho chained-refusal https://someone:s3cret@example.invalid/repo >&2\nexit 9\n"),
    );
    let e = err(commit(&w, &wt));
    assert_eq!(e.code, ErrorCode::GateFailed, "{}", e.message);
    assert!(e.message.contains("at a chained pre-commit hook"), "{}", e.message);
    assert!(e.message.contains("chained-refusal"), "{}", e.message);
    let log = std::fs::read_to_string(log_of(&e.message)).expect("the refused commit's log is kept");
    assert!(
        log.starts_with("caster: the pre-commit hook refused the commit"),
        "{log}"
    );
    assert!(log.contains("chained-refusal"), "{log}");
    assert!(
        log.contains("https://example.invalid/repo") && !log.contains("s3cret"),
        "the kept log has the URL's credentials scrubbed: {log}"
    );
}

#[test]
fn lane_commit_refuses_hooks_generated_for_another_verify() {
    let (w, wt) = lane_world(&config_with("\"echo verify\"", ""), None);
    // The trusted caster.toml now names another verify; the installed hook still runs the old one.
    std::fs::write(w.root().join("caster.toml"), config_with("\"echo newer\"", "")).unwrap();
    let e = err(commit(&w, &wt));
    assert_eq!(e.code, ErrorCode::GateMissing, "{}", e.message);
    assert!(e.message.contains("another gate.verify"), "{}", e.message);
    assert!(w.gate_log().is_empty(), "no gate ran");
}

/// A full request takes only a full pass: a fast pass recorded for the staged tree (a `gate run --fast`) does not
/// let `lane commit` skip the full verify of a code change.
#[test]
fn lane_commit_runs_the_full_gate_past_a_fast_pass() {
    let verify = "echo full-ran";
    let (w, wt) = lane_world(
        &config_full(
            &format!("\"{verify}\""),
            "",
            "fast = \"echo fast-ran\"\nfast_paths = [\"docs/**\"]\n",
            "",
        ),
        None,
    );
    w.git_in(&wt, &["add", "--all"]);
    let staged = w.git_in(&wt, &["write-tree"]);
    let mut fast = GateRecord::default();
    fast.result = GateResult::Pass;
    fast.tree = staged.clone();
    fast.mode = GateMode::Fast;
    fast.seconds = 1;
    fast.verify_sha8 = gatelog::verify_digest(verify);
    gatelog::append(&w.common(), &fast).expect("a seeded fast pass");

    let c = commit(&w, &wt).expect("lane commit");
    let g = c.gate.expect("the commit's gate record");
    assert_eq!(
        (g.result, g.mode, g.tree.as_str()),
        (GateResult::Pass, GateMode::Full, staged.as_str())
    );
    assert!(
        run_logs(&w).iter().any(|l| l.contains("full-ran")),
        "the full verify ran: {:?}",
        run_logs(&w)
    );
    assert_eq!(
        w.gate_records()
            .iter()
            .filter(|r| r.tree == staged)
            .map(|r| r.mode)
            .collect::<Vec<_>>(),
        vec![GateMode::Fast, GateMode::Full],
        "one full pass was added, and the commit's hook reused it"
    );
}

/// A gate that passes but leaves a file git does not ignore is `DIRTY_TREE`: the pass is not recorded, so nothing
/// is committed (the hook would run the whole gate again under git's timeout).
#[test]
fn lane_commit_refuses_a_gate_that_dirties_the_worktree() {
    let (w, wt) = lane_world(&config_with("\"echo made > gate-made.txt\"", ""), None);
    let before = w.git_in(&wt, &["rev-parse", "HEAD"]);
    let e = err(commit(&w, &wt));
    assert_eq!(e.code, ErrorCode::DirtyTree, "{}", e.message);
    assert!(e.message.contains("gate-made.txt"), "{}", e.message);
    assert_eq!(w.git_in(&wt, &["rev-parse", "HEAD"]), before, "nothing was committed");
    assert!(
        w.gate_records().iter().all(|r| r.result != GateResult::Pass),
        "no pass is recorded: {:?}",
        w.gate_log()
    );
}

/// A verify with steps pauses at the call's budget (here: step 2's last known duration would overrun it), says
/// to run `lane commit` again, and the next call runs only the steps left, then commits.
#[test]
fn lane_commit_resumes_a_paused_gate_and_then_commits() {
    let (one, two) = ("echo step-one-ran", "echo step-two-ran");
    let (w, wt) = lane_world(&config_with(&format!("[\"{one}\", \"{two}\"]"), ""), None);
    let dir = w.common().join("caster").join("gate");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("durations.json"),
        format!("{{\"{}\": 100000}}", gatelog::verify_digest(two)),
    )
    .unwrap();
    let before = w.git_in(&wt, &["rev-parse", "HEAD"]);

    let e = err(commit(&w, &wt));
    assert_eq!(e.code, ErrorCode::GateRunning, "{}", e.message);
    assert!(
        e.message.contains("steps 1-1 of 2") && e.message.contains("`caster lane commit G1-S1 -m 'lane work'`"),
        "{}",
        e.message
    );
    assert!(e.message.contains("from step 2"), "{}", e.message);
    assert_eq!(w.git_in(&wt, &["rev-parse", "HEAD"]), before, "nothing was committed");
    assert!(w.gate_log().is_empty(), "no result yet");

    let c = commit(&w, &wt).expect("the second lane commit");
    let g = c.gate.expect("the commit's gate record");
    assert_eq!((g.result, g.mode), (GateResult::Pass, GateMode::Full));
    let logs = run_logs(&w);
    assert_eq!(
        logs.iter().filter(|l| l.contains("step-one-ran")).count(),
        1,
        "step 1 ran once: {logs:?}"
    );
    assert!(
        logs.iter()
            .any(|l| l.contains("caster: step 2/2") && !l.contains("caster: step 1/2")),
        "the second call ran only step 2: {logs:?}"
    );
    assert_eq!(w.gate_log().len(), 1, "one pass, which the commit's hook reused");
}
