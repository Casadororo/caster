//! `caster adopt commit` (E5a, docs/design/engine.md §10): the adoption's one commit on the integration branch,
//! through the gate, over a fixture repository adopted with the generic preset's passing bootstrap gate.

mod common;

use caster_adopt::AdoptCommitOp;
use caster_contracts::ErrorCode;
use caster_contracts::adopt::AdoptCommitOutput;
use caster_contracts::input::{AdoptCommitInput, PresetArg};
use caster_op::{Ctx, EnvFacts, Op};
use common::World;
use std::collections::BTreeMap;

fn commit(ctx: &Ctx) -> Result<AdoptCommitOutput, caster_contracts::CasterError> {
    AdoptCommitOp::run(ctx, AdoptCommitInput::default()).map(|o| o.0)
}

/// The gate log of the fixture repository.
fn gate_log(w: &World) -> String {
    let common = w
        .git(&["rev-parse", "--path-format=absolute", "--git-common-dir"])
        .unwrap();
    std::fs::read_to_string(std::path::Path::new(&common).join("caster").join("gate.log")).unwrap_or_default()
}

#[test]
fn adopt_commit_commits_the_init_files_through_the_gate() {
    let w = World::new();
    let init = w.init(PresetArg::Generic);
    assert!(init.bootstrap);
    let before = w.git(&["rev-parse", "HEAD"]).unwrap();
    w.write("notes.txt", "the owner's own file, not init's\n");

    // The plan: the paths and the subject; nothing staged or committed.
    let mut plan_ctx = w.ctx();
    plan_ctx.opts.plan = true;
    let plan = commit(&plan_ctx).unwrap();
    assert!(!plan.committed && plan.sha.is_empty());
    assert_eq!(plan.branch, "main");
    assert_eq!(plan.subject, "Adopt caster (generic preset)");
    for p in [
        "caster.toml",
        "AGENTS.md",
        "CLAUDE.md",
        ".gitignore",
        ".caster/hooks/pre-commit",
    ] {
        assert!(plan.paths.iter().any(|x| x == p), "{p} in {:?}", plan.paths);
    }
    assert!(!plan.paths.iter().any(|p| p == "notes.txt"), "init's files only");
    assert!(!plan.paths.iter().any(|p| p.starts_with(".git/")));
    assert_eq!(w.git(&["diff", "--cached", "--name-only"]).unwrap(), "");
    assert_eq!(w.git(&["rev-parse", "HEAD"]).unwrap(), before);

    let out = commit(&w.ctx()).unwrap();
    assert!(out.committed);
    assert_eq!(out.paths, plan.paths);
    assert_eq!(out.sha, w.git(&["rev-parse", "HEAD"]).unwrap());
    assert_eq!(
        w.git(&["log", "-1", "--format=%s"]).unwrap(),
        "Adopt caster (generic preset)"
    );
    assert_eq!(
        w.git(&["rev-parse", "HEAD~1"]).unwrap(),
        before,
        "one commit on the integration branch"
    );
    let mut committed: Vec<String> = w
        .git(&["show", "--name-only", "--format=", "HEAD"])
        .unwrap()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(str::to_string)
        .collect();
    committed.sort();
    assert_eq!(committed, out.paths);
    // The hooks are committed executable, on Windows too.
    let mode = w.git(&["ls-files", "-s", "--", ".caster/hooks/pre-commit"]).unwrap();
    assert!(mode.starts_with("100755 "), "{mode}");
    // The pre-commit gate ran: the bootstrap's pass for the committed tree, unless the worktree had another file.
    let tree = w.git(&["rev-parse", "HEAD^{tree}"]).unwrap();
    let log = gate_log(&w);
    assert!(
        log.is_empty() || log.lines().any(|l| l.starts_with(&format!("pass {tree} "))),
        "{log}"
    );
    assert_eq!(
        w.git(&["status", "--porcelain"]).unwrap(),
        "?? notes.txt",
        "the owner's file is left alone"
    );

    // Again: nothing to commit, and no error.
    let again = commit(&w.ctx()).unwrap();
    assert!(!again.committed && again.paths.is_empty() && again.sha.is_empty());
    assert_eq!(w.git(&["rev-parse", "HEAD"]).unwrap(), out.sha);

    // With nothing but init's files in the work tree, the gate log records the commit's tree as passed.
    let w = World::new();
    w.init(PresetArg::Generic);
    let out = commit(&w.ctx()).unwrap();
    assert!(out.committed);
    let tree = w.git(&["rev-parse", "HEAD^{tree}"]).unwrap();
    let log = gate_log(&w);
    assert!(
        log.lines().any(|l| l.starts_with(&format!("pass {tree} full "))),
        "the gate passed for the commit's tree: {log}"
    );
    assert_eq!(w.git(&["status", "--porcelain"]).unwrap(), "");
}

#[test]
fn adopt_commit_refuses_other_staged_changes_and_another_branch() {
    let w = World::new();
    w.init(PresetArg::Generic);
    let before = w.git(&["rev-parse", "HEAD"]).unwrap();

    // Another staged path: DIRTY_TREE, and nothing of init's is staged or committed.
    w.write("other.txt", "staged by the owner\n");
    w.git(&["add", "--", "other.txt"]).unwrap();
    let e = commit(&w.ctx()).unwrap_err();
    assert_eq!(e.code, ErrorCode::DirtyTree, "{e:?}");
    assert!(e.message.contains("other.txt"), "{}", e.message);
    assert_eq!(w.git(&["diff", "--cached", "--name-only"]).unwrap(), "other.txt");
    assert_eq!(w.git(&["rev-parse", "HEAD"]).unwrap(), before);
    w.git(&["rm", "--cached", "-q", "--", "other.txt"]).unwrap();
    std::fs::remove_file(w.root().join("other.txt")).unwrap();

    // HEAD on another branch: GIT_FAILED, naming the switch back.
    w.git(&["switch", "-q", "-c", "elsewhere"]).unwrap();
    let e = commit(&w.ctx()).unwrap_err();
    assert_eq!(e.code, ErrorCode::GitFailed, "{e:?}");
    assert!(
        e.message.contains("elsewhere") && e.message.contains("main"),
        "{}",
        e.message
    );
    let run = e.remediation.as_ref().and_then(|r| r.command.clone());
    assert_eq!(run.as_deref(), Some("git switch main"));
    assert_eq!(w.git(&["rev-parse", "HEAD"]).unwrap(), before);

    // An unborn integration branch counts: the adoption is its first commit.
    w.git(&["switch", "-q", "main"]).unwrap();
    w.git(&["update-ref", "-d", "refs/heads/main"]).unwrap();
    w.git(&["rm", "-r", "--cached", "-q", "--ignore-unmatch", "."]).unwrap();
    let out = commit(&w.ctx()).unwrap();
    assert!(out.committed);
    assert_eq!(
        w.git(&["rev-list", "--count", "HEAD"]).unwrap(),
        "1",
        "the branch's first commit"
    );
    assert_eq!(
        w.git(&["log", "-1", "--format=%s"]).unwrap(),
        "Adopt caster (generic preset)"
    );
}

#[test]
fn adopt_commit_is_refused_in_an_agent_environment() {
    let w = World::new();
    w.init(PresetArg::Generic);
    let before = w.git(&["rev-parse", "HEAD"]).unwrap();
    for extra in [
        &[("CASTER_ROLE", "lane")][..],
        &[
            ("CASTER_ENGINE_STEP", "20261121-0004-build-G1-S1"),
            ("CASTER_ROLE", "builder"),
        ][..],
        &[("CASTER_STEP_TOKEN", "nonce")][..],
    ] {
        let mut ctx = w.ctx();
        let mut vars: BTreeMap<String, String> = ctx.env.vars.clone().into_iter().collect();
        for (k, v) in extra {
            vars.insert((*k).to_string(), (*v).to_string());
        }
        ctx.env = EnvFacts::from_vars(vars, false, false);
        let e = commit(&ctx).unwrap_err();
        assert_eq!(e.code, ErrorCode::PolicyDenied, "{extra:?}: {e:?}");
    }
    assert_eq!(w.git(&["rev-parse", "HEAD"]).unwrap(), before);
    assert_eq!(w.git(&["diff", "--cached", "--name-only"]).unwrap(), "");
}
