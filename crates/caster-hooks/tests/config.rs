//! The config the hooks enforce (architecture §4.3, R-CFG-01): always the trusted copy of the main root, never a
//! lane's edited one; a known project with a missing or invalid config runs the universal rules instead of
//! allowing everything; anything else is a no-op.

mod common;

use caster_contracts::config::UserConfig;
use caster_contracts::hook::{HookEvent, HookInput, HookOutput, PermissionDecision};
use caster_core::config::Project;
use caster_hooks::{HooksPolicy, policy_spec, universal_spec};
use caster_op::{ConfigSource, PolicySource, ProjectHandle};
use caster_policy::Actor;
use common::*;
use serde_json::json;
use std::time::{Duration, Instant};

/// A lane's edit of its own copy of `caster.toml`: no project rule, no protected path, no context guard.
const EDITED: &str = "schema = 1\n\n[project]\nid = \"fixture\"\n\n[gate]\nverify = \"true\"\n\n[guard]\n\
                      protected_paths = []\n\n[orchestrator]\ncontext_guard = \"off\"\n";

#[test]
fn hook_uses_trusted_config() {
    let w = World::new();
    std::fs::write(w.lane.join("caster.toml"), EDITED).unwrap();
    let lane = w.lane_agent();

    // The context the `caster` lib builds for a hook in the lane reads the main root's config.
    assert_denied(&w.bash(&lane, "./scripts/load-test --full"), "R-PROJ-1");
    assert_denied(
        &w.pre(
            &lane,
            "Write",
            json!({"file_path": w.at_lane("caster.toml"), "content": "x"}),
        ),
        "R-LANE-04",
    );
    assert_denied(&w.bash(&w.orchestrator(), "git diff"), "R-CTX-01");

    // A context built from the worktree's own copy is not trusted either: the main root's config is read again.
    let p = Project::load(&w.lane.join("caster.toml")).unwrap();
    assert!(p.cfg.policy.deny_bash.is_empty(), "the lane's copy has no project rule");
    let mut ctx = w.ctx_at(&w.lane, &[]);
    ctx.project = Some(ProjectHandle::new(
        p.cfg,
        ConfigSource::Worktree,
        p.root,
        p.main_root,
        w.ops.clone(),
    ));
    let out = w.run_with(
        HookEvent::PreToolUse,
        &ctx,
        lane.input(
            HookEvent::PreToolUse,
            json!({"tool_name": "Bash", "tool_input": {"command": "./scripts/load-test"}}),
        ),
    );
    assert_denied(&out, "R-PROJ-1");
    assert!(out.system_message.is_none(), "{out:?}");
    let spec = policy_spec(&ctx, Actor::Merger, None);
    assert_eq!(
        spec.deny_bash.len(),
        1,
        "the merger's spec has the main root's project rule"
    );
    assert!(spec.protected_paths.iter().any(|p| p == "caster.toml"));
    assert_eq!(spec.test_commands, vec![VERIFY.to_string()]);
    assert_eq!(HooksPolicy.spec(&ctx, Actor::Merger, None), spec);
    assert_eq!(spec.actor, Actor::Merger);
    assert!(spec.roots.ops.is_some());
}

/// The universal-rules message of a degraded call.
fn degraded(out: &HookOutput, code: &str) {
    assert_eq!(
        out.system_message.as_deref(),
        Some(format!("caster config invalid: {code}; universal rules only").as_str()),
        "{out:?}"
    );
}

#[test]
fn invalid_config_runs_universal_rules() {
    let w = World::new();
    std::fs::write(w.root().join("caster.toml"), "schema = 1\n[project\nid = ").unwrap();
    let lane = w.lane_agent();
    let orch = w.orchestrator();

    // Every universal rule still denies, and says the config is invalid.
    let cases: Vec<(HookOutput, &str)> = vec![
        (w.bash(&orch, "git push origin main"), "R-GIT-01"),
        (w.bash(&w.interactive(), "git push"), "R-GIT-01"),
        (w.bash(&lane, "git commit --no-verify -m x"), "R-GIT-02"),
        (w.bash(&lane, "cat ~/.ssh/id_ed25519"), "R-PATH-01"),
        (w.bash(&lane, "caster go"), "R-OWN-01"),
        (w.bash(&lane, "claude -p hello"), "R-CLAUDE-01"),
        (
            w.pre(
                &lane,
                "Write",
                json!({"file_path": w.at_lane("caster.toml"), "content": "x"}),
            ),
            "R-LANE-04",
        ),
        (
            w.pre(
                &lane,
                "Edit",
                json!({"file_path": w.at_lane("AGENTS.md"), "old_string": "a", "new_string": "b"}),
            ),
            "R-LANE-04",
        ),
    ];
    for (out, rule) in &cases {
        assert_denied(out, rule);
        degraded(out, "CONFIG_INVALID");
    }
    // Nothing is allowed wholesale, and nothing the broken config would add is known: an ordinary command makes
    // no decision but still carries the message; the project rule of the old config is gone.
    let out = w.bash(&lane, "./scripts/load-test --full");
    assert_eq!(decision(&out), None);
    degraded(&out, "CONFIG_INVALID");
    // The other handlers say it too.
    let out = w.run(HookEvent::SessionStart, &w.interactive(), json!({"source": "startup"}));
    degraded(&out, "CONFIG_INVALID");

    // A known project whose config is missing (the marker dir under the git common dir) degrades the same way.
    std::fs::remove_file(w.root().join("caster.toml")).unwrap();
    std::fs::remove_file(w.lane.join("caster.toml")).unwrap();
    std::fs::create_dir_all(w.root().join(".git").join("caster")).unwrap();
    let out = w.bash(&lane, "git push");
    assert_denied(&out, "R-GIT-01");
    assert!(
        out.system_message
            .as_deref()
            .unwrap_or("")
            .starts_with("caster config invalid: CONFIG_"),
        "{out:?}"
    );

    // The degraded spec: built-in defaults.
    let s = universal_spec(w.root(), Actor::Lane, Some(&w.lane));
    assert_eq!((s.remote.as_str(), s.integration.as_str()), ("origin", "main"));
    assert!(s.protected_paths.iter().any(|p| p == "caster.toml"));
    assert!(s.deny_bash.is_empty() && s.test_commands.is_empty());
    let ctx = w.ctx_at(&w.lane, &[]);
    assert_eq!(
        ctx.project.as_ref().map(|p| &p.config_source),
        Some(&ConfigSource::Defaults)
    );
    let p = policy_spec(&ctx, Actor::Lane, Some(&w.lane));
    assert_eq!(p.remote, "origin");
    assert!(p.deny_bash.is_empty());
}

/// A lane's Write of `rel` in its own worktree.
fn lane_write(w: &World, rel: &str) -> HookOutput {
    w.pre(
        &w.lane_agent(),
        "Write",
        json!({"file_path": w.at_lane(rel), "content": "x"}),
    )
}

/// The paths a lane may not write once a project has specialists and instruments (docs/design/specialists.md §3.1).
const SPECIALIST_LOCKED: [&str; 3] = [
    "specialists/alpha/canon/charter.md",
    "specialists/alpha/proof/exam.toml",
    "tools/proof/judge.py",
];

/// A trusted config the caster cannot read leaves the universal rules, whose built-in protected paths still cover
/// every specialist's canon and proof and the instruments' usual home: here a schema-1 file that sets a specialist,
/// which this caster refuses rather than read without the protection schema 2 brings.
#[test]
fn degraded_mode_keeps_specialist_dirs_protected() {
    let w = World::new();
    let text = config("[guard]\nprotected_paths = []\n\n[specialists.alpha]\nowns = [\"src/alpha/**\"]\n");
    std::fs::write(w.root().join("caster.toml"), text).unwrap();
    for rel in SPECIALIST_LOCKED {
        let out = lane_write(&w, rel);
        assert_denied(&out, "R-LANE-04");
        degraded(&out, "CONFIG_INVALID");
    }
    let s = universal_spec(w.root(), Actor::Lane, Some(&w.lane));
    for glob in ["specialists/*/canon/**", "specialists/*/proof/**", "tools/proof/**"] {
        assert!(
            s.protected_paths.iter().any(|p| p == glob),
            "{glob} in {:?}",
            s.protected_paths
        );
    }
    // A specialist's playbook is ordinary work.
    let out = lane_write(&w, "specialists/alpha/playbook/lessons.md");
    assert_ne!(decision(&out), Some(PermissionDecision::Deny), "{out:?}");
}

/// The trusted schema-2 config's specialists and instruments are protected even though the owner emptied
/// `guard.protected_paths`: the hooks read the appended globs, not the list alone.
#[test]
fn hooks_protect_specialist_dirs_when_the_guard_list_is_empty() {
    let text = config(
        "[guard]\nprotected_paths = []\n\n[proof]\ninstrument_paths = [\"bench/judges/**\"]\n\n\
         [specialists.head]\nslices = [\"H*\"]\ncharter = \"H0\"\n\n\
         [specialists.alpha]\nslices = [\"AL*\"]\ncharter = \"AL0\"\nowns = [\"src/alpha/**\"]\n",
    )
    .replacen("schema = 1", "schema = 2", 1);
    let w = World::with_config(&text);
    for rel in [
        "specialists/alpha/canon/charter.md",
        "specialists/alpha/proof/exam.toml",
        "bench/judges/score.py",
    ] {
        let out = lane_write(&w, rel);
        assert_denied(&out, "R-LANE-04");
        assert!(out.system_message.is_none(), "not degraded: {out:?}");
    }
    let lane = w.lane_agent();
    for cmd in ["rm -r specialists/alpha", "rm -r bench"] {
        let out = w.bash(&lane, cmd);
        assert_eq!(decision(&out), Some(PermissionDecision::Deny), "{cmd}: {out:?}");
    }
    // The rest of a specialist's directory is ordinary work, a recursive removal included.
    let out = lane_write(&w, "specialists/alpha/research/dossier.md");
    assert_ne!(decision(&out), Some(PermissionDecision::Deny), "{out:?}");
    let out = w.bash(&lane, "rm -r specialists/alpha/playbook");
    assert_ne!(decision(&out), Some(PermissionDecision::Deny), "{out:?}");
}

#[test]
fn hook_outside_a_known_project_is_a_no_op() {
    let dir = tempfile::tempdir().unwrap();
    let mut ctx = caster_op::fakes::ctx(dir.path());
    ctx.user = UserConfig::default();
    let reg = registry();
    let card = |_: &caster_op::Ctx| -> Result<caster_contracts::state::StatusCard, caster_contracts::CasterError> {
        panic!("never called outside a project")
    };
    let cost = |_: &std::path::Path| -> Result<caster_contracts::measure::AgentCost, caster_contracts::CasterError> {
        panic!("never called outside a project")
    };
    let deps = caster_hooks::HookDeps::new(&ctx, &reg, &card, &cost);
    let input: HookInput = serde_json::from_value(json!({
        "session_id": "s", "tool_name": "Bash", "tool_input": {"command": "git push --force"},
        "prompt": "go", "agent_id": "a1", "last_assistant_message": "x"
    }))
    .unwrap();
    // The 5 ms budget of architecture §10.4, in process: the 95th percentile of 50 calls per event, so one
    // scheduler stall on a loaded machine does not fail it. The spawned-binary budget is asserted in I2b.
    for event in HookEvent::ALL {
        let mut took: Vec<Duration> = (0..50)
            .map(|_| {
                let start = Instant::now();
                let out = caster_hooks::handle(*event, input.clone(), &deps);
                let t = start.elapsed();
                assert_eq!(out, HookOutput::default(), "{event:?}");
                t
            })
            .collect();
        took.sort();
        let p95 = took[47];
        assert!(p95 < Duration::from_millis(5), "{event:?}: p95 {p95:?}");
    }
    assert_eq!(decision(&HookOutput::default()), None::<PermissionDecision>);
}
