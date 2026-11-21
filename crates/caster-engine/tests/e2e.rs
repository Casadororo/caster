//! The `entry:` acceptances of briefs E1b and E1c, end to end: `caster engine start` launches the detached
//! `caster-engine` (this package's binary, built with the `fake-agents` feature its tests enable).
//!
//! - E1b: the engine runs a briefed slice through scripted fake agents (the build, then the review), merges it
//!   mechanically and pushes it to the fixture's local bare origin, whose privacy the setup attested; `caster
//!   engine status` reads it back through the built `caster` binary.
//! - E1c: the engine runs its agent steps as `claude -p` sessions through `ClaudeAgents`, whose `claude` is the
//!   `fake-exec` binary (the user config's `[claude] cli`) playing a queue of runs: it briefs a planned slice,
//!   builds it, reviews it, merges it and pushes it.
//!
//! `engine start` is an owner act: the built binary refuses it here (no terminal, and an agent may be the
//! ancestor), which the test asserts; the start itself then runs in-process through `caster::registry()` with
//! the owner's capabilities, as `caster up` tests do. Every wait has a deadline, and a guard stops (or kills)
//! the engine whatever happens, so the test never hangs the gate nor leaves a process behind.

mod common;

use caster_contracts::engine::{EngineStartOutput, EngineStatus, EngineWord, StepKind, StepState};
use caster_engine::scripted::FAKE_AGENTS_VAR;
use caster_op::Capabilities;
use caster_state::engine as files;
use common::*;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const SLICE: &str = "G1-S1";
const FILE: &str = "src/greeting.txt";

/// Stops the engine when the test ends, passed or not: the owner's stop request, then a kill after 30 s.
struct StopGuard {
    ops: PathBuf,
    pid: u32,
}

impl Drop for StopGuard {
    fn drop(&mut self) {
        let _ = files::request_stop(&self.ops, chrono::Utc::now());
        let deadline = Instant::now() + Duration::from_secs(30);
        while files::lock_path(&self.ops).exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(100));
        }
        if caster_engine::process_started(self.pid).is_some() && files::lock_path(&self.ops).exists() {
            let pid = self.pid.to_string();
            let _ = if cfg!(windows) {
                Command::new("taskkill").args(["/F", "/T", "/PID", &pid]).output()
            } else {
                Command::new("kill").args(["-9", &pid]).output()
            };
        }
    }
}

/// `caster <args> --json` through the built binary, in the project's environment; the envelope.
fn caster(project: &Project, vars: &[(String, String)], args: &[&str]) -> (Option<i32>, Value) {
    let out = Command::new(caster_testkit::built_bin("caster"))
        .args(args)
        .arg("--json")
        .current_dir(project.root())
        .env_clear()
        .envs(vars.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .stdin(Stdio::null())
        .output()
        .expect("caster runs");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let env: Value = serde_json::from_str(stdout.trim())
        .unwrap_or_else(|e| panic!("{e}: {stdout}\n{}", String::from_utf8_lossy(&out.stderr)));
    (out.status.code(), env)
}

fn log_tail(ops: &Path) -> String {
    let text = std::fs::read_to_string(files::log_path(ops)).unwrap_or_default();
    let lines: Vec<&str> = text.lines().collect();
    lines[lines.len().saturating_sub(30)..].join("\n")
}

#[test]
fn engine_start_launches_a_lane_merges_and_pushes_end_to_end() {
    let project = Project::new();
    project.briefed(SLICE, "Add the greeting", FILE);
    project.push();
    let ops = project.ops();

    // The engine binary on the world's PATH, as a copy: a leftover process never locks the build's output.
    let bin = project.repo.scratch().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::copy(
        env!("CARGO_BIN_EXE_caster-engine"),
        bin.join(caster::engine::engine_file()),
    )
    .unwrap();
    let agents = project.repo.scratch().join("agents.json");
    std::fs::write(
        &agents,
        serde_json::to_string_pretty(&build_and_review(SLICE, FILE)).unwrap(),
    )
    .unwrap();
    let path = std::env::join_paths(
        std::iter::once(bin.clone()).chain(std::env::split_paths(project.vars().get("PATH").unwrap())),
    )
    .unwrap()
    .to_string_lossy()
    .into_owned();
    let agents_text = fwd(&agents);
    let extra = [("PATH", path.as_str()), (FAKE_AGENTS_VAR, agents_text.as_str())];
    let mut vars: Vec<(String, String)> = project.vars().iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    vars.retain(|(k, _)| !k.eq_ignore_ascii_case("PATH"));
    vars.push(("PATH".into(), path.clone()));

    // Through the binary, `engine start` is refused: it is an owner act and nothing here is the owner's terminal.
    let (code, env) = caster(&project, &vars, &["engine", "start"]);
    assert_eq!(env["ok"], false, "{env:#}");
    assert_eq!(env["error"]["code"], "OWNER_ONLY", "{env:#}");
    assert_ne!(code, Some(0));
    assert!(!files::lock_path(&ops).exists());

    // The owner's start, in-process.
    let mut ctx = caster::context_in(project.root(), project.env_with(&extra)).unwrap();
    ctx.caps = Capabilities::all();
    let reg = caster::registry();
    let started: EngineStartOutput = serde_json::from_value(
        reg.run_json(&ctx, "engine.start", json!({}))
            .unwrap_or_else(|e| panic!("engine start: {e:?}\n{}", log_tail(&ops)))
            .json,
    )
    .unwrap();
    let _guard = StopGuard {
        ops: ops.clone(),
        pid: started.pid,
    };
    assert!(started.pid > 0 && started.pid != std::process::id());
    assert_eq!(started.project, PROJECT);
    assert_eq!(files::read_lock(&ops).unwrap().pid, started.pid);

    // A second start while it runs is refused.
    let again = reg.run_json(&ctx, "engine.start", json!({})).unwrap_err();
    assert_eq!(again.code, caster_contracts::ErrorCode::RunActive, "{}", again.message);

    // The slice is launched, built, reviewed, merged and pushed: the origin's main holds the greeting.
    let origin = fwd(project.repo.origin());
    let deadline = Instant::now() + Duration::from_secs(180);
    loop {
        let head = project.git(&["rev-parse", "HEAD"]);
        let pushed = project
            .repo
            .git(&["--git-dir", &origin, "rev-parse", "refs/heads/main"])
            .trim()
            .to_string();
        let done = files::read_steps(&ops)
            .iter()
            .any(|s| s.kind == StepKind::Push && s.state == StepState::Done);
        if done && pushed == head && project.root().join(FILE).is_file() {
            break;
        }
        assert!(
            files::live_lock(&ops, &project.env_with(&[])).is_some(),
            "the engine ended early:\n{}",
            log_tail(&ops)
        );
        assert!(
            Instant::now() < deadline,
            "no push in 180 s: {:#?}\n{}",
            files::read_steps(&ops)
                .iter()
                .map(|s| (s.kind, s.state, s.error.clone()))
                .collect::<Vec<_>>(),
            log_tail(&ops)
        );
        std::thread::sleep(Duration::from_millis(250));
    }
    let lane = caster_engine::mech::lane_dir(project.ctx().project().unwrap(), SLICE);
    assert!(!lane.exists(), "the lane's worktree is removed after the merge");
    assert_eq!(
        project.repo.git(&["show", &format!("refs/heads/main:{FILE}")]).trim(),
        "hello"
    );

    // `caster engine status`, through the binary: the engine runs, and every step is done.
    let (code, env) = caster(&project, &vars, &["engine", "status"]);
    assert_eq!((code, &env["ok"]), (Some(0), &json!(true)), "{env:#}");
    let status: EngineStatus = serde_json::from_value(env["data"].clone()).unwrap();
    assert!(status.live, "{status:#?}");
    assert_eq!(status.pid, Some(started.pid));
    assert_eq!(status.state, EngineWord::Running, "{status:#?}");
    let mut kinds: Vec<(StepKind, StepState)> = status.steps.iter().map(|s| (s.kind, s.state)).collect();
    kinds.reverse();
    assert_eq!(
        kinds,
        [
            (StepKind::Worktree, StepState::Done),
            (StepKind::Build, StepState::Done),
            (StepKind::Review, StepState::Done),
            (StepKind::Merge, StepState::Done),
            (StepKind::Cleanup, StepState::Done),
            (StepKind::Push, StepState::Done),
        ],
        "{status:#?}"
    );

    // The owner's stop: the engine ends and releases its lock.
    let stopped = reg.run_json(&ctx, "engine.stop", json!({"wait": 60})).unwrap().json;
    assert_eq!(
        (stopped["was_running"].clone(), stopped["stopped"].clone()),
        (json!(true), json!(true))
    );
    assert!(!files::lock_path(&ops).exists());
    let (_, env) = caster(&project, &vars, &["engine", "status"]);
    assert_eq!(env["data"]["state"], "stopped", "{env:#}");
    assert_eq!(env["data"]["live"], false);
    let kinds = project.kinds();
    for k in [
        "engine.started",
        "lane.started",
        "lane.reported",
        "review.recorded",
        "merged",
        "pushed",
        "engine.stopped",
    ] {
        assert!(kinds.iter().any(|x| x == k), "{k} in {kinds:?}");
    }
}

/// A run of the fake `claude`: its stream lines, written as `<name>.jsonl` in the queue, and its settings.
fn queue_run(queue: &Path, name: &str, lines: &[Value], env: &[(&str, String)]) {
    let text: Vec<String> = lines.iter().map(Value::to_string).collect();
    std::fs::write(queue.join(format!("{name}.jsonl")), text.join("\n") + "\n").unwrap();
    let env: Vec<String> = env.iter().map(|(k, v)| format!("{k}={v}")).collect();
    std::fs::write(queue.join(format!("{name}.env")), env.join("\n")).unwrap();
}

/// A run that ends with `text` as its final message and `structured` as its structured output.
fn fake_run(text: &str, structured: Option<Value>) -> Vec<Value> {
    let mut result = json!({
        "type": "result", "subtype": "success", "is_error": false, "session_id": "{session}", "num_turns": 2,
        "result": text, "total_cost_usd": 0.1, "usage": {"input_tokens": 100, "output_tokens": 20}
    });
    if let Some(s) = structured {
        result["structured_output"] = s;
    }
    vec![
        json!({"type": "system", "subtype": "init", "session_id": "{session}", "cwd": "{cwd}"}),
        json!({"type": "assistant", "message": {"content": [{"type": "text", "text": "Working."}]}}),
        result,
    ]
}

#[test]
fn engine_start_briefs_builds_reviews_merges_and_pushes_through_claude_p() {
    let project = Project::new();
    project.plan_slice(SLICE, "Add the greeting");
    project.push();
    let ops = project.ops();

    // The fake `claude` is the user config's `[claude] cli`: no real `claude` can start.
    let fake = fwd(&caster_testkit::built_bin("fake-exec"));
    let user = std::fs::read_to_string(&project.user_file).unwrap();
    assert!(user.contains("cli = 'caster-test-no-claude'"), "{user}");
    std::fs::write(
        &project.user_file,
        user.replace("cli = 'caster-test-no-claude'", &format!("cli = '{fake}'")),
    )
    .unwrap();
    let queue = project.repo.scratch().join("queue");
    std::fs::create_dir_all(&queue).unwrap();
    queue_run(
        &queue,
        "01-brief",
        &fake_run(
            "The brief is written.",
            Some(json!({"brief": brief(SLICE, "Add the greeting", FILE)})),
        ),
        &[],
    );
    let report = "Slice: G1-S1\nCommit: {head}\nAccepted: yes\nChanged: src/greeting.txt (+1 -0)\n\
                  Numbers: 1 check\nDeviations: none\nOpen: none\nGate: passed full 0m01s";
    queue_run(
        &queue,
        "02-build",
        &fake_run(report, None),
        &[
            ("FAKE_EXEC_COMMIT", FILE.to_string()),
            ("FAKE_EXEC_COMMIT_MESSAGE", format!("{SLICE}: add the greeting")),
        ],
    );
    let review: Value = serde_json::from_str(&clean_review().to_string().replace("{id}", SLICE)).unwrap();
    queue_run(&queue, "03-review", &fake_run("Reviewed.", Some(review)), &[]);

    // The engine binary on the world's PATH, as a copy: a leftover process never locks the build's output.
    let bin = project.repo.scratch().join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::copy(
        env!("CARGO_BIN_EXE_caster-engine"),
        bin.join(caster::engine::engine_file()),
    )
    .unwrap();
    let path = std::env::join_paths(
        std::iter::once(bin.clone()).chain(std::env::split_paths(project.vars().get("PATH").unwrap())),
    )
    .unwrap()
    .to_string_lossy()
    .into_owned();
    let queue_text = fwd(&queue);
    let extra = [("PATH", path.as_str()), ("FAKE_EXEC_QUEUE", queue_text.as_str())];

    // The owner's start, in-process, as in the E1b entry.
    let mut ctx = caster::context_in(project.root(), project.env_with(&extra)).unwrap();
    ctx.caps = Capabilities::all();
    let reg = caster::registry();
    let started: EngineStartOutput = serde_json::from_value(
        reg.run_json(&ctx, "engine.start", json!({}))
            .unwrap_or_else(|e| panic!("engine start: {e:?}\n{}", log_tail(&ops)))
            .json,
    )
    .unwrap();
    let _guard = StopGuard {
        ops: ops.clone(),
        pid: started.pid,
    };

    // The slice is briefed, launched, built, reviewed, merged and pushed: the origin's main holds the greeting.
    let origin = fwd(project.repo.origin());
    let deadline = Instant::now() + Duration::from_secs(240);
    let kinds = |state: StepState| -> Vec<StepKind> {
        files::read_steps(&ops)
            .iter()
            .filter(|s| s.state == state)
            .map(|s| s.kind)
            .collect()
    };
    loop {
        let head = project.git(&["rev-parse", "HEAD"]);
        let pushed = project
            .repo
            .git(&["--git-dir", &origin, "rev-parse", "refs/heads/main"])
            .trim()
            .to_string();
        let merged = files::read_steps(&ops)
            .iter()
            .any(|s| s.kind == StepKind::Merge && s.state == StepState::Done);
        if merged && pushed == head && kinds(StepState::Running).is_empty() {
            break;
        }
        assert!(
            files::live_lock(&ops, &project.env_with(&[])).is_some(),
            "the engine ended early:\n{}",
            log_tail(&ops)
        );
        assert!(
            Instant::now() < deadline,
            "no merge and push in 240 s: {:#?}\n{}",
            files::read_steps(&ops)
                .iter()
                .map(|s| (s.kind, s.state, s.error.clone()))
                .collect::<Vec<_>>(),
            log_tail(&ops)
        );
        std::thread::sleep(Duration::from_millis(250));
    }
    let failed: Vec<_> = files::read_steps(&ops)
        .into_iter()
        .filter(|s| s.state != StepState::Done)
        .map(|s| (s.kind, s.state, s.error))
        .collect();
    assert!(failed.is_empty(), "{failed:#?}");
    let done = kinds(StepState::Done);
    for k in [
        StepKind::Brief,
        StepKind::Worktree,
        StepKind::Build,
        StepKind::Review,
        StepKind::Merge,
        StepKind::Cleanup,
        StepKind::Push,
    ] {
        assert!(done.contains(&k), "{k:?} in {done:?}");
    }
    assert!(
        project
            .repo
            .git(&["--git-dir", &origin, "show", &format!("refs/heads/main:{FILE}")])
            .contains("written by fake-exec")
    );
    // Every run of the queue was played, each as one step's session.
    let left: Vec<_> = std::fs::read_dir(&queue)
        .unwrap()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "jsonl"))
        .collect();
    assert!(left.is_empty(), "{left:?}");
    let kinds = project.kinds();
    for k in ["engine.started", "lane.reported", "review.recorded", "merged", "pushed"] {
        assert!(kinds.iter().any(|x| x == k), "{k} in {kinds:?}");
    }
    let costs: Vec<Value> = std::fs::read_to_string(ops.join("ledger.jsonl"))
        .unwrap()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|l| l["kind"] == "step.ended" && l.get("cost").is_some())
        .collect();
    assert_eq!(costs.len(), 3, "brief, build and review cost: {costs:#?}");

    // The owner's stop.
    let stopped = reg.run_json(&ctx, "engine.stop", json!({"wait": 60})).unwrap().json;
    assert_eq!(stopped["stopped"], json!(true));
}
