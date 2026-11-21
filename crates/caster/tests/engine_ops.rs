//! The engine's owner acts (brief E1b): `engine start` and `engine stop` are gated exactly like `caster up`
//! (`Effect::Owner`), and no owner act runs where `CASTER_ENGINE` is set, the marker of the engine's process and
//! of everything it runs (docs/design/engine.md §5).
//!
//! The contexts are built in-process from explicit environment facts (`caster::context_in`), so the terminals and
//! markers are the test's, never the runner's.

mod common;

use caster::registry;
use caster_contracts::ErrorCode;
use caster_op::{Capabilities, Ctx, Effect, EnvFacts, check_effect};
use caster_testkit::FixtureRepo;
use common::*;
use serde_json::json;
use std::collections::BTreeMap;

/// The world's environment plus `extra`, with terminals on stdin and stdout. Its `PATH` holds no
/// `caster-engine` (cargo puts the target dir on a test's `PATH`), so a refusal that regressed fails with "not
/// found" instead of leaving an engine running.
fn facts(w: &World, extra: &[(&str, &str)]) -> EnvFacts {
    let engine = caster::engine::engine_file();
    let mut vars: BTreeMap<String, String> = BTreeMap::new();
    for (k, v) in w.base_env() {
        let v = if k.eq_ignore_ascii_case("PATH") {
            std::env::join_paths(std::env::split_paths(&v).filter(|d| !d.join(&engine).is_file()))
                .unwrap()
                .to_string_lossy()
                .into_owned()
        } else {
            v.to_string_lossy().into_owned()
        };
        vars.insert(k, v);
    }
    for (k, v) in extra {
        vars.insert((*k).to_string(), (*v).to_string());
    }
    EnvFacts::from_vars(vars, true, true)
}

fn ctx(w: &World, extra: &[(&str, &str)]) -> Ctx {
    caster::context_in(w.root(), facts(w, extra)).unwrap()
}

fn adopted() -> World {
    let cfg = format!("schema = 1\n\n[project]\nid = \"{PROJECT}\"\n\n[gate]\nverify = \"{VERIFY}\"\n");
    let repo = FixtureRepo::new("main");
    repo.write("README.md", "# demo\n");
    repo.git(&["add", "--", "README.md"]);
    World::new(repo.commit("Add the README", &[]).config(&cfg).push())
}

#[test]
fn owner_acts_refuse_under_caster_engine() {
    let w = adopted();
    let owner_ops: Vec<_> = registry()
        .iter()
        .filter(|e| e.effect == Effect::Owner)
        .copied()
        .collect();
    let names: Vec<&str> = owner_ops.iter().map(|e| e.name).collect();
    for name in ["up", "engine.start", "engine.stop"] {
        assert!(names.contains(&name), "{name} is an owner act: {names:?}");
    }

    // The owner's terminal, otherwise clean: every owner act passes the wrapper.
    let owner = ctx(&w, &[]);
    assert!(owner.caps.owner_act);
    for e in &owner_ops {
        check_effect(&owner, e.cli, e.effect).unwrap_or_else(|err| panic!("{}: {err:?}", e.name));
    }

    // The same terminal under the engine's marker: every owner act is refused, whatever its value.
    for value in ["1", "0", ""] {
        let engine = ctx(&w, &[("CASTER_ENGINE", value)]);
        assert!(engine.env.agent_markers.iter().any(|m| m == "CASTER_ENGINE"));
        assert!(!engine.caps.owner_act);
        for e in &owner_ops {
            let err = check_effect(&engine, e.cli, e.effect).unwrap_err();
            assert_eq!(err.code, ErrorCode::OwnerOnly, "{}", e.name);
        }
    }

    // Run through the registry: `engine start`, `engine stop` and `up` are refused before their bodies, and the
    // engine starts nothing.
    let engine = ctx(&w, &[("CASTER_ENGINE", "1")]);
    for (name, input) in [
        ("engine.start", json!({})),
        ("engine.stop", json!({"wait": 0})),
        ("up", json!({})),
    ] {
        let err = registry().run_json(&engine, name, input).unwrap_err();
        assert_eq!(err.code, ErrorCode::OwnerOnly, "{name}: {}", err.message);
        assert!(err.message.contains("owner act"), "{}", err.message);
    }
    assert!(!caster_state::engine::lock_path(&w.ops()).exists());
    assert!(!caster_state::engine::start_token_path(&w.ops()).exists());

    // The desktop app's owner check refuses it too, and names the marker.
    let mut desktop = facts(&w, &[("CASTER_ENGINE", "1")]).with_ancestry(None);
    desktop.stdin_tty = false;
    desktop.stdout_tty = false;
    let caps = Capabilities::compute_desktop(&desktop, w.root(), &owner.user);
    assert!(!caps.owner_act);
    let why = caster_op::desktop_refusal(&desktop, w.root(), &owner.user).unwrap();
    assert!(why.contains("CASTER_ENGINE"), "{why}");
    let clean = facts(&w, &[]).with_ancestry(None);
    assert!(Capabilities::compute_desktop(&clean, w.root(), &owner.user).owner_act);
}

#[test]
fn engine_start_refuses_in_an_agent_shell_and_on_an_unborn_branch() {
    let w = adopted();

    // An agent's shell, a Claude Code session, an agent host among the ancestors: `engine start` is refused,
    // terminals or not.
    for extra in [[("CASTER_AGENT_SHELL", "1")], [("CLAUDECODE", "1")]] {
        let c = ctx(&w, &extra);
        let err = registry().run_json(&c, "engine.start", json!({})).unwrap_err();
        assert_eq!(err.code, ErrorCode::OwnerOnly, "{extra:?}: {}", err.message);
    }
    let mut c = caster::context_in(w.root(), facts(&w, &[]).with_ancestry(Some("claude".into()))).unwrap();
    c.caps = Capabilities::compute(&c.env, &c.cwd, &c.user);
    let err = registry().run_json(&c, "engine.start", json!({})).unwrap_err();
    assert_eq!(err.code, ErrorCode::OwnerOnly, "{}", err.message);
    // No terminal: refused as well.
    let mut piped = facts(&w, &[]);
    piped.stdin_tty = false;
    let c = caster::context_in(w.root(), piped).unwrap();
    assert_eq!(
        registry().run_json(&c, "engine.start", json!({})).unwrap_err().code,
        ErrorCode::OwnerOnly
    );
    assert!(!caster_state::engine::start_token_path(&w.ops()).exists());

    // The owner, on a repository whose integration branch has no commit yet (`git init` and an uncommitted
    // `caster.toml`): refused with `NOT_FOUND`, before any token, lock or process.
    let unborn = World::new(FixtureRepo::new("main"));
    let fresh = unborn.scratch().join("fresh");
    std::fs::create_dir_all(&fresh).unwrap();
    unborn.git_in(&fresh, &["init", "-q", "-b", "main"]);
    std::fs::write(
        fresh.join("caster.toml"),
        format!("schema = 1\n\n[project]\nid = \"{PROJECT}\"\n\n[gate]\nverify = \"{VERIFY}\"\n"),
    )
    .unwrap();
    let c = caster::context_in(&fresh, facts(&unborn, &[])).unwrap();
    assert!(c.caps.owner_act);
    assert_eq!(c.project().unwrap().main_root.file_name().unwrap(), "fresh");
    let err = registry().run_json(&c, "engine.start", json!({})).unwrap_err();
    assert_eq!(err.code, ErrorCode::NotFound, "{}", err.message);
    assert!(err.message.contains("main has no commits yet"), "{}", err.message);
    let ops = unborn.ops();
    assert!(!caster_state::engine::lock_path(&ops).exists());
    assert!(!caster_state::engine::start_token_path(&ops).exists());
    assert!(!caster_state::engine::log_path(&ops).exists(), "no engine was spawned");
}

#[test]
fn engine_start_refuses_while_another_start_is_in_progress() {
    let w = adopted();
    let ops = w.ops();
    let c = ctx(&w, &[]);
    assert!(c.caps.owner_act);
    // Another `engine start` wrote its token a moment ago and waits for its engine.
    let token = caster_state::engine::StartToken::new("ab".repeat(16), c.now());
    caster_state::engine::write_start_token(&ops, &token).unwrap();
    let err = registry().run_json(&c, "engine.start", json!({})).unwrap_err();
    assert_eq!(err.code, ErrorCode::RunActive, "{}", err.message);
    assert!(
        err.message.contains("an engine start is in progress"),
        "{}",
        err.message
    );
    let kept: caster_state::engine::StartToken =
        serde_json::from_str(&std::fs::read_to_string(caster_state::engine::start_token_path(&ops)).unwrap()).unwrap();
    assert_eq!(kept.nonce, "ab".repeat(16), "the other start's token stays");
    assert!(!caster_state::engine::log_path(&ops).exists(), "no engine was spawned");
}

/// E3: `engine start`, the owner's act, lifts a usage limit an earlier engine left in `state.json` before its
/// engine starts, so the new engine does not hold the agent steps until the old reset.
#[test]
fn engine_start_lifts_a_usage_limit_the_state_holds() {
    use caster_contracts::engine::{EngineState, EngineWord};
    use caster_state::engine as files;
    let w = adopted();
    let ops = w.ops();
    let mut state = EngineState::default();
    state.state = EngineWord::Limited;
    state.reason = "a usage limit holds the agent steps".into();
    state.limited_until = serde_json::from_value(json!("2099-01-01T00:00:00Z")).unwrap();
    // Repeated uncorroborated hits held it with no reset.
    state.limit_hits = 5;
    state.limit_stuck = true;
    assert!(state.limited_until.is_some());
    caster_io::opsfs::write_json(&files::state_path(&ops), &state).unwrap();
    // A stand-in engine on PATH that exits at once, without taking the lock: the start fails after the limit went.
    let bin = w.scratch().join("engine-bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::copy(
        caster_testkit::built_bin("fake-exec"),
        bin.join(caster::engine::engine_file()),
    )
    .unwrap();
    let path = std::env::join_paths(
        std::iter::once(bin.clone()).chain(std::env::split_paths(facts(&w, &[]).get("PATH").unwrap_or_default())),
    )
    .unwrap()
    .to_string_lossy()
    .into_owned();
    let c = ctx(&w, &[("PATH", path.as_str())]);
    assert!(c.caps.owner_act);
    let err = registry().run_json(&c, "engine.start", json!({})).unwrap_err();
    assert_ne!(err.code, ErrorCode::NotFound, "the stand-in was found: {}", err.message);
    let after = files::read_state(&ops).unwrap();
    assert_eq!(after.limited_until, None);
    assert_eq!(
        (after.limit_hits, after.limit_stuck),
        (0, false),
        "the hits count from zero again"
    );
    assert_eq!(after.state, EngineWord::Stopped);
    assert!(after.reason.is_empty(), "{}", after.reason);
    // Without a limit, nothing is written.
    assert_eq!(files::clear_limit(&ops).unwrap(), None);
}
