//! The gate on a FixtureRepo (architecture §8.3, R-GATE-01): the record kept only for a clean tree, the detached
//! gate with `gate wait`, the resumable foreground gate of a verify with steps, the public `gate_run` behind
//! `FlowGate`, and the generated `pre-commit` hook run by a real `git commit`, which writes the `gate.log` line
//! format caster-io reads and then runs the chained hooks.

mod common;

use caster_contracts::ErrorCode;
use caster_contracts::flow::{GateMode, GateRecord, GateResult};
use caster_contracts::input::{GateCheckInput, GateInstallInput, GateLastInput, GateRunInput, GateWaitInput};
use caster_flow::{FlowGate, GateCheckOp, GateInstallOp, GateLastOp, GateRunOp, GateWaitOp, LFS_HOOKS, gate_run};
use caster_io::gatelog;
use caster_op::{GateRunner, Op};
use caster_testkit::FixtureRepo;
use common::{VERIFY, World, config, config_full, config_with, err, make_executable};
use std::path::Path;
use std::time::{Duration, Instant};

fn gate(
    w: &World,
    input: GateRunInput,
) -> Result<caster_contracts::flow::GateRunOutput, caster_contracts::CasterError> {
    GateRunOp::run(&w.ctx(), input).map(|o| o.0)
}

/// A path as sh writes it on every OS.
fn sh_path(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// Commits the index with a real `git commit` (hooks on), returning the status and stderr.
fn git_commit(w: &World, args: &[&str]) -> (bool, String) {
    let out = w
        .repo
        .git_command()
        .arg("commit")
        .args(args)
        .output()
        .expect("git commit spawns");
    (out.status.success(), String::from_utf8_lossy(&out.stderr).into_owned())
}

#[test]
fn gate_records_only_clean_tree() {
    let w = World::with_config(&config());
    let digest = gatelog::verify_digest(VERIFY);

    // An untracked file: the gate passes, but the result says nothing about the index's tree.
    w.repo.write("stray.txt", "not staged\n");
    let out = gate(&w, GateRunInput::default()).expect("the gate runs");
    let r = out.record.expect("a record");
    assert_eq!(r.result, GateResult::Pass);
    assert!(r.dirty, "an untracked file makes the record dirty");
    assert!(
        out.explain.iter().any(|e| e.starts_with("not recorded")),
        "{:?}",
        out.explain
    );
    assert!(
        w.gate_log().is_empty(),
        "a dirty result is not logged: {:?}",
        w.gate_log()
    );

    // An unstaged change to a tracked file: still dirty.
    std::fs::remove_file(w.root().join("stray.txt")).unwrap();
    w.repo.write("caster.toml", &format!("{}\n# edited\n", config()));
    let r = gate(&w, GateRunInput::default())
        .expect("the gate runs")
        .record
        .unwrap();
    assert!(r.dirty);
    assert!(w.gate_log().is_empty());
    w.repo.git(&["checkout", "--", "caster.toml"]);

    // A clean worktree: logged once, keyed by the index's tree and the verify digest, in caster-io's format.
    let tree = w.repo.git(&["write-tree"]);
    let r = gate(&w, GateRunInput::default())
        .expect("the gate runs")
        .record
        .unwrap();
    assert!(!r.dirty);
    assert_eq!(
        (r.tree.as_str(), r.verify_sha8.as_str()),
        (tree.as_str(), digest.as_str())
    );
    let log = w.gate_log();
    assert_eq!(log, vec![gatelog::format(&r)]);

    // The pass is reused: a second run does not run the gate again or log a second line.
    let again = gate(&w, GateRunInput::default()).expect("the gate answers");
    assert_eq!(again.record.as_ref(), Some(&r));
    assert!(
        again.explain.iter().any(|e| e.contains("already exists")),
        "{:?}",
        again.explain
    );
    assert_eq!(w.gate_log().len(), 1);
    let last = GateLastOp::run(&w.ctx(), GateLastInput::default())
        .expect("gate last")
        .0;
    assert_eq!(last.record, Some(r.clone()));

    // A verify that leaves a file behind dirties its own result: the public gate (FlowGate) does not log it.
    let made = FlowGate
        .run(&w.ctx(), w.root(), GateMode::Full, "echo x > made.txt")
        .expect("the gate runs");
    assert_eq!(made.result, GateResult::Pass);
    assert!(made.dirty);
    assert_eq!(made.verify_sha8, gatelog::verify_digest("echo x > made.txt"));
    assert_eq!(w.gate_log().len(), 1, "{:?}", w.gate_log());
    std::fs::remove_file(w.root().join("made.txt")).unwrap();

    // A failing gate on a clean tree is logged as a fail and is GATE_FAILED for `gate run`.
    let failed = gate_run(&w.ctx(), w.root(), GateMode::Full, "echo broken >&2; exit 3", false).expect("it ran");
    assert_eq!(failed.result, GateResult::Fail);
    assert!(!failed.dirty);
    assert_eq!(w.gate_log().last(), Some(&gatelog::format(&failed)));
    let w2 = World::with_config(&config_with("\"echo broken >&2; exit 3\"", ""));
    let e = err(gate(&w2, GateRunInput::default()));
    assert_eq!(e.code, ErrorCode::GateFailed);
    assert!(
        e.message.contains("exit 3") && e.message.contains("broken"),
        "{}",
        e.message
    );
}

#[test]
fn gate_explain_and_fast_path() {
    let w = World::with_config(&config_full(
        &format!("\"{VERIFY}\""),
        "",
        "fast = \"echo fast\"
fast_paths = [\"docs/**\"]
",
        "",
    ));
    // Only docs staged: the fast gate.
    w.repo.write("docs/a.md", "a\n");
    w.repo.git(&["add", "docs/a.md"]);
    let mut i = GateRunInput::default();
    i.explain = true;
    let ex = gate(&w, i).expect("explain");
    assert!(ex.record.is_none());
    assert!(
        ex.explain.iter().any(|e| e.starts_with("mode: fast")),
        "{:?}",
        ex.explain
    );
    assert!(w.gate_log().is_empty(), "--explain runs nothing");
    let r = gate(&w, GateRunInput::default())
        .expect("the fast gate")
        .record
        .unwrap();
    assert_eq!(r.mode, GateMode::Fast);
    assert_eq!(
        r.verify_sha8,
        gatelog::verify_digest(VERIFY),
        "a fast pass is keyed by the verify digest"
    );
    // A source file staged too: the full gate; --full forces it.
    w.repo.write("src.txt", "x\n");
    w.repo.git(&["add", "src.txt"]);
    let r = gate(&w, GateRunInput::default())
        .expect("the full gate")
        .record
        .unwrap();
    assert_eq!(r.mode, GateMode::Full);
}

#[test]
fn gate_detached_wait() {
    let marker = "detached gate ran";
    let w = World::with_config(&config_with(&format!("\"sleep 2 && echo '{marker}'\""), ""));
    let tree = w.repo.git(&["write-tree"]);
    let mut i = GateRunInput::default();
    i.detach = true;
    let started = Instant::now();
    let e = err(gate(&w, i));
    assert_eq!(e.code, ErrorCode::GateRunning, "{}", e.message);
    assert!(e.message.contains("caster gate wait"), "{}", e.message);

    // The verify sleeps 2 s, so a 1 s wait returns GATE_RUNNING again, and nothing is logged yet.
    let mut short = GateWaitInput::default();
    short.timeout = 1;
    let e = err(GateWaitOp::run(&w.ctx(), short).map(|o| o.0));
    assert_eq!(e.code, ErrorCode::GateRunning, "{}", e.message);
    assert!(w.gate_log().is_empty());

    // The next wait returns the pass the detached runner logged in the hook's line format.
    let mut long = GateWaitInput::default();
    long.timeout = 60;
    let out = GateWaitOp::run(&w.ctx(), long.clone()).expect("gate wait").0;
    assert!(started.elapsed() >= Duration::from_secs(2));
    let r = out.record.expect("a record");
    assert_eq!(r.result, GateResult::Pass);
    assert_eq!(r.tree, tree);
    assert!(!r.dirty);
    assert!(r.seconds >= 1, "{r:?}");
    assert_eq!(w.gate_log(), vec![gatelog::format(&r)]);
    let log = std::fs::read_to_string(out.log.as_deref().expect("a log")).expect("the run's log");
    assert!(log.contains(marker), "{log}");
    assert!(out.run.is_some());

    // Waiting again answers at once with the same result; the ledger has it once.
    let again = GateWaitOp::run(&w.ctx(), long).expect("gate wait").0;
    assert_eq!(again.record, Some(r));
    let ledger = std::fs::read_to_string(w.ops.join("ledger.jsonl")).unwrap_or_default();
    assert_eq!(ledger.matches("\"gate.passed\"").count(), 1, "{ledger}");

    // A worktree with no detached run has nothing to wait for.
    let w3 = World::with_config(&config());
    let e = err(GateWaitOp::run(&w3.ctx(), GateWaitInput::default()).map(|o| o.0));
    assert_eq!(e.code, ErrorCode::GateMissing);
}

/// The resumable foreground gate (the V14 fallback, §8.3) through the `gate run` op: a verify of two steps whose
/// recent full gates would detach a single command still runs in the foreground, pauses at the step budget with
/// `GATE_RUNNING`, and the next call continues from the unfinished step and records the pass for the tree.
#[test]
fn gate_resumable_through_the_op() {
    // Two steps that note each run in a file outside the worktree; step 2 fails while a marker file exists.
    let repo = FixtureRepo::new("main");
    let ran = repo.scratch().join("steps.out");
    let marker = repo.scratch().join("broken");
    let step1 = format!("echo one >> '{}'", sh_path(&ran));
    let step2 = format!("test ! -e '{}' && echo two >> '{}'", sh_path(&marker), sh_path(&ran));
    let w = World::new(repo.config(&config_with(&format!("[\"{step1}\", \"{step2}\"]"), "")));
    let common = w.common();
    let digest = gatelog::verify_digest(&format!("{step1} && {step2}"));
    let runs = || std::fs::read_to_string(&ran).unwrap_or_default();

    // Three recent full gates of 15 minutes, over gate.detach_after_min (8): a single command would detach.
    for n in 1..=3u8 {
        let mut r = GateRecord::default();
        r.result = GateResult::Pass;
        r.tree = format!("{n:040x}");
        r.mode = GateMode::Full;
        r.seconds = 900;
        r.verify_sha8 = digest.clone();
        gatelog::append(&common, &r).expect("a seeded record");
    }
    // Step 2 last took 10 minutes, so after step 1 the call stops before it would overrun the 540 s budget.
    let gate_dir = common.join("caster").join("gate");
    std::fs::create_dir_all(&gate_dir).unwrap();
    std::fs::write(
        gate_dir.join("durations.json"),
        format!("{{\"{}\": 600}}", gatelog::verify_digest(&step2)),
    )
    .unwrap();

    let mut i = GateRunInput::default();
    i.explain = true;
    let ex = gate(&w, i).expect("explain").explain;
    assert!(ex.iter().any(|e| e.contains(&digest)), "{ex:?}");
    assert!(
        ex.iter().any(|e| e.starts_with("detach: no")),
        "steps run in the foreground: {ex:?}"
    );
    assert!(ex.iter().any(|e| e.starts_with("resumable")), "{ex:?}");

    // The first call runs step 1 and pauses: GATE_RUNNING, no pass logged, no detached runner started.
    let tree = w.repo.git(&["write-tree"]);
    let e = err(gate(&w, GateRunInput::default()));
    assert_eq!(e.code, ErrorCode::GateRunning, "{}", e.message);
    assert!(
        e.message.contains("steps 1-1 of 2") && e.message.contains("from step 2"),
        "{}",
        e.message
    );
    assert_eq!(runs(), "one\n");
    assert!(gatelog::find_pass(&common, &tree, &digest).is_none());
    let scripts = std::fs::read_dir(&gate_dir)
        .unwrap()
        .flatten()
        .filter(|f| f.path().extension().is_some_and(|x| x == "sh"))
        .count();
    assert_eq!(scripts, 0, "the resumable gate does not detach");
    // `gate wait` points back to `gate run`, which continues.
    let e = err(GateWaitOp::run(&w.ctx(), GateWaitInput::default()).map(|o| o.0));
    assert_eq!(e.code, ErrorCode::GateRunning, "{}", e.message);
    assert!(e.message.contains("resumable"), "{}", e.message);

    // The next call continues from step 2 (step 1 does not run again) and logs the pass for the tree.
    let out = gate(&w, GateRunInput::default()).expect("the gate finishes");
    let r = out.record.expect("a record");
    assert_eq!(runs(), "one\ntwo\n", "no step ran twice");
    assert_eq!((r.result, r.mode, r.dirty), (GateResult::Pass, GateMode::Full, false));
    assert_eq!(
        (r.tree.as_str(), r.verify_sha8.as_str()),
        (tree.as_str(), digest.as_str())
    );
    assert_eq!(out.steps.len(), 2, "the record covers both steps: {:?}", out.steps);
    assert_eq!(w.gate_log().last(), Some(&gatelog::format(&r)));

    // Another tree with step 2 failing: GATE_FAILED at step 2, logged as a fail. A red gate keeps no progress,
    // so once the cause is gone the next call starts over at step 1.
    w.repo.write("src.txt", "x\n");
    w.repo.git(&["add", "src.txt"]);
    let tree2 = w.repo.git(&["write-tree"]);
    std::fs::write(&marker, "").unwrap();
    let e = err(gate(&w, GateRunInput::default()));
    assert_eq!(e.code, ErrorCode::GateFailed, "{}", e.message);
    assert!(e.message.contains("step 2 of 2"), "{}", e.message);
    let last = w.gate_records().pop().expect("the failure is logged");
    assert_eq!((last.result, last.tree.as_str()), (GateResult::Fail, tree2.as_str()));
    std::fs::remove_file(&marker).unwrap();
    let r = gate(&w, GateRunInput::default())
        .expect("the gate passes")
        .record
        .expect("a record");
    assert_eq!((r.result, r.tree.as_str()), (GateResult::Pass, tree2.as_str()));
    assert_eq!(runs(), "one\ntwo\none\none\ntwo\n");
}

#[test]
fn gate_pre_commit_hook_logs_and_chains() {
    let w = World::with_config(&config_full(
        &format!("\"{VERIFY}\""),
        "hooks_chain = [\".old-hooks\"]
",
        "fast = \"echo fast\"
fast_paths = [\"docs/**\"]
",
        "",
    ));
    let marker = w.repo.scratch().join("chain.log");
    let log_path = sh_path(&gatelog::path(&w.common()));
    let note = |tag: &str| {
        format!(
            "#!/bin/sh\nprintf '%s %s\\n' {tag} \"$(wc -l < '{log_path}' | tr -d ' ')\" >> '{}'\n",
            sh_path(&marker)
        )
    };
    w.repo.write(".old-hooks/pre-commit", &note("old"));
    make_executable(&w.root().join(".old-hooks/pre-commit"));
    w.repo.write(".caster/hooks/pre-commit.d/10-after", &note("dir"));
    make_executable(&w.root().join(".caster/hooks/pre-commit.d/10-after"));

    let installed = GateInstallOp::run(&w.ctx(), GateInstallInput::default())
        .expect("gate install")
        .0;
    assert!(installed.ok);
    assert_eq!(installed.chained, vec![".old-hooks".to_string()]);
    w.repo.git(&["config", "core.hooksPath", ".caster/hooks"]);

    // A real commit runs the generated hook: the full gate, one gate.log line, then both chained hooks.
    w.repo.write("src.txt", "one\n");
    w.repo.git(&["add", "--all"]);
    let (ok, stderr) = git_commit(&w, &["-q", "-m", "first"]);
    assert!(ok, "the commit passes the gate: {stderr}");
    assert!(stderr.contains("running the full gate"), "{stderr}");
    let tree = w.repo.git(&["rev-parse", "HEAD^{tree}"]);
    let log = w.gate_log();
    assert_eq!(log.len(), 1, "{log:?}");
    let r = gatelog::parse_line(&log[0]).expect("the hook's line parses");
    assert_eq!(gatelog::format(&r), log[0], "the hook writes caster-io's exact format");
    assert_eq!(r.result, GateResult::Pass);
    assert_eq!(r.mode, GateMode::Full);
    assert_eq!(r.tree, tree);
    assert_eq!(r.verify_sha8, gatelog::verify_digest(VERIFY));
    let chain = std::fs::read_to_string(&marker).expect("the chained hooks ran");
    assert_eq!(chain, "old 1\ndir 1\n", "the chain runs after the line is written");

    // The same tree again: the hook finds the pass and does not run the gate, and the chain still runs.
    let (ok, stderr) = git_commit(&w, &["-q", "--allow-empty", "-m", "again"]);
    assert!(ok, "{stderr}");
    assert!(stderr.contains("already passed"), "{stderr}");
    assert_eq!(w.gate_log().len(), 1);
    assert_eq!(std::fs::read_to_string(&marker).unwrap().lines().count(), 4);

    // Only docs staged: the fast gate, logged under the verify digest.
    w.repo.write("docs/guide.md", "words\n");
    w.repo.git(&["add", "docs/guide.md"]);
    let (ok, stderr) = git_commit(&w, &["-q", "-m", "docs"]);
    assert!(ok, "{stderr}");
    let r = gatelog::parse_line(w.gate_log().last().unwrap()).unwrap();
    assert_eq!(r.mode, GateMode::Fast);
    assert_eq!(r.verify_sha8, gatelog::verify_digest(VERIFY));
    assert_eq!(r.tree, w.repo.git(&["rev-parse", "HEAD^{tree}"]));
}

#[test]
fn gate_pre_commit_hook_refuses_a_failing_gate() {
    let w = World::with_config(&config_with("\"echo nope >&2; exit 4\"", ""));
    let marker = w.repo.scratch().join("chain.log");
    w.repo.write(
        ".caster/hooks/pre-commit.d/after",
        &format!("#!/bin/sh\necho ran >> '{}'\n", sh_path(&marker)),
    );
    make_executable(&w.root().join(".caster/hooks/pre-commit.d/after"));
    GateInstallOp::run(&w.ctx(), GateInstallInput::default()).expect("gate install");
    w.repo.git(&["config", "core.hooksPath", ".caster/hooks"]);
    w.repo.write("src.txt", "x\n");
    // Everything staged, the hooks too, so the worktree matches the index and the failure is logged.
    w.repo.git(&["add", "--all"]);
    let before = w.repo.git(&["rev-parse", "HEAD"]);
    let (ok, stderr) = git_commit(&w, &["-q", "-m", "refused"]);
    assert!(!ok, "a failing gate refuses the commit");
    assert!(stderr.contains("the commit is refused"), "{stderr}");
    assert_eq!(w.repo.git(&["rev-parse", "HEAD"]), before);
    let r = gatelog::parse_line(&w.gate_log()[0]).expect("the failure is logged");
    assert_eq!(r.result, GateResult::Fail);
    assert!(!marker.exists(), "the chain does not run after a refused gate");
}

/// A chained file in `pre-commit.d/` that lost its executable mode is skipped with a warning, never silently.
#[test]
fn gate_pre_commit_hook_warns_on_a_chained_file_that_is_not_executable() {
    let w = World::with_config(&config());
    let marker = w.repo.scratch().join("chain.log");
    // No shebang and no mode bit: not executable for sh on every OS.
    w.repo.write(
        ".caster/hooks/pre-commit.d/off",
        &format!("echo ran >> '{}'\n", sh_path(&marker)),
    );
    GateInstallOp::run(&w.ctx(), GateInstallInput::default()).expect("gate install");
    w.repo.git(&["config", "core.hooksPath", ".caster/hooks"]);
    w.repo.write("src.txt", "x\n");
    w.repo.git(&["add", "--all"]);
    let (ok, stderr) = git_commit(&w, &["-q", "-m", "first"]);
    assert!(ok, "{stderr}");
    assert!(
        stderr.contains("caster: skipped pre-commit.d/off, which is not executable"),
        "{stderr}"
    );
    assert!(!marker.exists(), "the file is skipped");
    #[cfg(unix)]
    {
        let check = GateCheckOp::run(&w.ctx(), GateCheckInput::default())
            .expect("gate check")
            .0;
        assert!(
            check
                .findings
                .iter()
                .any(|f| f.starts_with("pre-commit.d/off is not executable")),
            "{:?}",
            check.findings
        );
    }
}

#[test]
fn gate_install_lfs_delegates_and_passthrough() {
    let w = World::with_config(&config_full(
        &format!("\"{VERIFY}\""),
        "hooks_chain = [\".husky/_\"]\n",
        "",
        "",
    ));
    w.repo
        .write(".gitattributes", "*.bin filter=lfs diff=lfs merge=lfs -text\n");
    w.repo.write(".husky/_/commit-msg", "#!/bin/sh\nexit 0\n");
    w.repo.write(".husky/_/pre-commit.sample", "#!/bin/sh\nexit 0\n");
    let out = GateInstallOp::run(&w.ctx(), GateInstallInput::default())
        .expect("gate install")
        .0;
    assert!(out.lfs);
    let mut hooks = out.hooks.clone();
    hooks.sort();
    assert_eq!(
        hooks,
        vec![
            "commit-msg",
            "post-checkout",
            "post-commit",
            "post-merge",
            "pre-commit",
            "pre-push"
        ]
    );
    let dir = w.root().join(".caster/hooks");
    let read = |n: &str| std::fs::read_to_string(dir.join(n)).expect("a written hook");
    assert!(read("pre-push").contains("git lfs pre-push \"$@\""));
    for h in LFS_HOOKS {
        assert!(read(h).contains(&format!("git lfs {h} \"$@\"")), "{h}");
    }
    assert!(read("commit-msg").contains("caster_chain commit-msg \"$@\""));
    assert!(read("pre-commit").contains(&gatelog::verify_digest(VERIFY)));
    for name in &hooks {
        assert!(!read(name).contains('\r'), "{name} has LF endings");
    }

    // gate check: clean right after install (once git uses the dir); an edited hook is reported.
    w.repo.git(&["config", "core.hooksPath", ".caster/hooks"]);
    let check = GateCheckOp::run(&w.ctx(), GateCheckInput::default())
        .expect("gate check")
        .0;
    assert!(check.ok, "{:?}", check.findings);
    std::fs::write(dir.join("pre-push"), "#!/bin/sh\nexit 0\n").unwrap();
    let check = GateCheckOp::run(&w.ctx(), GateCheckInput::default())
        .expect("gate check")
        .0;
    assert!(!check.ok);
    assert!(
        check.findings.iter().any(|f| f.starts_with("pre-push differs")),
        "{:?}",
        check.findings
    );
    let mut plan_ctx = w.ctx();
    plan_ctx.opts.plan = true;
    GateInstallOp::run(&plan_ctx, GateInstallInput::default()).expect("gate install --plan");
    assert_eq!(read("pre-push"), "#!/bin/sh\nexit 0\n", "--plan writes nothing");
}

/// `gate install` over a tracked hook: the index entry becomes executable, and its staged blob stays the one
/// that was there, so the install stages no content.
#[test]
fn gate_install_sets_the_index_mode_without_staging_content() {
    let w = World::with_config(&config());
    w.repo.write(".caster/hooks/pre-commit", "#!/bin/sh\nexit 0\n");
    w.repo.git(&["add", "--", ".caster/hooks/pre-commit"]);
    w.repo
        .git(&["update-index", "--chmod=-x", "--", ".caster/hooks/pre-commit"]);
    w.repo.git(&["commit", "-q", "--no-verify", "-m", "an old hook"]);
    let entry = |w: &World| w.repo.git(&["ls-files", "--stage", "--", ".caster/hooks/pre-commit"]);
    let before = entry(&w);
    assert!(before.starts_with("100644 "), "{before}");
    GateInstallOp::run(&w.ctx(), GateInstallInput::default()).expect("gate install");
    let after = entry(&w);
    let blob = |e: &str| e.split_whitespace().nth(1).map(str::to_string);
    assert!(after.starts_with("100755 "), "{after}");
    assert_eq!(blob(&after), blob(&before), "the staged content is unchanged");
    assert_ne!(
        w.repo.git(&["diff", "--name-only"]),
        "",
        "the new hook text is a worktree change, not a staged one"
    );
}

/// A full request is never answered by a fast pass (Q3's entry test): the docs-only gate records a fast pass for a
/// tree, then `gate run --full` on the same tree runs every verify step and records a full pass.
#[test]
fn gate_full_request_runs_past_a_fast_pass() {
    let repo = FixtureRepo::new("main");
    let ran = repo.scratch().join("full.out");
    let step1 = format!("echo one >> '{}'", sh_path(&ran));
    let step2 = format!("echo two >> '{}'", sh_path(&ran));
    let w = World::new(repo.config(&config_full(
        &format!("[\"{step1}\", \"{step2}\"]"),
        "",
        "fast = \"echo fast\"\nfast_paths = [\"docs/**\"]\n",
        "",
    )));
    w.repo.write("docs/a.md", "a\n");
    w.repo.git(&["add", "docs/a.md"]);
    let tree = w.repo.git(&["write-tree"]);
    let fast = gate(&w, GateRunInput::default())
        .expect("the fast gate")
        .record
        .expect("a record");
    assert_eq!(
        (fast.mode, fast.result, fast.tree.as_str()),
        (GateMode::Fast, GateResult::Pass, tree.as_str())
    );
    assert!(!ran.exists(), "the fast gate ran no verify step");

    // The same tree under --full: the fast pass is not reused; both verify steps run and a full pass is recorded.
    let mut full = GateRunInput::default();
    full.full = true;
    let out = gate(&w, full.clone()).expect("the full gate");
    let r = out.record.expect("a record");
    assert_eq!(
        (r.mode, r.result, r.tree.as_str()),
        (GateMode::Full, GateResult::Pass, tree.as_str())
    );
    assert_eq!(
        std::fs::read_to_string(&ran).unwrap(),
        "one\ntwo\n",
        "the verify steps ran"
    );
    assert_eq!(out.steps.len(), 2, "{:?}", out.steps);
    assert!(
        out.explain.iter().any(|e| e.contains("only a fast pass exists")),
        "{:?}",
        out.explain
    );
    // Now a full pass exists: a second --full reuses it, and runs nothing.
    let again = gate(&w, full).expect("the full gate again");
    assert_eq!(again.record.as_ref().map(|r| r.mode), Some(GateMode::Full));
    assert_eq!(
        std::fs::read_to_string(&ran).unwrap(),
        "one\ntwo\n",
        "nothing ran twice"
    );
}

/// Every failed run keeps its log, and the error names the step and carries the log's tail: the foreground gate
/// (a single command is step 1 of 1) and the public gate behind `FlowGate`, which caster-merge uses.
#[test]
fn gate_failed_runs_keep_a_log_and_name_the_step() {
    let w = World::with_config(&config_with("\"echo broken-one >&2; exit 3\"", ""));
    let e = err(gate(&w, GateRunInput::default()));
    assert_eq!(e.code, ErrorCode::GateFailed);
    assert!(e.message.contains("at step 1 of 1 (exit 3)"), "{}", e.message);
    assert!(e.message.contains("broken-one"), "the tail: {}", e.message);
    let log = log_of(&e.message);
    assert!(
        std::fs::read_to_string(&log).unwrap().contains("broken-one"),
        "{}",
        log.display()
    );

    let e = FlowGate
        .run(&w.ctx(), w.root(), GateMode::Full, "echo broken-two >&2; exit 5")
        .expect_err("a failed gate is an error for FlowGate");
    assert_eq!(e.code, ErrorCode::GateFailed);
    assert!(e.message.contains("at step 1 of 1 (exit 5)"), "{}", e.message);
    assert!(
        std::fs::read_to_string(log_of(&e.message))
            .unwrap()
            .contains("broken-two")
    );
    assert_eq!(w.gate_records().last().map(|r| r.result), Some(GateResult::Fail));
}

/// The log path an error names (`; log <path>`).
fn log_of(message: &str) -> std::path::PathBuf {
    let rest = message.split("; log ").nth(1).expect("the error names a log");
    let path = rest.lines().next().unwrap().trim();
    std::path::PathBuf::from(path)
}
