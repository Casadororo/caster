//! caster's own `caster.toml` (build plan §3 I2a): the repository is a caster project. Its config validates with
//! the built binary, its ID grammar names the build plan's slices, its project rule keeps agents off the
//! real-provider runs, and its git hooks are what `caster gate install` writes, with a pre-push hook that lets
//! only `main` and `foundation` go to `origin`.

mod common;

use caster_core::config::Project;
use caster_core::ids::IdGrammar;
use caster_testkit::FixtureRepo;
use common::*;
use serde_json::Value;

#[test]
fn dogfood_config_validates_with_the_built_binary() {
    let w = World::new(FixtureRepo::new("main"));
    let root = repo_root();
    let data = w.ok_in(w.scratch(), &["config", "validate", "-C", &fwd(&root)], &[]);
    assert_eq!(data["ok"], true, "{data:#}");
    assert_eq!(data["findings"], Value::Array(Vec::new()));
}

#[test]
fn dogfood_config_names_the_build_plan_slices() {
    let p = Project::load(&repo_root().join("caster.toml")).expect("caster.toml loads");
    assert_eq!(p.cfg.project.id, "caster");
    let grammar = IdGrammar::from_cfg(&p.cfg.ids).expect("the ID grammar compiles");
    for id in ["B0a", "B0b", "F1", "F9", "A3", "I1a", "I2b", "R1"] {
        assert!(grammar.parse(id).is_some(), "{id} is a slice ID of caster");
    }
    for not_id in ["b0a", "Patch", "G1-S1x", "I2ab"] {
        assert!(grammar.parse(not_id).is_none(), "{not_id} is not a slice ID");
    }
}

#[test]
fn dogfood_policy_denies_agents_the_real_provider_runs() {
    let w = World::new(FixtureRepo::new("main"));
    let root = fwd(&repo_root());
    let input = |command: &str| {
        serde_json::json!({
            "session_id": "lane-session",
            "transcript_path": format!("{}/agent/lane.jsonl", fwd(w.scratch())),
            "cwd": root,
            "hook_event_name": "PreToolUse",
            "tool_name": "Bash",
            "tool_input": {"command": command},
            "tool_use_id": "toolu_dogfood",
            "agent_id": "a3f9c2e1b07d44a51",
            "agent_type": "caster:lane"
        })
        .to_string()
    };
    for command in ["cargo xtask real", "cargo run -q -p xtask --locked -- real"] {
        let answer = w.hook("pre-tool-use", &input(command));
        let hso = &answer["hookSpecificOutput"];
        assert_eq!(hso["permissionDecision"], "deny", "{command}: {answer:#}");
        let reason = hso["permissionDecisionReason"].as_str().unwrap_or_default();
        assert!(reason.contains("R-PROJ"), "{command}: {reason}");
    }
    let allowed = w.hook("pre-tool-use", &input("cargo run -q -p xtask --locked -- genericity"));
    assert_ne!(
        allowed["hookSpecificOutput"]["permissionDecision"], "deny",
        "{allowed:#}"
    );
}

/// caster gates its own commits with the hooks `caster gate install` writes (build plan §3 I2b): the committed
/// `.caster/hooks/pre-commit` and `pre-push` are exactly that output for this `caster.toml`, and the
/// staged-content checks they chain are in `pre-commit.d/`.
#[test]
fn dogfood_hooks_are_what_gate_install_writes() {
    let w = World::new(FixtureRepo::new("main"));
    let root = repo_root();
    let (env, _) = w.envelope_in(w.scratch(), &["gate", "check", "-C", &fwd(&root)], &[]);
    let data = &env["data"];
    let mut hooks: Vec<&str> = data["hooks"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    hooks.sort_unstable();
    assert_eq!(hooks, ["pre-commit", "pre-push"], "{env:#}");
    // Whether this clone's git uses the dir is a machine fact (a fresh clone has no core.hooksPath); the files
    // themselves must match.
    let findings: Vec<&str> = data["findings"]
        .as_array()
        .map(|a| a.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let stale: Vec<&str> = findings
        .into_iter()
        .filter(|f| f.starts_with("pre-commit") || f.starts_with("pre-push"))
        .collect();
    assert!(stale.is_empty(), "{stale:?}");
    let checks = std::fs::read_to_string(root.join(".caster/hooks/pre-commit.d/staged-content")).unwrap();
    assert!(checks.starts_with("#!/bin/sh\n") && !checks.contains('\r'));
}

/// The committed hooks keep their executable mode in the index: a checkout with `core.fileMode=false` takes the
/// mode from there, and the generated hook skips (with a warning) a chained file that is not executable, which
/// would turn the staged-content checks off. A file not yet tracked is skipped here.
#[test]
fn dogfood_hooks_are_executable_in_the_index() {
    let w = World::new(FixtureRepo::new("main"));
    let root = repo_root();
    let files = [
        ".caster/hooks/pre-commit",
        ".caster/hooks/pre-push",
        ".caster/hooks/pre-commit.d/staged-content",
    ];
    let mut args = vec!["ls-files", "--stage", "--"];
    args.extend(files);
    let listed = w.git_in(&root, &args);
    for line in listed.lines() {
        let (meta, path) = line.split_once('\t').unwrap_or((line, ""));
        assert!(
            meta.starts_with("100755 "),
            "{path} is not executable in the index: {line}"
        );
    }
}

/// caster pushes its own work through the pre-push hook that `caster gate install` writes from this
/// `caster.toml` (architecture §8.3): to `origin` only, only `main` and `foundation` (the integration branch until
/// the owner creates `main`), never a delete and always a fast-forward. The committed hook runs here, through
/// git, in a fixture repository whose `core.hooksPath` holds a copy of it.
#[test]
fn dogfood_pre_push_allows_main_and_foundation_to_origin_only() {
    let p = Project::load(&repo_root().join("caster.toml")).expect("caster.toml loads");
    assert_eq!(p.cfg.git.remote, "origin");
    assert_eq!(p.cfg.git.push_refs, ["main", "foundation"]);
    assert_eq!(p.cfg.git.integration_branch, "foundation");

    let w = World::new(FixtureRepo::new("main"));
    let hook = std::fs::read_to_string(repo_root().join(".caster/hooks/pre-push")).unwrap();
    w.repo.write(".caster/hooks/pre-push", &hook);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let path = w.root().join(".caster/hooks/pre-push");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    w.git_in(w.root(), &["config", "core.hooksPath", ".caster/hooks"]);
    let other = w.scratch().join("other.git");
    w.git_in(w.scratch(), &["init", "-q", "--bare", "other.git"]);
    w.git_in(w.root(), &["remote", "add", "other", &fwd(&other)]);
    w.git_in(w.root(), &["commit", "-q", "--allow-empty", "-m", "Second commit"]);

    let push = |args: &[&str]| {
        let mut cmd = w.repo.git_command();
        cmd.current_dir(w.root()).arg("push").args(args);
        let out = cmd.output().expect("git push runs");
        (out.status.success(), String::from_utf8_lossy(&out.stderr).into_owned())
    };
    let remote_ref = |name: &str| {
        let mut cmd = w.repo.git_command();
        cmd.current_dir(w.root())
            .args(["ls-remote", "origin", &format!("refs/heads/{name}")]);
        String::from_utf8_lossy(&cmd.output().expect("git ls-remote runs").stdout)
            .trim()
            .to_string()
    };
    let head = w.git_in(w.root(), &["rev-parse", "HEAD"]);

    for branch in ["main", "foundation"] {
        let (ok, err) = push(&["origin", &format!("HEAD:refs/heads/{branch}")]);
        assert!(ok, "{branch} is pushed: {err}");
        assert!(remote_ref(branch).starts_with(&head), "{branch} reached origin");
    }

    let refused = [
        (
            vec!["origin", "HEAD:refs/heads/feature"],
            "feature is not in git.push_refs",
        ),
        (vec!["other", "HEAD:refs/heads/main"], "the only push target is origin"),
        (vec!["origin", ":refs/heads/foundation"], "deleting foundation"),
        (
            vec!["--force", "origin", "HEAD~1:refs/heads/main"],
            "main is not a fast-forward",
        ),
        (vec!["origin", "HEAD:refs/tags/v0"], "refs/tags/v0 is not a branch"),
    ];
    for (args, why) in refused {
        let (ok, err) = push(&args);
        assert!(!ok, "git push {args:?} went through");
        assert!(err.contains(&format!("caster: push refused: {why}")), "{args:?}: {err}");
    }
    assert!(remote_ref("main").starts_with(&head), "main on origin is unchanged");
    assert!(
        remote_ref("foundation").starts_with(&head),
        "foundation on origin is unchanged"
    );
    assert_eq!(remote_ref("feature"), "", "no feature branch on origin");
}
