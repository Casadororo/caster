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

/// A project with the Head and one specialist, `alpha`, whose rubric on the integration branch holds an item the
/// owner wrote that the lint would refuse; a lane worktree for [`ID`] with hooks in use, as [`lane_world`] makes.
fn proof_lane_world() -> (World, PathBuf) {
    let cfg = "schema = 2\n\n[project]\nid = \"fixture\"\n\n[git]\nrequire_private = false\n\n\
               [gate]\nverify = \"echo verify\"\n\n[proof]\ninstrument_paths = [\"tools/proof/**\"]\n\n\
               [specialists.head]\nslices = [\"G*\"]\ncharter = \"G0\"\nowns = [\"src/**\"]\n\n\
               [specialists.alpha]\nslices = [\"DOC*\"]\ncharter = \"DOC0\"\nowns = [\"docs/**\"]\n";
    let w = World::with_config(cfg);
    w.repo.write(PROOF_RUBRIC, OWNER_RUBRIC);
    GateInstallOp::run(&w.ctx(), GateInstallInput::default()).expect("gate install");
    w.repo.git(&["add", "--all"]);
    w.repo
        .git(&["commit", "-q", "--no-verify", "-m", "hooks and alpha's rubric"]);
    w.repo.git(&["config", "core.hooksPath", ".caster/hooks"]);
    let wt = w.worktree(ID);
    let mut i = LaneSetupInput::default();
    i.id = Some(ID.into());
    LaneSetupOp::run(&w.ctx_at(&wt), i).expect("lane setup");
    (w, wt)
}

const PROOF_RUBRIC: &str = "specialists/alpha/proof/rubric.toml";
/// The owner's rubric: one item the lint refuses (an imperative), which no lane change is judged for.
const OWNER_RUBRIC: &str = "[[item]]\nid = \"alpha.old\"\nquestion = \"Check the outline?\"\nseverity = \"must\"\n";

/// Writes `text` at `rel` in the lane worktree `wt`.
fn put(wt: &Path, rel: &str, text: &str) {
    let p = wt.join(rel);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

/// What the merge refuses in a lane's proof files whatever the owner allows (docs/design/specialists.md §7.6) is
/// refused by `lane commit` before the gate, where the lane can still fix it: a rubric that does not parse (with its
/// format), an item it adds that does not lint or names a golden that is no file, mutant specs and an exam that do
/// not parse; each `EXAM_INVALID`, naming the file and the problem, nothing committed and no gate run. The owner's
/// item the lint would refuse is not judged again, and a well-formed rubric commits.
#[test]
fn lane_commit_refuses_proof_files_the_merge_would_refuse() {
    let (w, wt) = proof_lane_world();
    let before = w.git_in(&wt, &["rev-parse", "HEAD"]);
    let refused = |want: &[&str]| {
        let e = err(commit(&w, &wt));
        assert_eq!(e.code, ErrorCode::ExamInvalid, "{}", e.message);
        for s in want {
            assert!(e.message.contains(s), "{s}: {}", e.message);
        }
        assert!(!e.message.contains("alpha.old"), "{}", e.message);
        assert_eq!(w.git_in(&wt, &["rev-parse", "HEAD"]), before, "nothing was committed");
        assert!(w.gate_log().is_empty(), "no gate ran");
        e.message
    };

    // The layout a lane guessed: `[items."<id>"]`, as the exam has it.
    put(
        &wt,
        PROOF_RUBRIC,
        &format!("{OWNER_RUBRIC}\n[items.\"alpha.edge\"]\nquestion = \"Is the edge visible?\"\nseverity = \"must\"\n"),
    );
    refused(&[
        "nothing committed",
        "specialists/alpha/proof/rubric.toml: does not parse",
        "unknown field `items`",
        "a rubric is `[[item]]` tables",
    ]);

    // An added item that is not one binary question, and one whose golden is no file.
    put(
        &wt,
        PROOF_RUBRIC,
        &format!(
            "{OWNER_RUBRIC}\n[[item]]\nid = \"alpha.edge\"\nquestion = \"Is the edge visible? Evidence: the log.\"\n\
             severity = \"must\"\n\n[[item]]\nid = \"alpha.look\"\nquestion = \"Does it look like the golden?\"\n\
             severity = \"should\"\ngolden = \"golden/none.png\"\n"
        ),
    );
    refused(&[
        "rubric.toml: rubric RB003 alpha.edge",
        "rubric item alpha.look: its golden golden/none.png is no file",
    ]);

    // A well-formed rubric, but mutant specs and an exam that do not parse.
    let rubric = format!(
        "{OWNER_RUBRIC}\n[[item]]\nid = \"alpha.edge\"\nquestion = \"Is the edge visible?\"\nseverity = \"must\"\n"
    );
    put(&wt, PROOF_RUBRIC, &rubric);
    put(
        &wt,
        "specialists/alpha/proof/mutants.toml",
        "[[mutants]]\nitem = \"alpha.edge\"\n",
    );
    put(
        &wt,
        "specialists/alpha/proof/exam.toml",
        "[items.\"alpha.edge\"]\nkind = \"judge\"\nbogus = 1\n",
    );
    let msg = refused(&[
        "specialists/alpha/proof/mutants.toml: does not parse",
        "mutant specs are `[[mutant]]` tables",
        "specialists/alpha/proof/exam.toml: does not parse",
    ]);
    assert!(!msg.contains("rubric.toml"), "the rubric is fine now: {msg}");

    // Without them it commits; a file under a directory that is no configured specialist is the merge's to judge.
    std::fs::remove_file(wt.join("specialists/alpha/proof/mutants.toml")).unwrap();
    std::fs::remove_file(wt.join("specialists/alpha/proof/exam.toml")).unwrap();
    put(&wt, "specialists/zeta/proof/rubric.toml", "not toml [\n");
    let c = commit(&w, &wt).expect("a well-formed rubric commits");
    assert_eq!(c.gate.expect("the commit's gate record").result, GateResult::Pass);
    assert_eq!(
        w.git_in(&wt, &["show", &format!("HEAD:{PROOF_RUBRIC}")])
            .replace('\r', ""),
        rubric.trim_end()
    );
}

/// What the engine's proof step leaves for `receipt` in the ops dir `ops`: its `proof.ran` line, then its done step
/// record holding the pair and the line's digest, so the receipt counts (`caster_io::receipts::Receipts::index`).
fn proof_step(ops: &Path, receipt: caster_contracts::proof::Receipt) {
    use caster_contracts::engine::{StepKind, StepProof, StepRecord, StepState};
    use caster_contracts::ledger::{Event, Source};
    let mut pair = StepProof::default();
    pair.lane_head = receipt.lane_head.clone();
    pair.integration = receipt.integration.clone();
    pair.subject = receipt.subject.clone();
    pair.receipt = caster_io::receipts::receipt_digest(&receipt);
    let mut rec = StepRecord::default();
    rec.v = 1;
    rec.step = receipt.step.clone();
    rec.kind = StepKind::Proof;
    rec.slice = Some(receipt.id.clone());
    rec.state = StepState::Done;
    rec.proof = Some(pair);
    caster_io::ledger::Ledger::open(ops)
        .unwrap()
        .append_at(caster_op::fakes::epoch(), Event::ProofRan(receipt), Source::engine())
        .unwrap();
    let path = caster_io::opsfs::steps_dir(ops).join(format!("{}.json", rec.step));
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    caster_io::opsfs::write_json(&path, &rec).unwrap();
}

/// A noise floor the merge would refuse whatever the owner allows (R-PROOF-01: it cites no receipt that counts, or
/// one whose runs of the item agree) is refused by `lane commit` with the ratchet's own reading, `EXAM_INVALID`,
/// nothing committed and no gate run; a citation of a lane head whose proof step measured the item vary commits.
/// Acceptance pass 13: a lane cited its own base commit, which no proof step measured, and only the merge refused it.
#[test]
fn lane_commit_refuses_a_noise_floor_no_receipt_measured() {
    let (w, wt) = proof_lane_world();
    let before = w.git_in(&wt, &["rev-parse", "HEAD"]);
    let exam = "[items.\"alpha.style\"]\nkind = \"producer\"\ntier = \"baseline\"\nlabel = \"the style check passes\"\n\
                instrument = \"tools/proof/check.py\"\nuses = [\"tools/proof/check.py\"]\nargs = \"--check style\"\n\
                threshold = { failures_max = { value = 0, direction = \"lower_is_tighter\", \
                noise_floor = \"DOC0-S9@abcdef12\" } }\n";
    put(&wt, "specialists/alpha/proof/exam.toml", exam);
    let refused = |want: &str| {
        let e = err(commit(&w, &wt));
        assert_eq!(e.code, ErrorCode::ExamInvalid, "{}", e.message);
        assert!(
            e.message.contains(
                "specialists/alpha/proof/exam.toml: alpha.style: threshold failures_max's noise floor DOC0-S9@abcdef12"
            ) && e.message.contains(want)
                && e.message.contains("drop it"),
            "{want}: {}",
            e.message
        );
        assert_eq!(w.git_in(&wt, &["rev-parse", "HEAD"]), before, "nothing was committed");
        assert!(w.gate_log().is_empty(), "no gate ran");
    };
    refused("cites no proof.ran receipt of DOC0-S9 at abcdef12");

    let receipt = |n: u32, values: &[f64]| {
        let mut r = caster_contracts::proof::Receipt::default();
        r.id = "DOC0-S9".into();
        r.step = format!("20260101-00{n}-proof-DOC0-S9");
        r.lane_head = format!("abcdef12{}", "3".repeat(32));
        r.integration = "1".repeat(40);
        r.subject = "2".repeat(40);
        for v in values {
            let mut run = caster_contracts::proof::ReceiptItem::default();
            run.item = "alpha.style".into();
            run.value = Some(*v);
            r.items.push(run);
        }
        r
    };
    // A line no done proof step record backs counts for nothing, even with runs that differ.
    caster_io::ledger::Ledger::open(&w.ops)
        .unwrap()
        .append_at(
            caster_op::fakes::epoch(),
            caster_contracts::ledger::Event::ProofRan(receipt(9, &[0.0, 1.0])),
            caster_contracts::ledger::Source::engine(),
        )
        .unwrap();
    refused("cites no proof.ran receipt of DOC0-S9 at abcdef12");

    // Runs that agree measure no noise.
    proof_step(&w.ops, receipt(1, &[0.0, 0.0]));
    refused("measured no variation of alpha.style");

    proof_step(&w.ops, receipt(2, &[0.0, 1.0]));
    let c = commit(&w, &wt).expect("a noise floor a receipt measured commits");
    assert_eq!(c.gate.expect("the commit's gate record").result, GateResult::Pass);
}
