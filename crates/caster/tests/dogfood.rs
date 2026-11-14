//! caster's own `caster.toml` (build plan §3 I2a): the repository is a caster project. Its config validates with
//! the built binary, its ID grammar names the build plan's slices, and its project rule keeps agents off the
//! real-provider runs.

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
