//! The engine's behaviours (brief E1b): the lock, the tick's scheduling, the mechanical steps, the lane worktree,
//! stop and recovery, with the scripted fake `Agents` and real ops in a real repository; and its jobs (SP11.a): the
//! `caster-engine job` worker, its token, results and kills; and a launch's `[lane] setup` as a job in the tick
//! (SP11.b): the tick goes on while it runs, the build starts when it ends, recovery reruns only what has no result.

mod common;

use caster_contracts::ErrorCode;
use caster_contracts::economy::Verdict;
use caster_contracts::engine::{
    EchoCheck, EngineLock, EngineWord, StepAgent, StepJob, StepKind, StepRecord, StepState,
};
use caster_contracts::state::ActionKind;
use caster_engine::jobs::{self, JobEnv};
use caster_engine::scripted::{
    Call, JobCall, JobScript, JobScriptStep, Outcome, Script, ScriptStep, ScriptedAgents, ScriptedJobs,
};
use caster_engine::{Engine, ItemResult, JobItem, JobPoll, JobTask, Jobs, ProcessJobs, mech, plan, store};
use caster_op::EnvFacts;
use caster_state::TickView;
use caster_state::engine as files;
use chrono::Utc;
use common::*;
use serde_json::json;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const S1: &str = "G1-S1";
const S2: &str = "G1-S2";
const S3: &str = "G1-S3";

fn host_env(host: &str) -> EnvFacts {
    EnvFacts::from_vars([("COMPUTERNAME".to_string(), host.to_string())].into(), false, false)
}

fn write_lock(ops: &Path, pid: u32, host: &str) {
    let mut l = EngineLock::default();
    l.pid = pid;
    l.host = host.into();
    l.started_at = Some(Utc::now());
    std::fs::create_dir_all(files::dir(ops)).unwrap();
    std::fs::write(files::lock_path(ops), serde_json::to_string(&l).unwrap()).unwrap();
}

/// The pid of a process that has ended.
fn dead_pid() -> u32 {
    let mut child = std::process::Command::new("git")
        .arg("--version")
        .stdout(std::process::Stdio::null())
        .spawn()
        .expect("git runs");
    let pid = child.id();
    child.wait().unwrap();
    pid
}

#[test]
fn engine_lock_is_exclusive_and_a_stale_lock_is_taken_over() {
    let tmp = tempfile::tempdir().unwrap();
    let ops = tmp.path().join("ops");
    let env = host_env("here");
    let (guard, note) = store::take_lock(&ops, &env, Utc::now(), "test").unwrap();
    assert_eq!(note, None);
    let held = files::read_lock(&ops).unwrap();
    assert_eq!((held.pid, held.host.as_str()), (std::process::id(), "here"));
    assert!(files::live_lock(&ops, &env).is_some());

    // While a live engine holds it, nobody else takes it.
    let err = store::take_lock(&ops, &env, Utc::now(), "test").unwrap_err();
    assert_eq!(err.code, ErrorCode::RunActive, "{}", err.message);
    drop(guard);
    assert!(!files::lock_path(&ops).exists(), "the guard removes its own lock");

    // A lock another machine took cannot be checked, so it is never taken over.
    write_lock(&ops, dead_pid(), "elsewhere");
    let err = store::take_lock(&ops, &env, Utc::now(), "test").unwrap_err();
    assert_eq!(err.code, ErrorCode::RunActive);
    assert!(err.message.contains("on elsewhere"), "{}", err.message);

    // A dead holder's lock on this machine is taken over, with a note.
    let dead = dead_pid();
    write_lock(&ops, dead, "here");
    assert!(files::live_lock(&ops, &env).is_none());
    let (guard, note) = store::take_lock(&ops, &env, Utc::now(), "test").unwrap();
    assert!(
        note.as_deref().unwrap_or_default().contains(&dead.to_string()),
        "{note:?}"
    );
    assert_eq!(files::read_lock(&ops).unwrap().pid, std::process::id());
    drop(guard);

    // So is an unreadable one.
    std::fs::write(files::lock_path(&ops), "not json").unwrap();
    let (_guard, note) = store::take_lock(&ops, &env, Utc::now(), "test").unwrap();
    assert!(note.unwrap().contains("unreadable"));
}

fn running_agent(step: &str, kind: StepKind, slice: &str) -> StepRecord {
    let mut r = StepRecord::default();
    r.step = step.into();
    r.kind = kind;
    r.slice = Some(slice.into());
    r.state = StepState::Running;
    let mut a = StepAgent::default();
    a.role = kind.role().expect("an agent step kind");
    r.agent = Some(a);
    r
}

fn kinds_of(p: &caster_engine::Plan) -> Vec<(StepKind, Option<String>)> {
    p.starts.iter().map(|s| (s.kind, s.slice.clone())).collect()
}

#[test]
fn tick_starts_at_most_max_agents_and_respects_hold_and_verdict() {
    // The plan of one tick, from synthesised views.
    let cfg = caster_contracts::config::ProjectConfig::default();
    assert_eq!(cfg.engine.max_agents, 2);
    let mut view = TickView::default();
    view.actions = vec![
        action(ActionKind::Review, Some("C"), "built"),
        action(ActionKind::Review, Some("D"), "built"),
        action(ActionKind::Review, Some("F"), "built"),
        action(ActionKind::Brief, Some("E"), "planned"),
    ];
    let p = plan(&view, &[], &cfg, true, 2, &[], None);
    assert_eq!(
        kinds_of(&p),
        [
            (StepKind::Review, Some("C".into())),
            (StepKind::Review, Some("D".into()))
        ],
        "max_agents 2"
    );
    assert_eq!(p.state, EngineWord::Running);
    // A running agent step takes a slot; a slice with a review under way gets no second one.
    let busy = [running_agent("x", StepKind::Review, "C")];
    assert_eq!(
        kinds_of(&plan(&view, &busy, &cfg, true, 2, &[], None)),
        [(StepKind::Review, Some("D".into()))]
    );
    let mut wide = cfg.clone();
    wide.engine.max_agents = 4;
    assert_eq!(plan(&view, &[], &wide, true, 2, &[], None).starts.len(), 4);

    // An owner hold starts nothing, mechanical steps included.
    let mut held = view.clone();
    held.actions.insert(0, action(ActionKind::Push, None, "1 commit"));
    held.hold.active = true;
    held.hold.reason = Some("lunch".into());
    let p = plan(&held, &[], &cfg, true, 2, &[], None);
    assert!(p.starts.is_empty());
    assert_eq!(p.state, EngineWord::Held);
    assert!(p.reason.contains("lunch"), "{}", p.reason);

    // A budget hold starts no agent step; the mechanical push still runs, and ends the plan.
    let mut budget = view.clone();
    budget.verdict = Verdict::Hold;
    assert!(plan(&budget, &[], &cfg, true, 2, &[], None).starts.is_empty());
    budget.actions.push(action(ActionKind::Push, None, "1 commit"));
    let p = plan(&budget, &[], &cfg, true, 2, &[], None);
    assert_eq!(kinds_of(&p), [(StepKind::Push, None)]);
    assert_eq!(p.state, EngineWord::Held);
    // Without agents too, the reason stays the budget hold's.
    let p = plan(&budget, &[], &cfg, false, 2, &[], None);
    assert!(p.reason.contains("the budget verdict is hold"), "{}", p.reason);

    // A slow verdict starts no step of an opus role: the lane's launch waits, the sonnet reviewer's review goes.
    let mut slow = TickView::default();
    slow.verdict = Verdict::Slow;
    slow.actions = vec![
        action(ActionKind::Launch, Some("A"), "briefed"),
        action(ActionKind::Review, Some("C"), "built"),
    ];
    assert!(cfg.roles.lane.model.contains("opus") && !cfg.roles.reviewer.model.contains("opus"));
    assert_eq!(
        kinds_of(&plan(&slow, &[], &cfg, true, 2, &[], None)),
        [(StepKind::Review, Some("C".into()))]
    );
    slow.verdict = Verdict::Go;
    let p = plan(&slow, &[], &cfg, true, 2, &[], None);
    assert_eq!(
        kinds_of(&p),
        [(StepKind::Build, Some("A".into()))],
        "a launch ends the plan"
    );
    assert!(p.starts[0].launch);

    // Without agents, only mechanical steps; an action two steps already served is left to the owner.
    assert!(plan(&view, &[], &cfg, false, 2, &[], None).starts.is_empty());
    let mut failed = running_agent("y", StepKind::Review, "C");
    failed.state = StepState::Failed;
    failed.action = "built".into();
    let twice = [failed.clone(), failed];
    assert_eq!(
        kinds_of(&plan(&view, &twice, &cfg, true, 2, &[], None)),
        [
            (StepKind::Review, Some("D".into())),
            (StepKind::Review, Some("F".into()))
        ]
    );

    // The real engine: three briefed slices, builds that never end, max_agents 2.
    let project = Project::new();
    for (id, file) in [(S1, "src/a.txt"), (S2, "src/b.txt"), (S3, "src/c.txt")] {
        project.briefed(id, &format!("Add {file}"), file);
    }
    let script = Script {
        steps: (0..3)
            .map(|_| ScriptStep {
                kind: StepKind::Build,
                outcome: Outcome::Hang,
                ..ScriptStep::default()
            })
            .collect(),
        ..Script::default()
    };
    let mut engine = project.engine(Box::new(ScriptedAgents::new(script)));
    let _guard = engine.open().unwrap();
    for _ in 0..4 {
        engine.tick().unwrap();
    }
    let steps = files::read_steps(&project.ops());
    let builds: Vec<&StepRecord> = steps
        .iter()
        .filter(|s| s.kind == StepKind::Build && s.state == StepState::Running)
        .collect();
    assert_eq!(builds.len(), 2, "{steps:#?}");
    assert_eq!(
        steps.iter().filter(|s| s.kind == StepKind::Worktree).count(),
        2,
        "no worktree for a lane that could not start"
    );

    // The owner's hold: the engine is held and starts nothing more.
    project.op("hold", json!({"reason": "lunch"}));
    let before = files::read_steps(&project.ops()).len();
    assert!(engine.tick().unwrap().is_empty());
    assert_eq!(engine.state().0, EngineWord::Held);
    assert_eq!(files::read_state(&project.ops()).unwrap().state, EngineWord::Held);
    assert_eq!(files::read_steps(&project.ops()).len(), before);
    engine.shutdown("test over").unwrap();
}

/// Engine §7: an open question of a waiting step holds back the launch of the slices it blocks, and nothing else;
/// a waiting step takes no `max_agents` slot; with nothing to start and nothing running, the engine waits.
#[test]
fn plan_holds_back_the_launches_a_waiting_steps_question_blocks() {
    let mut cfg = caster_contracts::config::ProjectConfig::default();
    cfg.engine.max_agents = 1;
    let mut waiting = running_agent("20261120-0002-build-G1-S1", StepKind::Build, S1);
    waiting.state = StepState::WaitingOwner;
    waiting.questions = vec!["Q1".into()];
    let mut q = caster_contracts::owner::Question::default();
    q.n = 1;
    q.title = "Greeting".into();
    q.blocks = vec![S2.into()];
    let mut view = TickView::default();
    view.questions = vec![q.clone()];
    view.actions = vec![action(ActionKind::Launch, Some(S2), "briefed")];
    let steps = [waiting.clone()];

    let p = plan(&view, &steps, &cfg, true, 2, &[], None);
    assert!(p.starts.is_empty(), "{:?}", kinds_of(&p));
    assert_eq!(p.state, EngineWord::Waiting);
    assert!(
        p.reason
            .contains("waiting on the owner: 20261120-0002-build-G1-S1 (Q1)")
            && p.reason.contains(&format!("blocks the launch of {S2}")),
        "{}",
        p.reason
    );

    // Another slice launches, the waiting step taking no slot of `max_agents = 1`.
    view.actions.push(action(ActionKind::Launch, Some(S3), "briefed"));
    let p = plan(&view, &steps, &cfg, true, 2, &[], None);
    assert_eq!(kinds_of(&p), [(StepKind::Build, Some(S3.into()))]);
    assert_eq!(p.state, EngineWord::Running);

    // Answered, the question blocks nothing (the step resumes at the tick's start).
    q.answer = Some("hello".into());
    view.questions = vec![q];
    view.actions.truncate(1);
    let p = plan(&view, &steps, &cfg, true, 2, &[], None);
    assert_eq!(kinds_of(&p), [(StepKind::Build, Some(S2.into()))]);

    // The waiting step's own slice gets no second step.
    view.actions = vec![action(ActionKind::Review, Some(S1), "built")];
    assert!(plan(&view, &steps, &cfg, true, 2, &[], None).starts.is_empty());
}

/// Engine §7: the reply to a waiting step, from the questions file.
#[test]
fn a_waiting_steps_reply_carries_answers_defaults_and_unanswered() {
    let q = |n: u32, answer: Option<&str>, default: Option<&str>| {
        let mut q = caster_contracts::owner::Question::default();
        q.n = n;
        q.answer = answer.map(str::to_string);
        q.default = default.map(str::to_string);
        q
    };
    let waits = ["Q1".to_string(), "Q2".to_string()];
    let qs = [
        q(1, Some("yes"), None),
        q(
            2,
            Some(
                "  two
 words ",
            ),
            Some("b"),
        ),
    ];
    let r = caster_engine::reply_to(&waits, &qs, false).unwrap();
    assert_eq!(
        r.message,
        "The owner answered:
Q1: yes
Q2: two words
Go on from where you stopped."
    );
    assert_eq!((r.questions.as_slice(), r.released), ([1, 2].as_slice(), false));

    let open = [q(1, Some("yes"), None), q(2, None, Some("b"))];
    assert!(caster_engine::reply_to(&waits, &open, false).is_none(), "Q2 is open");
    let r = caster_engine::reply_to(&waits, &open, true).unwrap();
    assert!(
        r.message.contains("Q2: not answered; take its default: b."),
        "{}",
        r.message
    );
    assert!(r.released);
    let r = caster_engine::reply_to(&["Q7".to_string()], &open, true).unwrap();
    assert!(
        r.message
            .contains("Q7: not answered, and it has no default: choose yourself"),
        "a question gone from the file has no default: {}",
        r.message
    );
    assert!(caster_engine::reply_to(&[], &open, true).is_none());
}

fn step_states(project: &Project) -> Vec<(StepKind, StepState, Option<String>)> {
    files::read_steps(&project.ops())
        .into_iter()
        .map(|s| (s.kind, s.state, s.error))
        .collect()
}

#[test]
fn clean_merge_and_push_run_mechanically() {
    let project = Project::new();
    reviewed_by_hand(&project, S1, "src/greeting.txt");
    let agents = ScriptedAgents::new(Script::default());
    let calls = agents.calls();
    let mut engine = project.engine(Box::new(agents));
    let _guard = engine.open().unwrap();

    // Tick 1: the clean merge (stage, finish), then the lane's cleanup.
    let started = engine.tick().unwrap();
    assert_eq!(started.len(), 2, "{started:?} {:#?}", step_states(&project));
    let steps = files::read_steps(&project.ops());
    let merge = steps.iter().find(|s| s.kind == StepKind::Merge).unwrap();
    assert_eq!(merge.state, StepState::Done, "{merge:#?}");
    assert!(merge.agent.is_none(), "a mechanical step has no agent");
    assert!(merge.result.starts_with("merged at "), "{}", merge.result);
    let subject = project.git(&["log", "-1", "--format=%s", "main"]);
    assert!(subject.starts_with(&format!("{S1} merged (")), "{subject}");
    assert_eq!(
        std::fs::read_to_string(project.root().join("src/greeting.txt")).unwrap(),
        "hello\n"
    );
    assert_eq!(
        project.git(&["status", "--porcelain"]),
        "",
        "the merge left the checkout clean"
    );

    // Tick 2: the push, through the op's checks (the gate pass of the merge, the attested private origin).
    engine.tick().unwrap();
    let steps = files::read_steps(&project.ops());
    let push = steps.iter().find(|s| s.kind == StepKind::Push).unwrap();
    assert_eq!(push.state, StepState::Done, "{push:#?}");
    let origin = fwd(project.repo.origin());
    assert_eq!(
        project.git(&["--git-dir", &origin, "rev-parse", "refs/heads/main"]),
        project.git(&["rev-parse", "HEAD"])
    );
    assert!(calls.lock().unwrap().is_empty(), "no agent ran");
    let kinds = project.kinds();
    for k in ["engine.started", "step.started", "step.ended", "merged", "pushed"] {
        assert!(kinds.iter().any(|x| x == k), "{k} in {kinds:?}");
    }
    // Nothing is left to do.
    assert!(engine.tick().unwrap().is_empty());
    engine.shutdown("test over").unwrap();
}

#[test]
fn lane_worktree_is_created_on_launch_and_removed_after_merge() {
    let project = Project::new();
    project.briefed(S1, "Add the greeting", "src/greeting.txt");
    project.push();
    let agents = ScriptedAgents::new(build_and_review(S1, "src/greeting.txt"));
    let calls = agents.calls();
    let mut engine = project.engine(Box::new(agents));
    let _guard = engine.open().unwrap();
    let ctx = project.ctx();
    let lane = mech::lane_dir(ctx.project().unwrap(), S1);
    let branch = mech::lane_branch(S1);
    assert!(
        lane.ends_with(Path::new(&format!("{PROJECT}-lanes")).join(S1)),
        "{}",
        lane.display()
    );

    // The launch: the worktree on lane/<ID> from main, `lane setup`, then the build.
    engine.tick().unwrap();
    assert!(lane.join("README.md").is_file(), "the worktree exists");
    assert_eq!(
        project.git(&["-C", &fwd(&lane), "rev-parse", "--abbrev-ref", "HEAD"]),
        branch
    );
    let lanes = std::fs::read_to_string(project.ops().join("lanes.json")).unwrap();
    assert!(lanes.contains(S1) && lanes.contains(&branch), "{lanes}");
    let steps = files::read_steps(&project.ops());
    let kinds: Vec<StepKind> = steps.iter().map(|s| s.kind).collect();
    assert_eq!(kinds, [StepKind::Worktree, StepKind::Build]);
    let build = &steps[1];
    assert_eq!(build.state, StepState::Running);
    assert_eq!(build.agent.as_ref().unwrap().cwd, fwd(&lane));

    // The build ends, the review runs in the same worktree, the engine merges.
    let deadline = Instant::now() + Duration::from_secs(600);
    while !project.kinds().iter().any(|k| k == "merged") {
        assert!(Instant::now() < deadline, "no merge: {:#?}", step_states(&project));
        engine.tick().unwrap();
    }
    let review = files::read_steps(&project.ops())
        .into_iter()
        .find(|s| s.kind == StepKind::Review)
        .unwrap();
    assert_eq!(review.agent.unwrap().cwd, fwd(&lane));

    // After `merged`: the worktree and the branch are gone, the work is on main.
    assert!(!lane.exists(), "the worktree is removed");
    assert_eq!(project.git(&["branch", "--list", &branch]), "");
    assert!(!project.git(&["worktree", "list"]).contains(S1));
    let cleanup = files::read_steps(&project.ops())
        .into_iter()
        .find(|s| s.kind == StepKind::Cleanup)
        .unwrap();
    assert_eq!(cleanup.state, StepState::Done, "{cleanup:#?}");
    assert!(project.root().join("src/greeting.txt").is_file());
    let starts: Vec<StepKind> = calls
        .lock()
        .unwrap()
        .iter()
        .filter_map(|c| match c {
            Call::Start { kind, .. } => Some(*kind),
            _ => None,
        })
        .collect();
    assert_eq!(starts, [StepKind::Build, StepKind::Review]);
    engine.shutdown("test over").unwrap();
}

#[test]
fn scripted_decide_and_fix_pin_the_review_and_record_the_fix() {
    const FILE: &str = "src/greeting.txt";
    // The fix adds a test beside the FIX item's file: no unreviewed code, so the fix is recorded.
    const FIX_TEST: &str = "src/greeting_test.txt";
    let project = Project::new();
    project.briefed(S1, "Add the greeting", FILE);
    project.push();
    let mut script = build_and_review(S1, FILE);
    let mut review = clean_review();
    review["verdict"] = json!("merge_with_fixes");
    review["findings"] = json!([{
        "n": 1, "severity": "SHOULD", "lens": "correctness", "file": FILE, "line": 1,
        "summary": "The greeting has no period.", "evidence": "src/greeting.txt:1 reads `hello`.",
        "failure_scenario": "A reader takes the greeting for a fragment.", "fix": "End the greeting with a period."
    }]);
    script.steps[1].review = Some(review);
    script.steps.push(ScriptStep {
        kind: StepKind::Decide,
        slice: Some(S1.into()),
        result: "Decided.".into(),
        structured: Some(json!({"decisions": [
            {"n": 1, "decision": "fix", "reason": "A period makes the greeting a sentence."}
        ]})),
        ..ScriptStep::default()
    });
    script.steps.push(ScriptStep {
        kind: StepKind::Fix,
        slice: Some(S1.into()),
        files: [(FIX_TEST.to_string(), "the greeting ends with a period\n".to_string())].into(),
        commit: Some("test the greeting's period".into()),
        report: Some(REPORT.into()),
        ..ScriptStep::default()
    });
    let mut engine = project.engine(Box::new(ScriptedAgents::new(script)));
    let _guard = engine.open().unwrap();
    let deadline = Instant::now() + Duration::from_secs(600);
    while !project.kinds().iter().any(|k| k == "merged") {
        assert!(Instant::now() < deadline, "no merge: {:#?}", step_states(&project));
        engine.tick().unwrap();
    }
    // The decide and the fix pinned the review's commit at their start, as real ones do, and the fix is recorded.
    let shown = project.op("review.show", json!({"id": S1}));
    let reviewed = shown["review"]["sha"].as_str().unwrap().to_string();
    let steps = files::read_steps(&project.ops());
    for kind in [StepKind::Decide, StepKind::Fix] {
        let step = steps.iter().find(|s| s.kind == kind).unwrap();
        assert_eq!(step.state, StepState::Done, "{step:#?}");
        assert_eq!(
            step.agent.as_ref().unwrap().review_sha.as_deref(),
            Some(reviewed.as_str())
        );
    }
    assert_eq!(shown["review"]["findings"][0]["decision"]["value"], "fix", "{shown:#}");
    assert!(shown["review"]["fixed"]["sha"].is_string(), "{shown:#}");
    assert!(project.root().join(FIX_TEST).is_file());
    engine.shutdown("test over").unwrap();
}

fn wait_for(what: &str, secs: u64, mut ok: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(secs);
    while !ok() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn hanging_build(id: &str) -> Script {
    Script {
        steps: vec![ScriptStep {
            kind: StepKind::Build,
            slice: Some(id.into()),
            outcome: Outcome::Hang,
            ..ScriptStep::default()
        }],
        ..Script::default()
    }
}

#[test]
fn stop_cancels_running_steps_and_leaves_them_resumable() {
    let project = Project::new();
    project.briefed(S1, "Add the greeting", "src/greeting.txt");
    let agents = ScriptedAgents::new(hanging_build(S1));
    let calls = agents.calls();
    let mut engine = project.engine(Box::new(agents));
    let (tx, rx) = std::sync::mpsc::channel();
    let runner = std::thread::spawn(move || {
        let r = engine.run();
        let _ = tx.send(r);
    });
    let ops = project.ops();
    let running = || {
        files::read_steps(&ops)
            .into_iter()
            .find(|s| s.kind == StepKind::Build && s.state == StepState::Running)
    };
    wait_for("the build to run", 600, || running().is_some());
    let build = running().unwrap().step;

    // The owner's stop: the engine cancels the build, records it, releases its lock.
    files::request_stop(&ops, Utc::now()).unwrap();
    let result = rx.recv_timeout(Duration::from_secs(300)).expect("the engine stops");
    result.unwrap();
    runner.join().unwrap();
    assert!(calls.lock().unwrap().contains(&Call::Cancel { step: build.clone() }));
    let rec = files::read_step(&ops, &build).unwrap();
    assert_eq!(rec.state, StepState::Cancelled);
    assert!(rec.resumable, "{rec:#?}");
    assert_eq!(rec.agent.as_ref().unwrap().session_id, format!("fake-{build}"));
    assert!(!files::lock_path(&ops).exists(), "the lock is released");
    assert!(!files::stop_requested(&ops), "the request is consumed");
    let state = files::read_state(&ops).unwrap();
    assert_eq!((state.state, state.running.len()), (EngineWord::Stopped, 0));
    let ledger = std::fs::read_to_string(ops.join("ledger.jsonl")).unwrap();
    let stopped = ledger
        .lines()
        .map(|l| serde_json::from_str::<serde_json::Value>(l).unwrap())
        .find(|l| l["kind"] == "engine.stopped")
        .unwrap();
    assert_eq!(stopped["cancelled"], json!([build]));
    let status = files::status(project.ctx().project().unwrap(), &project.env_with(&[]), 50);
    assert_eq!(
        (status.state, status.live, status.interrupted),
        (EngineWord::Stopped, false, false)
    );

    // The next start resumes it in its session.
    let agents = ScriptedAgents::new(hanging_build(S1));
    let calls = agents.calls();
    let mut engine = project.engine(Box::new(agents));
    let _guard = engine.open().unwrap();
    assert!(calls.lock().unwrap().contains(&Call::Resume { step: build.clone() }));
    let rec = files::read_step(&ops, &build).unwrap();
    assert_eq!(
        (rec.state, rec.resumable, rec.recoveries),
        (StepState::Running, false, 0)
    );
    assert_eq!(rec.agent.unwrap().session_id, format!("fake-{build}"));
    engine.shutdown("test over").unwrap();
}

fn with_agent(mut r: StepRecord, pid: u32, recoveries: u32) -> StepRecord {
    let a = r.agent.as_mut().unwrap();
    a.pid = Some(pid);
    a.session_id = format!("session-{pid}");
    r.recoveries = recoveries;
    r
}

fn engine_with(project: &Project, script: Script) -> (Engine, Arc<Mutex<Vec<Call>>>) {
    let agents = ScriptedAgents::new(script);
    let calls = agents.calls();
    (project.engine(Box::new(agents)), calls)
}

#[test]
fn restart_follows_live_steps_and_resumes_dead_ones_once() {
    let project = Project::new();
    let ops = project.ops();
    let live = with_agent(running_agent("20260101-0001-build-G1-S1", StepKind::Build, S1), 111, 0);
    let dead = with_agent(running_agent("20260101-0002-build-G1-S2", StepKind::Build, S2), 222, 0);
    let twice = with_agent(
        running_agent("20260101-0003-review-G1-S3", StepKind::Review, S3),
        333,
        1,
    );
    let mut mech_step = StepRecord::default();
    mech_step.step = "20260101-0004-push".into();
    mech_step.kind = StepKind::Push;
    mech_step.state = StepState::Running;
    for r in [&live, &dead, &twice, &mech_step] {
        store::write_step(&ops, r).unwrap();
    }
    let script = Script {
        steps: [(StepKind::Build, S1), (StepKind::Build, S2), (StepKind::Review, S3)]
            .into_iter()
            .map(|(kind, id)| ScriptStep {
                kind,
                slice: Some(id.into()),
                outcome: Outcome::Hang,
                ..ScriptStep::default()
            })
            .collect(),
        live_pids: vec![111],
        resume_pid: Some(444),
        ..Script::default()
    };

    // The first start: the live step is followed, the dead one resumed once, the twice-dead one and the
    // interrupted mechanical step failed.
    let (mut engine, calls) = engine_with(&project, script.clone());
    let guard = engine.open().unwrap();
    let read = |r: &StepRecord| files::read_step(&ops, &r.step).unwrap();
    assert_eq!(read(&live).state, StepState::Running);
    assert_eq!(read(&live).agent.unwrap().pid, Some(111), "followed, not restarted");
    let resumed = read(&dead);
    assert_eq!((resumed.state, resumed.recoveries), (StepState::Running, 1));
    assert_eq!(resumed.agent.as_ref().unwrap().pid, Some(444));
    assert_eq!(resumed.agent.unwrap().session_id, "session-222", "the same session");
    assert_eq!(read(&twice).state, StepState::Failed);
    assert!(read(&twice).error.unwrap().contains("again"));
    assert_eq!(read(&mech_step).state, StepState::Failed);
    assert_eq!(
        *calls.lock().unwrap(),
        [Call::Resume {
            step: dead.step.clone()
        }]
    );
    // The next tick polls the followed step and the resumed one.
    engine.tick().unwrap();
    let polled: Vec<Call> = calls.lock().unwrap().clone();
    assert!(
        polled.contains(&Call::Poll {
            step: live.step.clone()
        }),
        "{polled:?}"
    );
    assert!(
        polled.contains(&Call::Poll {
            step: dead.step.clone()
        }),
        "{polled:?}"
    );

    // The engine dies without a stop; the resumed step's process (444) dies with it, the followed one lives on.
    drop(guard);
    drop(engine);
    let (mut engine, calls) = engine_with(&project, script);
    let _guard = engine.open().unwrap();
    assert_eq!(read(&live).state, StepState::Running, "still followed");
    let failed = read(&dead);
    assert_eq!(failed.state, StepState::Failed, "resumed once only: {failed:#?}");
    assert!(calls.lock().unwrap().is_empty(), "no second resume");
    let ledger = std::fs::read_to_string(ops.join("ledger.jsonl")).unwrap();
    let resumes = ledger
        .lines()
        .filter(|l| l.contains("\"step.started\"") && l.contains("\"resumed\":true"))
        .count();
    assert_eq!(resumes, 1);
    engine.shutdown("test over").unwrap();
}

/// A step record that ended, for a synthesised plan.
fn ended_step(step: &str, kind: StepKind, slice: Option<&str>, state: StepState, why: &str) -> StepRecord {
    let mut r = StepRecord::default();
    r.step = step.into();
    r.kind = kind;
    r.slice = slice.map(str::to_string);
    r.state = state;
    r.action = why.into();
    r
}

/// Engine §6 (E3): a merge whose review has FIX items not yet fixed, or whose last stage conflicted with no fix
/// done since, is a fix step (an agent step); a merge that failed twice is left to the owner, fixes between them or
/// not; an empty plan gets a plan step, a plan step's slices waiting a slices step (mechanical); a usage limit starts
/// no agent step, says `limited`, and a step it cut keeps its slice busy.
/// Specialists §5.4: a slice its proof blocks gets no fix step, from a merge with FIX items or from a proof whose
/// subject conflicted; its proof still runs when no fix stands in its way.
#[test]
fn plan_starts_no_fix_of_a_blocked_slice() {
    let cfg = caster_contracts::config::ProjectConfig::default();
    let mut view = TickView::default();
    view.actions = vec![action(ActionKind::Merge, Some(S1), "reviewed at abc1234, 1/1 decided")];
    view.to_fix = vec![S1.into()];
    assert_eq!(
        kinds_of(&plan(&view, &[], &cfg, true, 2, &[], None)),
        [(StepKind::Fix, Some(S1.into()))]
    );
    let mut b = caster_state::proof::Blocked::default();
    b.id = S1.into();
    view.blocked = vec![b];
    assert!(plan(&view, &[], &cfg, true, 2, &[], None).starts.is_empty());
    // A proof whose last subject conflicted would be a fix step: none for a blocked slice.
    let why = "lane at abc1234 on def5678: 1 proof run, no receipt";
    view.to_fix.clear();
    view.actions = vec![action(ActionKind::Proof, Some(S1), why)];
    let mut conflict = ended_step(
        "20261120-0001-proof-G1-S1",
        StepKind::Proof,
        Some(S1),
        StepState::Failed,
        why,
    );
    conflict.error = Some("MERGE_CONFLICT: the subject of G1-S1 conflicts in a.txt".into());
    assert!(
        plan(&view, std::slice::from_ref(&conflict), &cfg, true, 2, &[], None)
            .starts
            .is_empty()
    );
    assert_eq!(
        kinds_of(&plan(&view, &[], &cfg, true, 2, &[], None)),
        [(StepKind::Proof, Some(S1.into()))],
        "the proof of a new lane head still runs"
    );
}

#[test]
fn plan_turns_merges_into_fix_steps_plans_and_holds_on_a_usage_limit() {
    let cfg = caster_contracts::config::ProjectConfig::default();
    let why = "reviewed at abc1234, 1/1 decided";
    let mut view = TickView::default();
    view.actions = vec![action(ActionKind::Merge, Some(S1), why)];
    assert_eq!(
        kinds_of(&plan(&view, &[], &cfg, true, 2, &[], None)),
        [(StepKind::Merge, Some(S1.into()))],
        "a clean merge is mechanical"
    );
    view.to_fix = vec![S1.into()];
    let p = plan(&view, &[], &cfg, true, 2, &[], None);
    assert_eq!(kinds_of(&p), [(StepKind::Fix, Some(S1.into()))]);
    assert_eq!(p.starts[0].action.why, why, "the fix serves the merge's action");
    assert!(
        plan(&view, &[], &cfg, false, 2, &[], None).starts.is_empty(),
        "without agents, no merge of a slice whose fix is due"
    );

    // A stage that conflicted: a fix step, until one is done; then the merge again.
    view.to_fix.clear();
    let mut conflict = ended_step(
        "20261120-0001-merge-G1-S1",
        StepKind::Merge,
        Some(S1),
        StepState::Failed,
        why,
    );
    conflict.error = Some("MERGE_CONFLICT: picking abc1234 for G1-S1: cherry-pick conflicts in a.txt".into());
    let steps = vec![conflict.clone()];
    assert_eq!(
        kinds_of(&plan(&view, &steps, &cfg, true, 2, &[], None)),
        [(StepKind::Fix, Some(S1.into()))]
    );
    let fixed = ended_step("20261120-0002-fix-G1-S1", StepKind::Fix, Some(S1), StepState::Done, why);
    let steps = vec![conflict.clone(), fixed.clone()];
    assert_eq!(
        kinds_of(&plan(&view, &steps, &cfg, true, 2, &[], None)),
        [(StepKind::Merge, Some(S1.into()))]
    );
    // Another error is no conflict: the merge is tried again as it is.
    let mut other = conflict.clone();
    other.error = Some("GIT_FAILED: git cherry-pick failed".into());
    assert_eq!(
        kinds_of(&plan(&view, &[other], &cfg, true, 2, &[], None)),
        [(StepKind::Merge, Some(S1.into()))]
    );
    // It conflicts again after the fix: failed twice in a row, it is left to the owner, with no third attempt.
    let mut again = conflict.clone();
    again.step = "20261120-0003-merge-G1-S1".into();
    let p = plan(&view, &[conflict, fixed, again], &cfg, true, 2, &[], None);
    assert!(p.starts.is_empty(), "{:?}", kinds_of(&p));
    assert!(
        p.reason
            .contains("left to the owner: merge G1-S1: failed twice (MERGE_CONFLICT"),
        "{}",
        p.reason
    );

    // An empty plan: a plan step, an agent step; a plan step's slices waiting: a slices step, mechanical.
    let mut empty = TickView::default();
    empty.plan_empty = true;
    let p = plan(&empty, &[], &cfg, true, 2, &[], None);
    assert_eq!(kinds_of(&p), [(StepKind::Plan, None)]);
    assert_eq!(p.starts[0].action.why, caster_engine::PLAN_WHY);
    assert!(plan(&empty, &[], &cfg, false, 2, &[], None).starts.is_empty());
    let planning = ended_step(
        "20261120-0004-plan",
        StepKind::Plan,
        None,
        StepState::Running,
        caster_engine::PLAN_WHY,
    );
    assert!(
        plan(&empty, &[planning], &cfg, true, 2, &[], None).starts.is_empty(),
        "one plan step at a time"
    );
    empty.plan_pending = true;
    let p = plan(&empty, &[], &cfg, false, 2, &[], None);
    assert_eq!(kinds_of(&p), [(StepKind::Slices, None)]);
    assert_eq!(p.starts[0].action.why, caster_engine::SLICES_WHY);
    let failed = |n: &str| {
        let mut s = ended_step(n, StepKind::Slices, None, StepState::Failed, caster_engine::SLICES_WHY);
        s.error = Some("TXN_CONFLICT: G1-S1 is planned already as another slice".into());
        s
    };
    let p = plan(&empty, &[failed("a"), failed("b")], &cfg, true, 2, &[], None);
    assert!(p.starts.is_empty(), "{:?}", kinds_of(&p));
    assert!(
        p.reason.contains("left to the owner: slices: failed twice"),
        "{}",
        p.reason
    );

    // A usage limit: no agent step, the plan step included; the mechanical push still runs; the engine is limited.
    let mut limited = TickView::default();
    limited.limited_until = Some(Utc::now() + chrono::Duration::minutes(30));
    limited.plan_empty = true;
    limited.actions = vec![
        action(ActionKind::Review, Some(S1), "built"),
        action(ActionKind::Brief, Some(S2), "planned"),
    ];
    let p = plan(&limited, &[], &cfg, true, 2, &[], None);
    assert!(p.starts.is_empty(), "{:?}", kinds_of(&p));
    assert_eq!(p.state, EngineWord::Limited);
    assert!(
        p.reason.starts_with("a usage limit holds the agent steps until "),
        "{}",
        p.reason
    );
    // A hold and a limit: the hold keeps its word, and its reason stays, the limit's joined to it.
    let mut both = limited.clone();
    both.verdict = Verdict::Hold;
    let p = plan(&both, &[], &cfg, true, 2, &[], None);
    assert_eq!(p.state, EngineWord::Held);
    assert!(
        p.reason.starts_with(
            "the budget verdict is hold: no new agent step starts; a usage limit holds the agent steps until "
        ),
        "{}",
        p.reason
    );
    both.verdict = Verdict::default();
    both.hold.active = true;
    both.hold.reason = Some("lunch".into());
    let p = plan(&both, &[], &cfg, true, 2, &[], None);
    assert_eq!(p.state, EngineWord::Held);
    assert!(
        p.reason.starts_with(
            "the owner's hold is active (lunch): no new step starts; a usage limit holds the agent steps until "
        ),
        "{}",
        p.reason
    );
    // Repeated uncorroborated hits: limited with no reset, whatever `limited_until` says; mechanical steps go on.
    let mut stuck = limited.clone();
    stuck.limited_until = None;
    stuck.limit_stuck = true;
    let p = plan(&stuck, &[], &cfg, true, 2, &[], None);
    assert!(p.starts.is_empty(), "{:?}", kinds_of(&p));
    assert_eq!(p.state, EngineWord::Limited);
    assert_eq!(p.reason, caster_engine::LIMIT_STUCK_REASON);
    stuck.actions.insert(0, action(ActionKind::Push, None, "1 commit"));
    assert_eq!(
        kinds_of(&plan(&stuck, &[], &cfg, true, 2, &[], None)),
        [(StepKind::Push, None)]
    );
    limited.actions.insert(0, action(ActionKind::Push, None, "1 commit"));
    assert_eq!(
        kinds_of(&plan(&limited, &[], &cfg, true, 2, &[], None)),
        [(StepKind::Push, None)]
    );
    // Once it lifts, a step the limit cut still keeps its slice: it resumes, and gets no second step.
    let cut = ended_step(
        "20261120-0005-build-G1-S1",
        StepKind::Build,
        Some(S1),
        StepState::Limited,
        "briefed",
    );
    let mut view = TickView::default();
    view.actions = vec![
        action(ActionKind::Review, Some(S1), "built"),
        action(ActionKind::Review, Some(S2), "built"),
    ];
    assert_eq!(
        kinds_of(&plan(&view, &[cut], &cfg, true, 2, &[], None)),
        [(StepKind::Review, Some(S2.into()))]
    );
}

/// A plan step's record that took in `request` (its `why` and its request), ended in `state`.
fn intake_step(step: &str, request: &str, state: StepState) -> StepRecord {
    let mut s = ended_step(step, StepKind::Plan, None, state, &caster_engine::intake_why(request));
    s.request = Some(request.into());
    s
}

/// The request each step of a plan takes in, in order.
fn requests_of(p: &caster_engine::Plan) -> Vec<(StepKind, Option<String>)> {
    p.starts.iter().map(|s| (s.kind, s.request.clone())).collect()
}

/// Specialists §5.1 (SP8.d): an open request starts a plan step that takes it in, the oldest first, its start naming
/// the request and its `why` saying so (the intake variant of `PLAN_WHY`); with the plan empty too, one plan step,
/// the request's; the milestone's plan names none. One plan step at a time: a plan step under way, the milestone's
/// or an intake, or a slices step, starts no other. No intake without agents or a free slot, under a usage limit, a
/// budget hold or the owner's hold.
#[test]
fn open_request_triggers_plan_step() {
    let cfg = caster_contracts::config::ProjectConfig::default();
    let mut view = TickView::default();
    view.requests_open = vec!["R2".into(), "R5".into()];
    let p = plan(&view, &[], &cfg, true, 2, &[], None);
    assert_eq!(
        requests_of(&p),
        [(StepKind::Plan, Some("R2".into()))],
        "the oldest first"
    );
    assert_eq!(p.starts[0].slice, None);
    assert_eq!(p.starts[0].attempt, 1);
    assert_eq!(p.starts[0].action.why, "the owner's request R2 is open: take it in");
    assert_eq!(p.starts[0].action.why, caster_engine::intake_why("R2"));
    assert_eq!(p.state, EngineWord::Running);
    view.plan_empty = true;
    assert_eq!(
        requests_of(&plan(&view, &[], &cfg, true, 2, &[], None)),
        [(StepKind::Plan, Some("R2".into()))],
        "an empty plan and an open request: one plan step, the request's"
    );
    let mut empty = TickView::default();
    empty.plan_empty = true;
    let p = plan(&empty, &[], &cfg, true, 2, &[], None);
    assert_eq!(requests_of(&p), [(StepKind::Plan, None)]);
    assert_eq!(p.starts[0].action.why, caster_engine::PLAN_WHY);

    // One plan step at a time.
    for under_way in [
        intake_step("20261120-0001-plan", "R2", StepState::Running),
        intake_step("20261120-0001-plan", "R1", StepState::WaitingOwner),
        intake_step("20261120-0001-plan", "R1", StepState::Limited),
        ended_step(
            "20261120-0001-plan",
            StepKind::Plan,
            None,
            StepState::Running,
            caster_engine::PLAN_WHY,
        ),
        ended_step(
            "20261120-0001-slices",
            StepKind::Slices,
            None,
            StepState::Running,
            caster_engine::SLICES_WHY,
        ),
    ] {
        let p = plan(&view, std::slice::from_ref(&under_way), &cfg, true, 2, &[], None);
        assert!(p.starts.is_empty(), "{under_way:?}: {:?}", requests_of(&p));
    }

    // No agent step, no intake.
    assert!(plan(&view, &[], &cfg, false, 2, &[], None).starts.is_empty());
    let mut limited = view.clone();
    limited.limited_until = Some(Utc::now() + chrono::Duration::minutes(30));
    assert!(plan(&limited, &[], &cfg, true, 2, &[], None).starts.is_empty());
    let mut stuck = view.clone();
    stuck.limit_stuck = true;
    assert!(plan(&stuck, &[], &cfg, true, 2, &[], None).starts.is_empty());
    let mut budget = view.clone();
    budget.verdict = Verdict::Hold;
    let p = plan(&budget, &[], &cfg, true, 2, &[], None);
    assert!(p.starts.is_empty());
    assert_eq!(p.state, EngineWord::Held);
    let mut held = view.clone();
    held.hold.active = true;
    let p = plan(&held, &[], &cfg, true, 2, &[], None);
    assert!(p.starts.is_empty());
    assert_eq!(p.state, EngineWord::Held);
    let mut one = cfg.clone();
    one.engine.max_agents = 1;
    let build = ended_step(
        "20261120-0002-build-G1-S1",
        StepKind::Build,
        Some(S1),
        StepState::Running,
        "briefed",
    );
    assert!(
        plan(&view, &[build], &one, true, 2, &[], None).starts.is_empty(),
        "no free slot"
    );
}

/// Specialists §5.1 (SP8.d): once intake has answered, or planned and its slices are added, no request is open and
/// the plan has slices: no plan step starts, however many intake steps ended. A request opened later is taken in,
/// the ended steps of other requests counting nothing against it.
#[test]
fn planning_stops_after_intake() {
    let cfg = caster_contracts::config::ProjectConfig::default();
    let steps = [
        intake_step("20261120-0001-plan", "R1", StepState::Done),
        ended_step(
            "20261120-0002-slices",
            StepKind::Slices,
            None,
            StepState::Done,
            caster_engine::SLICES_WHY,
        ),
        intake_step("20261120-0003-plan", "R2", StepState::Done),
    ];
    let mut view = TickView::default();
    let p = plan(&view, &steps, &cfg, true, 2, &[], None);
    assert!(p.starts.is_empty(), "{:?}", requests_of(&p));
    assert!(p.reason.is_empty(), "{}", p.reason);
    view.requests_open = vec!["R3".into()];
    let p = plan(&view, &steps, &cfg, true, 2, &[], None);
    assert_eq!(requests_of(&p), [(StepKind::Plan, Some("R3".into()))]);
    assert_eq!(p.starts[0].attempt, 1);
}

/// Specialists §5.1 (SP8.d): while a plan step's slices wait in `@ops/engine/plan.json`, the `slices` step runs
/// first and no intake starts (one plan file at a time), nor while that step runs or is left to the owner.
#[test]
fn open_request_with_plan_pending_runs_slices_first() {
    let cfg = caster_contracts::config::ProjectConfig::default();
    let mut view = TickView::default();
    view.requests_open = vec!["R1".into()];
    view.plan_pending = true;
    view.plan_empty = true;
    let p = plan(&view, &[], &cfg, true, 2, &[], None);
    assert_eq!(requests_of(&p), [(StepKind::Slices, None)]);
    assert_eq!(p.starts[0].action.why, caster_engine::SLICES_WHY);
    let running = ended_step(
        "20261120-0001-slices",
        StepKind::Slices,
        None,
        StepState::Running,
        caster_engine::SLICES_WHY,
    );
    assert!(plan(&view, &[running], &cfg, true, 2, &[], None).starts.is_empty());
    let failed = |n: &str| {
        let mut s = ended_step(n, StepKind::Slices, None, StepState::Failed, caster_engine::SLICES_WHY);
        s.error = Some("TXN_CONFLICT: CORE1-S1 is planned already as another slice".into());
        s
    };
    let p = plan(&view, &[failed("a"), failed("b")], &cfg, true, 2, &[], None);
    assert!(p.starts.is_empty(), "{:?}", requests_of(&p));
    assert!(
        p.reason.contains("left to the owner: slices: failed twice"),
        "{}",
        p.reason
    );
    // Its slices added, the request is taken in.
    view.plan_pending = false;
    view.plan_empty = false;
    let p = plan(&view, &[failed("a"), failed("b")], &cfg, true, 2, &[], None);
    assert_eq!(requests_of(&p), [(StepKind::Plan, Some("R1".into()))]);
}

/// Specialists §5.1 (SP8.d): an intake that failed twice in a row in this run is left to the owner, by the tries of
/// its own `why`, and the next open request is taken in; with none left, no plan step starts (the milestone's plan
/// does, when the plan is empty), so a request that cannot be taken in never loops. Starting the engine again
/// retries it. A plan step that took a request in and ended done while it is still open (which a done intake never
/// leaves) is left to the owner too: a done step does not reset a request's attempts into a loop.
#[test]
fn open_request_plan_step_failing_twice_is_left_to_owner() {
    let cfg = caster_contracts::config::ProjectConfig::default();
    let at = Utc::now();
    let failed = |n: &str, id: &str| {
        let mut s = intake_step(n, id, StepState::Failed);
        s.error = Some("the outcome of R1 is not recorded, and R1 stays open".into());
        s.started_at = Some(at);
        s
    };
    let mut view = TickView::default();
    view.requests_open = vec!["R1".into(), "R2".into()];
    let p = plan(&view, &[failed("a", "R1")], &cfg, true, 2, &[], None);
    assert_eq!(requests_of(&p), [(StepKind::Plan, Some("R1".into()))], "once: again");
    assert_eq!(p.starts[0].attempt, 2);
    let twice = [failed("a", "R1"), failed("b", "R1")];
    let p = plan(&view, &twice, &cfg, true, 2, &[], None);
    assert_eq!(
        requests_of(&p),
        [(StepKind::Plan, Some("R2".into()))],
        "R1 yields to R2"
    );
    assert_eq!(p.starts[0].attempt, 1);
    assert_eq!(
        p.reason,
        "left to the owner: intake R1: failed twice (the outcome of R1 is not recorded, and R1 stays open)"
    );
    view.requests_open = vec!["R1".into()];
    let p = plan(&view, &twice, &cfg, true, 2, &[], None);
    assert!(p.starts.is_empty(), "{:?}", requests_of(&p));
    assert!(
        p.reason.starts_with("left to the owner: intake R1: failed twice"),
        "{}",
        p.reason
    );
    view.plan_empty = true;
    let p = plan(&view, &twice, &cfg, true, 2, &[], None);
    assert_eq!(requests_of(&p), [(StepKind::Plan, None)], "the milestone's plan");
    assert_eq!(p.starts[0].action.why, caster_engine::PLAN_WHY);
    view.plan_empty = false;
    // An engine started after them retries it.
    let later = Some(at + chrono::Duration::minutes(1));
    let p = plan(&view, &twice, &cfg, true, 2, &[], later);
    assert_eq!(requests_of(&p), [(StepKind::Plan, Some("R1".into()))]);
    assert_eq!(p.starts[0].attempt, 3);

    // A done intake that left its request open: left to the owner, never a loop.
    let done = intake_step("c", "R1", StepState::Done);
    let p = plan(&view, std::slice::from_ref(&done), &cfg, true, 2, &[], None);
    assert!(p.starts.is_empty(), "{:?}", requests_of(&p));
    assert_eq!(
        p.reason,
        "left to the owner: intake R1: a plan step that took it in ended done, and it is still open"
    );
    let p = plan(&view, &[done, failed("d", "R1")], &cfg, true, 2, &[], None);
    assert!(p.starts.is_empty(), "a failure after it does not undo it");
}

/// Specialists §5.1 (SP8.d, SP8.c's hold): while the pending plan's quote waits for the owner's go, no intake
/// starts, the plan empty or not: the reason names the quote and the intake that waits, and the state word is
/// `waiting`. Once the go lets the quote on, its slices step runs first.
#[test]
fn held_quote_starts_no_intake() {
    let cfg = caster_contracts::config::ProjectConfig::default();
    let mut quote = caster_state::engine::Quote::default();
    quote.request = "R1".into();
    quote.step = "20261120-0001-plan".into();
    quote.tasks = 20;
    quote.hold_over = 15;
    quote.held = true;
    quote.recorded = true;
    let mut view = TickView::default();
    view.requests_open = vec!["R2".into(), "R3".into()];
    view.plan_pending = true;
    view.quote = Some(quote.clone());
    for empty in [false, true] {
        view.plan_empty = empty;
        let p = plan(&view, &[], &cfg, true, 2, &[], None);
        assert!(p.starts.is_empty(), "{:?}", requests_of(&p));
        assert_eq!(p.state, EngineWord::Waiting);
        assert_eq!(
            p.reason,
            format!("{}; the intake of R2, R3 waits until then", quote.waits())
        );
    }
    view.requests_open = (2..=9).map(|n| format!("R{n}")).collect();
    let p = plan(&view, &[], &cfg, true, 2, &[], None);
    assert!(
        p.reason
            .ends_with("; the intake of R2, R3, R4, R5, R6, R7 and 2 more waits until then"),
        "{}",
        p.reason
    );
    view.quote.as_mut().unwrap().held = false;
    let p = plan(&view, &[], &cfg, true, 2, &[], None);
    assert_eq!(requests_of(&p), [(StepKind::Slices, None)]);
}

/// Engine §4.4 (E3): a usage limit lifts at the reset its own text names, when it lies ahead (8 days at most) and a
/// full Claude quota window corroborates it; else, for a hit an error result reported, at the latest reset of a full
/// Claude quota window; else, unbacked, at the reset the text names or after the wait (30 minutes by default), 6 hours
/// ahead at most.
#[test]
fn a_usage_limit_lifts_at_the_reset_it_names_else_a_full_window_else_the_wait() {
    use caster_contracts::economy::{Usage, Window};
    use caster_engine::{LIMIT_WAIT, LimitBacking, limit_reset};
    let now = Utc::now();
    let mins = chrono::Duration::minutes;
    let hours = chrono::Duration::hours;
    let unbacked = |t| (t, LimitBacking::Unbacked);
    assert_eq!(LIMIT_WAIT, Duration::from_secs(30 * 60));
    assert_eq!(limit_reset(None, &[], now, LIMIT_WAIT, true), unbacked(now + mins(30)));
    assert_eq!(
        limit_reset(None, &[], now, Duration::from_secs(10 * 3600), true),
        unbacked(now + hours(6)),
        "an unbacked wait is capped at 6 hours too"
    );
    assert_eq!(
        limit_reset(Some(now + mins(90)), &[], now, LIMIT_WAIT, true),
        unbacked(now + mins(90))
    );
    assert_eq!(
        limit_reset(Some(now + chrono::Duration::days(3)), &[], now, LIMIT_WAIT, true),
        unbacked(now + hours(6)),
        "a reset only the text names is capped at 6 hours"
    );
    assert_eq!(
        limit_reset(Some(now - mins(1)), &[], now, LIMIT_WAIT, true),
        unbacked(now + mins(30)),
        "a reset in the past is not believed"
    );
    assert_eq!(
        limit_reset(Some(now + chrono::Duration::days(9)), &[], now, LIMIT_WAIT, true),
        unbacked(now + mins(30)),
        "nor one more than 8 days ahead"
    );
    let window = |used: f64, resets: chrono::DateTime<Utc>| {
        let mut w = Window::default();
        w.used = used;
        w.resets = Some(resets);
        w
    };
    let mut claude = Usage::default();
    claude.provider = "claude".into();
    claude.windows = vec![
        window(100.0, now + mins(120)),
        window(40.0, now + chrono::Duration::days(3)),
    ];
    let mut other = Usage::default();
    other.provider = "kimi".into();
    other.windows = vec![window(100.0, now + mins(600))];
    let usage = [claude.clone(), other];
    assert_eq!(
        limit_reset(None, &usage, now, LIMIT_WAIT, true),
        (now + mins(120), LimitBacking::Window)
    );
    assert_eq!(
        limit_reset(Some(now + mins(45)), &usage, now, LIMIT_WAIT, true),
        (now + mins(120), LimitBacking::Window),
        "a text no full window corroborates gives way to the full window, for an error result's hit"
    );
    assert_eq!(
        limit_reset(Some(now + mins(130)), &usage, now, LIMIT_WAIT, true),
        (now + mins(130), LimitBacking::Said),
        "a text a full window corroborates (within 15 minutes) comes first"
    );
    assert_eq!(
        limit_reset(Some(now + mins(130)), &usage, now, LIMIT_WAIT, false),
        (now + mins(130), LimitBacking::Said),
        "rule 1 backs any hit"
    );
    assert_eq!(
        limit_reset(
            Some(now + chrono::Duration::days(3) + mins(10)),
            &usage,
            now,
            LIMIT_WAIT,
            true
        ),
        (now + mins(120), LimitBacking::Window),
        "a window that is not full corroborates nothing"
    );
    assert_eq!(
        limit_reset(Some(now + mins(605)), &usage, now, LIMIT_WAIT, true),
        (now + mins(120), LimitBacking::Window),
        "only a Claude window corroborates"
    );
    // B2: a hit no error result reported takes no full window's reset, even with a window full: it is capped.
    assert_eq!(
        limit_reset(None, &usage, now, LIMIT_WAIT, false),
        unbacked(now + mins(30))
    );
    let mut weekly = claude.clone();
    weekly.windows = vec![window(100.0, now + chrono::Duration::days(6))];
    assert_eq!(
        limit_reset(None, std::slice::from_ref(&weekly), now, LIMIT_WAIT, true),
        (now + chrono::Duration::days(6), LimitBacking::Window)
    );
    assert_eq!(
        limit_reset(Some(now + chrono::Duration::days(5)), &[weekly], now, LIMIT_WAIT, false),
        unbacked(now + hours(6)),
        "a forged far reset with the week's window full holds 6 hours at most"
    );
    claude.windows[0].used = 80.0;
    assert_eq!(
        limit_reset(None, std::slice::from_ref(&claude), now, Duration::from_secs(5), true),
        unbacked(now + chrono::Duration::seconds(5)),
        "no full window: the wait, unbacked"
    );
    assert_eq!(
        limit_reset(Some(now + mins(125)), &[claude], now, LIMIT_WAIT, true),
        unbacked(now + mins(125)),
        "a window at 80% corroborates nothing"
    );
}

/// Engine §4.4 (E3): the hold after a hit is the later of the hold already set and the hit's reset, and an unbacked
/// reset never extends it past 6 hours from now, even through that maximum.
#[test]
fn an_uncorroborated_limit_never_extends_the_hold_past_six_hours() {
    use caster_engine::{LimitBacking, limit_until};
    let now = Utc::now();
    let hours = chrono::Duration::hours;
    let unbacked = LimitBacking::Unbacked;
    assert_eq!(limit_until(None, now + hours(72), unbacked, now), now + hours(6));
    assert_eq!(
        limit_until(Some(now + hours(2)), now + hours(9), unbacked, now),
        now + hours(6)
    );
    assert_eq!(
        limit_until(Some(now + hours(5)), now + hours(1), unbacked, now),
        now + hours(5),
        "a later hold already set stays"
    );
    assert_eq!(
        limit_until(Some(now + hours(48)), now + hours(1), unbacked, now),
        now + hours(48),
        "a backed hold already set is not shortened, nor extended"
    );
    for backed in [LimitBacking::Said, LimitBacking::Window] {
        assert_eq!(
            limit_until(Some(now + hours(1)), now + hours(48), backed, now),
            now + hours(48)
        );
    }
}

/// A config of two specialists, `head` on the `CORE` tracks and `alpha` on the `DOC` tracks, each with its
/// `models` (role, model).
fn team_config(head: &[(&str, &str)], alpha: &[(&str, &str)]) -> caster_contracts::config::ProjectConfig {
    let mut cfg = caster_contracts::config::ProjectConfig::default();
    for (id, track, models) in [("head", "CORE", head), ("alpha", "DOC", alpha)] {
        let mut s = caster_contracts::config::SpecialistSection::default();
        s.slices = vec![format!("{track}*")];
        s.charter = format!("{track}0");
        s.models = models
            .iter()
            .map(|(r, m)| ((*r).to_string(), (*m).to_string()))
            .collect();
        cfg.specialists.insert(id.into(), s);
    }
    cfg
}

/// Specialists §9.2: the slow verdict's opus check reads the model a step would run on, its specialist's
/// `models.<role>` included. A specialist whose lanes run on sonnet launches under a slow verdict where a plain lane
/// waits; a specialist whose reviews run on opus waits where a plain review goes.
#[test]
fn slow_verdict_opus_check_uses_override_model() {
    let mut plain = caster_contracts::config::ProjectConfig::default();
    plain.engine.max_agents = 4;
    assert!(plain.roles.lane.model.contains("opus") && !plain.roles.reviewer.model.contains("opus"));
    let mut team = team_config(&[("reviewer", "opus"), ("planner", "opus")], &[("lane", "sonnet")]);
    team.engine.max_agents = 4;
    let mut slow = TickView::default();
    slow.verdict = Verdict::Slow;
    slow.actions = vec![
        action(ActionKind::Launch, Some("G1-S1"), "briefed"),
        action(ActionKind::Review, Some("CORE1-S1"), "built"),
        action(ActionKind::Review, Some("G1-S2"), "built"),
        action(ActionKind::Launch, Some("DOC1-S1"), "briefed"),
    ];
    assert_eq!(
        kinds_of(&plan(&slow, &[], &plain, true, 2, &[], None)),
        [
            (StepKind::Review, Some("CORE1-S1".into())),
            (StepKind::Review, Some("G1-S2".into()))
        ],
        "no specialist: the roles' models"
    );
    assert_eq!(
        kinds_of(&plan(&slow, &[], &team, true, 2, &[], None)),
        [
            (StepKind::Review, Some("G1-S2".into())),
            (StepKind::Build, Some("DOC1-S1".into()))
        ],
        "the specialists' models"
    );
    // The plan step has no slice, so no specialist: the role's sonnet planner starts, whatever a specialist names
    // for the planner.
    assert_eq!(team.roles.planner.model, "sonnet");
    slow.actions.clear();
    slow.plan_empty = true;
    assert_eq!(
        kinds_of(&plan(&slow, &[], &team, true, 2, &[], None)),
        [(StepKind::Plan, None)]
    );
}

/// Specialists §9.2: a step's agent records the specialist whose slice it serves, resolved from the trusted
/// config by the slice ID, and runs on that specialist's model; a slice no specialist claims records none and runs
/// on the role's model.
#[test]
fn step_agent_records_specialist_of_slice_track() {
    let project = Project::new();
    project.team("lane = \"alpha-lane-model\"");
    for (id, file) in [("DOC1-S1", "src/doc.txt"), (S1, "src/a.txt")] {
        project.briefed(id, &format!("Add {file}"), file);
    }
    project.push();
    let script = Script {
        steps: vec![
            hanging_build("DOC1-S1").steps[0].clone(),
            hanging_build(S1).steps[0].clone(),
        ],
        ..Script::default()
    };
    let (mut engine, calls) = engine_with(&project, script);
    let _guard = engine.open().unwrap();
    let running = |id: &str| {
        files::read_steps(&project.ops())
            .into_iter()
            .find(|s| s.kind == StepKind::Build && s.slice.as_deref() == Some(id) && s.state == StepState::Running)
    };
    for _ in 0..6 {
        if running("DOC1-S1").is_some() && running(S1).is_some() {
            break;
        }
        engine.tick().unwrap();
    }
    let doc = running("DOC1-S1").unwrap_or_else(|| panic!("{:#?}", step_states(&project)));
    let plain = running(S1).unwrap_or_else(|| panic!("{:#?}", step_states(&project)));
    let (doc, plain) = (doc.agent.unwrap(), plain.agent.unwrap());
    assert_eq!(
        (doc.specialist.as_deref(), doc.model.as_str()),
        (Some("alpha"), "alpha-lane-model")
    );
    let lane = caster_contracts::config::ProjectConfig::default().roles.lane.model;
    assert_eq!(
        (plain.specialist.as_deref(), plain.model.as_str()),
        (None, lane.as_str())
    );
    assert_eq!(
        calls
            .lock()
            .unwrap()
            .iter()
            .filter(|c| matches!(c, Call::Start { .. }))
            .count(),
        2
    );
    engine.shutdown("test over").unwrap();
}

/// Specialists §9.2: at engine start, every specialist contract (`<kind>-<id>-<rev8>.md`) that no step that may
/// still run or resume names is removed: a step waiting on the owner, held by a usage limit or cancelled and
/// resumable keeps the file its kind, specialist and rev name; a done, failed or cancelled-for-good step does not,
/// nor does another rev of the same pair. The plain contracts and other files stay.
#[test]
fn stale_contract_revisions_are_pruned_at_engine_start() {
    let project = Project::new();
    let ops = project.ops();
    let dir = files::dir(&ops).join("contracts");
    std::fs::create_dir_all(&dir).unwrap();
    let record = |seq: u32, kind: StepKind, state: StepState, resumable: bool, rev: &str| {
        let mut r = running_agent(&format!("20260101-{seq:04}-{}-DOC1-S1", kind.as_str()), kind, "DOC1-S1");
        r.state = state;
        r.resumable = resumable;
        let a = r.agent.as_mut().unwrap();
        a.specialist = Some("alpha".into());
        a.contract_rev = Some(rev.into());
        store::write_step(&ops, &r).unwrap();
    };
    record(1, StepKind::Build, StepState::WaitingOwner, false, "11111111");
    record(2, StepKind::Review, StepState::Limited, false, "22222222");
    record(3, StepKind::Fix, StepState::Cancelled, true, "33333333");
    record(4, StepKind::Decide, StepState::Cancelled, false, "44444444");
    record(5, StepKind::Brief, StepState::Done, false, "55555555");
    record(6, StepKind::Plan, StepState::Failed, false, "66666666");
    let kept = [
        "build-alpha-11111111.md",
        "review-alpha-22222222.md",
        "fix-alpha-33333333.md",
        "build.md",
        "notes.txt",
        "build-alpha-0123.md",
    ];
    let pruned = [
        "build-alpha-aaaaaaaa.md",
        "decide-alpha-44444444.md",
        "brief-alpha-55555555.md",
        "plan-alpha-66666666.md",
        "review-gone-22222222.md",
    ];
    for name in kept.iter().chain(&pruned) {
        std::fs::write(dir.join(name), "x").unwrap();
    }
    let (mut engine, _calls) = engine_with(&project, Script::default());
    let _guard = engine.open().unwrap();
    let mut left: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    left.sort();
    let mut want: Vec<String> = kept.iter().map(|s| s.to_string()).collect();
    want.sort();
    assert_eq!(left, want);
    engine.shutdown("test over").unwrap();
}

/// A build of `id` that ends at its first poll with nothing applied, echoing its contract nonce when asked unless
/// `no_echo`.
fn quick_build(id: &str, no_echo: bool) -> ScriptStep {
    ScriptStep {
        kind: StepKind::Build,
        slice: Some(id.into()),
        no_echo,
        ..ScriptStep::default()
    }
}

/// The build steps of `id`, oldest first.
fn builds_of(project: &Project, id: &str) -> Vec<StepRecord> {
    files::read_steps(&project.ops())
        .into_iter()
        .filter(|s| s.kind == StepKind::Build && s.slice.as_deref() == Some(id))
        .collect()
}

/// Ticks until `ok`, at most 12 ticks.
fn ticks_until(engine: &mut Engine, project: &Project, what: &str, mut ok: impl FnMut() -> bool) {
    for _ in 0..12 {
        if ok() {
            return;
        }
        engine.tick().unwrap();
    }
    assert!(ok(), "{what}: {:#?}", step_states(project));
}

/// The owner's questions whose title names `id`'s pause.
fn pause_questions(project: &Project, id: &str) -> Vec<caster_contracts::owner::Question> {
    caster_state::tick_view(&project.ctx())
        .unwrap()
        .questions
        .into_iter()
        .filter(|q| q.title.contains(&format!("`{id}` is paused")))
        .collect()
}

/// Specialists §9.2 (SP2.c): a specialist's step asked for its contract nonce that does not echo it fails with its
/// output unapplied, and pauses its specialist with an owner question that says why and how to resume: the engine
/// starts no further step of that specialist (its retry, its other slices), across a restart too, while the other
/// specialist and a slice of no specialist go on. No agent can lift the pause: only the owner's answer does, and
/// the next step is asked for the nonce again.
#[test]
fn specialist_pauses_without_nonce_echo() {
    const DOC: &str = "DOC1-S1";
    const DOC2: &str = "DOC1-S2";
    const CORE: &str = "CORE1-S1";
    let project = Project::new();
    // The failed build's lane stays open (its slice building): room for alpha's next one (specialists §9.4).
    project.team_with("", 2);
    project.configure("\n[engine]\nmax_agents = 4\n");
    project.briefed(DOC, "Add the guide", "src/doc.txt");
    project.push();
    let script = Script {
        steps: vec![
            quick_build(DOC, true),
            hanging_build(CORE).steps[0].clone(),
            hanging_build(S1).steps[0].clone(),
            hanging_build(DOC2).steps[0].clone(),
        ],
        claude_version: Some("2.1.0".into()),
        ..Script::default()
    };
    let (mut engine, _calls) = engine_with(&project, script.clone());
    let guard = engine.open().unwrap();
    ticks_until(&mut engine, &project, "the build ends", || {
        builds_of(&project, DOC)
            .first()
            .is_some_and(|s| s.state == StepState::Failed)
    });
    let failed = builds_of(&project, DOC).remove(0);
    let agent = failed.agent.clone().unwrap();
    assert_eq!(
        (agent.echo, agent.claude_version.as_deref()),
        (Some(EchoCheck::Missing), Some("2.1.0"))
    );
    assert!(
        failed
            .error
            .as_deref()
            .unwrap_or_default()
            .contains("contract nonce was not echoed"),
        "{failed:#?}"
    );
    let state = files::read_state(&project.ops()).unwrap();
    assert_eq!(state.paused_specialists.len(), 1, "{state:#?}");
    let paused = state.paused_specialists[0].clone();
    assert_eq!(
        (
            paused.specialist.as_str(),
            paused.step.as_str(),
            paused.claude_version.as_deref()
        ),
        ("alpha", failed.step.as_str(), Some("2.1.0"))
    );
    let n = paused.question.expect("the engine asked the owner");
    let asked = pause_questions(&project, "alpha");
    assert_eq!(asked.len(), 1, "{asked:#?}");
    assert_eq!(asked[0].n, n);
    assert!(asked[0].is_open());
    for part in ["answer anything to let its steps start again", failed.step.as_str()] {
        assert!(
            asked[0].question.to_lowercase().contains(&part.to_lowercase()),
            "{part}: {:#?}",
            asked[0]
        );
    }

    // The other specialist and a slice of no specialist go on; alpha's retry and its new slice do not start.
    for (id, file) in [(CORE, "src/core.txt"), (S1, "src/a.txt"), (DOC2, "src/doc2.txt")] {
        project.briefed(id, &format!("Add {file}"), file);
    }
    project.push();
    ticks_until(&mut engine, &project, "the others build", || {
        [CORE, S1]
            .iter()
            .all(|id| builds_of(&project, id).iter().any(|s| s.state == StepState::Running))
    });
    for _ in 0..3 {
        engine.tick().unwrap();
    }
    assert_eq!(builds_of(&project, DOC).len(), 1, "{:#?}", step_states(&project));
    assert!(builds_of(&project, DOC2).is_empty(), "{:#?}", step_states(&project));
    let (_, reason) = engine.state();
    assert!(
        reason.contains("specialist `alpha` is paused") && reason.contains(&format!("answer Q{n}")),
        "{reason}"
    );
    assert_eq!(pause_questions(&project, "alpha").len(), 1, "asked once");

    // An agent cannot answer the question, so the pause stays.
    let agent_ctx = caster::context_in(
        project.root(),
        project.env_with(&[("CASTER_ENGINE", "1"), ("CASTER_ROLE", "lane")]),
    )
    .unwrap();
    let refused = caster::registry().run_json(&agent_ctx, "ask.answer", json!({"n": n, "text": "go on"}));
    assert!(refused.is_err(), "an agent answers no question");
    engine.tick().unwrap();
    assert!(pause_questions(&project, "alpha")[0].is_open());
    assert_eq!(files::read_state(&project.ops()).unwrap().paused_specialists.len(), 1);

    // A restart keeps the pause.
    engine.shutdown("stopped by the owner").unwrap();
    drop(guard);
    let (mut engine, _calls) = engine_with(&project, script);
    let _guard = engine.open().unwrap();
    for _ in 0..3 {
        engine.tick().unwrap();
    }
    assert_eq!(builds_of(&project, DOC).len(), 1, "{:#?}", step_states(&project));
    assert_eq!(files::read_state(&project.ops()).unwrap().paused_specialists.len(), 1);

    // The owner's answer lifts it: alpha's steps start again, the next one asked for the nonce again.
    project.op("ask.answer", json!({"n": n, "text": "Checked: go on"}));
    ticks_until(&mut engine, &project, "alpha starts again", || {
        !builds_of(&project, DOC2).is_empty()
    });
    assert!(files::read_state(&project.ops()).unwrap().paused_specialists.is_empty());
    let next = builds_of(&project, DOC2).remove(0);
    assert_eq!(
        next.agent.unwrap().echo,
        Some(EchoCheck::Asked),
        "an answer does not confirm the version"
    );
    engine.shutdown("test over").unwrap();
}

/// Specialists §9.2 (SP2.c): a specialist's step that echoes its contract nonce goes on as any step does, and the
/// Claude Code version it started on becomes its specialist's confirmed one: no pause, no question.
#[test]
fn specialist_continues_when_nonce_echoed() {
    const DOC: &str = "DOC1-S1";
    let project = Project::new();
    project.team("");
    project.briefed(DOC, "Add the guide", "src/doc.txt");
    project.push();
    let mut script = build_and_review(DOC, "src/doc.txt");
    script.claude_version = Some("2.1.0".into());
    let (mut engine, _calls) = engine_with(&project, script);
    let _guard = engine.open().unwrap();
    ticks_until(&mut engine, &project, "the build ends", || {
        builds_of(&project, DOC).first().is_some_and(|s| s.state.is_final())
    });
    let build = builds_of(&project, DOC).remove(0);
    assert_eq!(build.state, StepState::Done, "{build:#?}");
    assert_eq!(build.agent.clone().unwrap().echo, Some(EchoCheck::Echoed));
    let state = files::read_state(&project.ops()).unwrap();
    assert!(state.paused_specialists.is_empty(), "{state:#?}");
    assert_eq!(state.confirmed_contracts.len(), 1, "{state:#?}");
    let c = &state.confirmed_contracts[0];
    assert_eq!(
        (c.specialist.as_str(), c.claude_version.as_str(), c.step.as_str()),
        ("alpha", "2.1.0", build.step.as_str())
    );
    assert!(pause_questions(&project, "alpha").is_empty());
    // Its review, on the same version, is not asked.
    ticks_until(&mut engine, &project, "the review ends", || {
        files::read_steps(&project.ops())
            .iter()
            .any(|s| s.kind == StepKind::Review && s.state.is_final())
    });
    let review = files::read_steps(&project.ops())
        .into_iter()
        .find(|s| s.kind == StepKind::Review)
        .unwrap();
    assert_eq!((review.state, review.agent.unwrap().echo), (StepState::Done, None));
    engine.shutdown("test over").unwrap();
}

/// Specialists §9.2, through the scripted fake: a specialist's structured step (a brief) asked for its contract
/// nonce echoes in its output's `contract_nonce` field and its output, the field dropped, is applied as a `claude -p`
/// run's: the brief is committed and the version confirmed. Told not to echo, the step fails unapplied and pauses its
/// specialist.
#[test]
fn scripted_structured_step_echoes_in_its_nonce_field() {
    const DOC: &str = "DOC1-S1";
    for no_echo in [false, true] {
        let project = Project::new();
        project.team("");
        project.plan_slice(DOC, "Add the guide");
        project.push();
        let step = ScriptStep {
            kind: StepKind::Brief,
            slice: Some(DOC.into()),
            structured: Some(json!({"brief": brief(DOC, "Add the guide", "src/doc.txt")})),
            no_echo,
            ..ScriptStep::default()
        };
        let (mut engine, _calls) = engine_with(
            &project,
            Script {
                steps: vec![step],
                claude_version: Some("2.1.0".into()),
                ..Script::default()
            },
        );
        let _guard = engine.open().unwrap();
        let brief_step = || {
            files::read_steps(&project.ops())
                .into_iter()
                .find(|s| s.kind == StepKind::Brief && s.state.is_final())
        };
        ticks_until(&mut engine, &project, "the brief ends", || brief_step().is_some());
        let done = brief_step().unwrap();
        let state = files::read_state(&project.ops()).unwrap();
        let log = project.git(&["log", "--format=%s", "main"]);
        if no_echo {
            assert_eq!(done.state, StepState::Failed, "{done:#?}");
            assert_eq!(done.agent.unwrap().echo, Some(EchoCheck::Missing));
            assert!(!log.contains(DOC), "nothing applied: {log}");
            assert_eq!(state.paused_specialists.len(), 1, "{state:#?}");
        } else {
            assert_eq!(done.state, StepState::Done, "{done:#?}");
            assert!(done.result.contains("lint clean, committed"), "{}", done.result);
            assert_eq!(done.agent.unwrap().echo, Some(EchoCheck::Echoed));
            let shown = project.op("brief.show", json!({"id": DOC})).to_string();
            assert!(
                shown.contains("src/doc.txt") && !shown.contains("contract_nonce"),
                "{shown}"
            );
            assert!(state.paused_specialists.is_empty(), "{state:#?}");
            assert_eq!(state.confirmed_contracts.len(), 1, "{state:#?}");
        }
        engine.shutdown("test over").unwrap();
    }
}

/// Specialists §9.2 (SP2.c): the echo is asked only of a specialist's first step after the Claude Code version its
/// contract was confirmed on changes; on the same version it is not. An unknown version is asked every time and is
/// never recorded as confirmed; the other specialist's first step follows its own record, and a step of no
/// specialist is never asked.
#[test]
fn nonce_not_demanded_when_claude_version_unchanged() {
    let project = Project::new();
    // Lanes that never report stay open: room for all of them, alpha's own cap (specialists §9.4) included.
    project.team_with("", 8);
    let toml = project.root().join("caster.toml");
    let text = std::fs::read_to_string(&toml).unwrap();
    std::fs::write(&toml, text.replacen("[lane]\n", "[lane]\nmax_parallel = 8\n", 1)).unwrap();
    project.git(&["commit", "-qam", "Owner 2026-01-01: more lanes\n\nCaster-Stage: owner"]);
    project.push();
    let ids = ["DOC1-S1", "DOC1-S2", "DOC1-S3", "DOC1-S4", "DOC1-S5", "CORE1-S1", S1];
    let agents = ScriptedAgents::new(Script {
        steps: ids.iter().map(|id| quick_build(id, false)).collect(),
        claude_version: Some("2.1.0".into()),
        ..Script::default()
    });
    let version = agents.claude_version_handle();
    let mut engine = project.engine(Box::new(agents));
    let _guard = engine.open().unwrap();
    let asked = |engine: &mut Engine, id: &str, on: Option<&str>| {
        *version.lock().unwrap() = on.map(str::to_string);
        project.briefed(id, "Add a file", &format!("src/{id}.txt"));
        project.push();
        ticks_until(engine, &project, id, || {
            builds_of(&project, id).first().is_some_and(|s| s.state.is_final())
        });
        let build = builds_of(&project, id).remove(0);
        assert_eq!(build.state, StepState::Done, "{build:#?}");
        let agent = build.agent.unwrap();
        assert_eq!(agent.claude_version.as_deref(), on.filter(|_| !id.starts_with("G1")));
        agent.echo.is_some()
    };
    let confirmed = || {
        files::read_state(&project.ops())
            .unwrap()
            .confirmed_contracts
            .into_iter()
            .map(|c| (c.specialist, c.claude_version))
            .collect::<Vec<_>>()
    };
    let alpha_on = |v: &str| vec![("alpha".to_string(), v.to_string())];
    assert!(asked(&mut engine, "DOC1-S1", Some("2.1.0")), "nothing confirmed yet");
    assert_eq!(confirmed(), alpha_on("2.1.0"));
    assert!(
        !asked(&mut engine, "DOC1-S2", Some("2.1.0")),
        "the version is unchanged"
    );
    assert!(asked(&mut engine, "DOC1-S3", Some("2.2.0")), "the version changed");
    assert_eq!(confirmed(), alpha_on("2.2.0"));
    assert!(asked(&mut engine, "DOC1-S4", None), "an unknown version is asked");
    assert!(asked(&mut engine, "DOC1-S5", None), "every time");
    assert_eq!(confirmed(), alpha_on("2.2.0"), "an unknown version is never confirmed");
    assert!(
        asked(&mut engine, "CORE1-S1", Some("2.2.0")),
        "the head's own first step"
    );
    assert!(
        !asked(&mut engine, S1, Some("2.3.0")),
        "a step of no specialist is never asked"
    );
    engine.shutdown("test over").unwrap();
}

/// A build of `id` that runs until the test ends.
fn hanging(id: &str) -> ScriptStep {
    hanging_build(id).steps[0].clone()
}

/// R-SPEC-05, specialists §9.4: a specialist the owner holds gets no agent step (no launch of its briefed slice)
/// while its reviewed slice still merges, the Head and a slice of no specialist go on, and the engine's reason says
/// who holds it and how to lift it; its go lets its launch start, and a hold on all work never lifts it.
#[test]
fn held_specialist_gets_no_agent_step_but_merges() {
    const DOC: &str = "DOC1-S1";
    const DOC2: &str = "DOC1-S2";
    const CORE: &str = "CORE1-S1";
    let project = Project::new();
    project.team("");
    project.configure("\n[engine]\nmax_agents = 4\n");
    reviewed_by_hand(&project, DOC, "src/doc.txt");
    for (id, file) in [(DOC2, "src/doc2.txt"), (CORE, "src/core.txt"), (S1, "src/a.txt")] {
        project.briefed(id, &format!("Add {file}"), file);
    }
    project.push();
    let held = project.op("hold", json!({"specialist": "Ana", "reason": "off track"}));
    assert_eq!(held["act"]["specialist"], "alpha");
    let script = Script {
        steps: vec![hanging(CORE), hanging(S1), hanging(DOC2)],
        ..Script::default()
    };
    let (mut engine, calls) = engine_with(&project, script);
    let _guard = engine.open().unwrap();
    ticks_until(&mut engine, &project, "the merge and the others' builds", || {
        project.kinds().iter().any(|k| k == "merged")
            && [CORE, S1]
                .iter()
                .all(|id| builds_of(&project, id).iter().any(|s| s.state == StepState::Running))
    });
    for _ in 0..3 {
        engine.tick().unwrap();
    }
    assert!(builds_of(&project, DOC2).is_empty(), "{:#?}", step_states(&project));
    assert!(
        !calls
            .lock()
            .unwrap()
            .iter()
            .any(|c| matches!(c, Call::Start { slice: Some(s), .. } if s == DOC2)),
        "no agent step of alpha's started"
    );
    let (_, reason) = engine.state();
    assert!(
        reason.contains("the owner holds specialist `alpha` (off track): `caster go alpha` lets its steps start again"),
        "{reason}"
    );

    // A hold on all work and its go leave alpha held.
    project.op("hold", json!({}));
    engine.tick().unwrap();
    project.op("go", json!({}));
    for _ in 0..3 {
        engine.tick().unwrap();
    }
    assert!(builds_of(&project, DOC2).is_empty(), "{:#?}", step_states(&project));

    // Alpha's go lets its launch start.
    project.op("go", json!({"specialist": "alpha"}));
    ticks_until(&mut engine, &project, "alpha's build starts", || {
        builds_of(&project, DOC2).iter().any(|s| s.state == StepState::Running)
    });
    let (_, reason) = engine.state();
    assert!(!reason.contains("holds specialist"), "{reason}");
    engine.shutdown("test over").unwrap();
}

/// R-SPEC-05 across a restart: a held specialist's step that a stop cancelled, or whose process died while the engine
/// was stopped, is not resumed by the next start, nor by its ticks; the owner's go resumes it in its session, and a
/// step of no specialist is resumed at once.
#[test]
fn held_specialist_step_waits_out_a_restart() {
    const DOC: &str = "DOC1-S1";
    let project = Project::new();
    project.team("");
    project.configure("\n[engine]\nmax_agents = 4\n");
    let ops = project.ops();
    let script = Script {
        steps: vec![hanging(DOC), hanging(S1)],
        ..Script::default()
    };
    for (id, file) in [(DOC, "src/doc.txt"), (S1, "src/a.txt")] {
        project.briefed(id, &format!("Add {file}"), file);
    }
    project.push();
    let (mut engine, _calls) = engine_with(&project, script.clone());
    let guard = engine.open().unwrap();
    ticks_until(&mut engine, &project, "both build", || {
        [DOC, S1]
            .iter()
            .all(|id| builds_of(&project, id).iter().any(|s| s.state == StepState::Running))
    });
    let doc = builds_of(&project, DOC).remove(0).step;
    let s1 = builds_of(&project, S1).remove(0).step;
    engine.shutdown("stopped by the owner").unwrap();
    drop(guard);
    // A step of alpha's whose process died while the engine was stopped.
    let dead = with_agent(
        running_agent("20260101-0009-review-DOC1-S7", StepKind::Review, "DOC1-S7"),
        dead_pid(),
        0,
    );
    store::write_step(&ops, &dead).unwrap();
    project.op("hold", json!({"specialist": "alpha"}));

    let (mut engine, calls) = engine_with(&project, script.clone());
    let guard = engine.open().unwrap();
    let resumes = |calls: &Arc<Mutex<Vec<Call>>>| -> Vec<String> {
        calls
            .lock()
            .unwrap()
            .iter()
            .filter_map(|c| match c {
                Call::Resume { step } => Some(step.clone()),
                _ => None,
            })
            .collect()
    };
    assert_eq!(
        resumes(&calls),
        std::slice::from_ref(&s1),
        "only the step of no specialist resumes"
    );
    let rec = files::read_step(&ops, &doc).unwrap();
    assert_eq!((rec.state, rec.resumable), (StepState::Cancelled, true), "{rec:#?}");
    let rec = files::read_step(&ops, &dead.step).unwrap();
    assert_eq!(
        (rec.state, rec.resumable, rec.recoveries),
        (StepState::Cancelled, true, 1),
        "{rec:#?}"
    );
    assert!(
        rec.error
            .as_deref()
            .unwrap_or_default()
            .contains("holds specialist `alpha`"),
        "{rec:#?}"
    );
    for _ in 0..3 {
        engine.tick().unwrap();
    }
    assert_eq!(
        resumes(&calls),
        std::slice::from_ref(&s1),
        "no tick resumes them while alpha is held"
    );

    // The owner's go: both resume in their sessions, the dead one's recovery already counted.
    project.op("go", json!({"specialist": "alpha"}));
    engine.tick().unwrap();
    let mut got = resumes(&calls);
    got.sort();
    let mut want = vec![s1, doc.clone(), dead.step.clone()];
    want.sort();
    assert_eq!(got, want);
    let rec = files::read_step(&ops, &doc).unwrap();
    assert_eq!((rec.state, rec.resumable, rec.error), (StepState::Running, false, None));
    assert_eq!(files::read_step(&ops, &dead.step).unwrap().recoveries, 1);
    engine.shutdown("test over").unwrap();
    drop(guard);
}

// Jobs (SP11.a, specialists §7.3, engine §3.4): the worker `caster-engine job`, its token, its results and its
// kills, run as the built binary; items are `fake-exec` runs.

const JOB_STEP: &str = "20260101-0001-worktree-G1-S1";

/// The engine binary, copied into `dir`: a leftover worker never locks the build's output.
fn worker_bin(dir: &Path) -> std::path::PathBuf {
    let bin = dir.join(caster::engine::engine_file());
    std::fs::copy(env!("CARGO_BIN_EXE_caster-engine"), &bin).unwrap();
    bin
}

/// The system's environment (never the test runner's whole one), plus `extra`.
fn job_env(extra: &[(&str, &str)]) -> EnvFacts {
    let mut vars: std::collections::BTreeMap<String, String> = caster_testkit::system_env()
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string_lossy().into_owned()))
        .collect();
    for (k, v) in extra {
        vars.insert((*k).to_string(), (*v).to_string());
    }
    EnvFacts::from_vars(vars, false, false)
}

/// Runs `<bin> job --dir <dir>` to its end in `env`, its output on a file beside the job (no pipe a grandchild
/// could hold); returns its exit code and output.
fn run_worker(bin: &Path, dir: &Path, env: &EnvFacts) -> (Option<i32>, String) {
    let out = dir.with_extension("out");
    let status = std::process::Command::new(bin)
        .args(["job", "--dir", &fwd(dir)])
        .env_clear()
        .envs(env.vars.iter())
        .stdin(std::process::Stdio::null())
        .stdout(std::fs::File::create(&out).unwrap())
        .stderr(std::fs::File::create(dir.with_extension("err")).unwrap())
        .status()
        .expect("the worker runs");
    let text = std::fs::read_to_string(&out).unwrap_or_default()
        + &std::fs::read_to_string(dir.with_extension("err")).unwrap_or_default();
    (status.code(), text)
}

/// An item that runs `fake-exec` in `cwd` with `args` (a short stream, then exit 0 unless `--exit` says otherwise),
/// with `SystemRoot` its only inherited variable.
fn fake_item(name: &str, cwd: &Path, args: &[String], timeout_secs: u64) -> JobItem {
    let mut item = JobItem::new(
        name,
        fwd(&caster_testkit::built_bin("fake-exec")),
        fwd(cwd),
        timeout_secs,
    );
    item.argv = args.to_vec();
    item.argv.push("--no-stdin".into());
    item.env = JobEnv::Clear {
        keep: vec!["SystemRoot".into()],
        set: Default::default(),
    };
    item
}

/// An item that writes its pid to `marker` and exits 0: the marker says it ran.
fn marker_item(name: &str, cwd: &Path, marker: &Path) -> JobItem {
    fake_item(name, cwd, &["--pid-file".into(), fwd(marker)], 300)
}

fn job_task(step: &str, items: Vec<JobItem>) -> JobTask {
    JobTask {
        step: step.into(),
        kind: StepKind::Worktree,
        slice: Some(S1.into()),
        items,
        keep_going: false,
        proof: None,
    }
}

/// A result as a worker writes it, for item `n` named `name`, with exit `code`.
fn hand_result(dir: &Path, n: u32, name: &str, code: i32) -> String {
    let text = format!(
        "{{\"n\":{n},\"name\":\"{name}\",\"code\":{code},\"timed_out\":false,\"started_at\":null,\"ended_at\":null}}\n"
    );
    let path = files::job_result_path(dir, n);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, &text).unwrap();
    text
}

/// Whether `pid` (read from a file) has ended, within 60 s.
fn ends_soon(pid_file: &Path) -> bool {
    let pid: u32 = std::fs::read_to_string(pid_file).unwrap().trim().parse().unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline {
        if caster_engine::process_started(pid).is_none() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

/// Waits up to `secs` for `path` to exist.
fn appears(path: &Path, secs: u64) -> bool {
    let deadline = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < deadline {
        if path.exists() && std::fs::metadata(path).is_ok_and(|m| m.len() > 0) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

#[test]
fn job_worker_refuses_without_its_token() {
    let tmp = tempfile::tempdir().unwrap();
    let (ops, work) = (tmp.path().join("ops"), tmp.path().join("work"));
    std::fs::create_dir_all(&work).unwrap();
    let bin = worker_bin(tmp.path());
    let ran = work.join("ran");
    let task = job_task(JOB_STEP, vec![marker_item("mark", &work, &ran)]);
    let (job, nonce) = jobs::create(&ops, &task, Utc::now()).unwrap();
    let dir = files::job_dir(&ops, JOB_STEP);
    assert_eq!(fwd(&dir), job.dir);
    assert_eq!(job.items, 1);
    let refused = |env: &EnvFacts| {
        let (code, text) = run_worker(&bin, &dir, env);
        assert_eq!(code, Some(1), "{text}");
        assert!(text.contains("POLICY_DENIED"), "{text}");
        assert!(!ran.exists(), "nothing ran");
        assert!(!dir.join(files::JOB_RESULTS_DIR).exists(), "no result");
    };

    // No nonce: refused, and the token is spent whatever the verdict.
    refused(&job_env(&[]));
    assert!(!dir.join(files::JOB_TOKEN_FILE).exists());
    // The engine's nonce comes too late now: a token is used once.
    refused(&job_env(&[(jobs::JOB_TOKEN_VAR, &nonce)]));
    // A wrong nonce.
    let now = Utc::now();
    let good = "b2".repeat(16);
    files::write_job_token(&dir, &files::JobToken::new(good.clone(), job.digest.clone(), now)).unwrap();
    refused(&job_env(&[(jobs::JOB_TOKEN_VAR, &"c3".repeat(16))]));
    // The right nonce, but for another job.json than the one the engine wrote.
    files::write_job_token(&dir, &files::JobToken::new(good.clone(), "0".repeat(64), now)).unwrap();
    refused(&job_env(&[(jobs::JOB_TOKEN_VAR, &good)]));
    // An expired token.
    let old = now - chrono::Duration::seconds(files::JOB_TOKEN_TTL_SECS + 5);
    files::write_job_token(&dir, &files::JobToken::new(good.clone(), job.digest.clone(), old)).unwrap();
    refused(&job_env(&[(jobs::JOB_TOKEN_VAR, &good)]));

    // The engine's token for this job: the worker runs its item.
    files::write_job_token(&dir, &files::JobToken::new(good.clone(), job.digest.clone(), now)).unwrap();
    let (code, text) = run_worker(&bin, &dir, &job_env(&[(jobs::JOB_TOKEN_VAR, &good)]));
    assert_eq!(code, Some(0), "{text}");
    assert!(ran.exists(), "{text}");
    assert!(files::job_result_path(&dir, 1).is_file());
    assert!(!dir.join(files::JOB_TOKEN_FILE).exists());
}

#[test]
fn job_worker_runs_only_items_without_result() {
    let tmp = tempfile::tempdir().unwrap();
    let (ops, work) = (tmp.path().join("ops"), tmp.path().join("work"));
    std::fs::create_dir_all(&work).unwrap();
    let bin = worker_bin(tmp.path());
    let marks: Vec<_> = (1..=3).map(|n| work.join(format!("ran-{n}"))).collect();
    let items = ["one", "two", "three"]
        .iter()
        .zip(&marks)
        .map(|(name, m)| marker_item(name, &work, m))
        .collect();
    let (mut job, nonce) = jobs::create(&ops, &job_task(JOB_STEP, items), Utc::now()).unwrap();
    let dir = files::job_dir(&ops, JOB_STEP);
    // An earlier worker finished items 1 and 3.
    let first = hand_result(&dir, 1, "one", 0);
    let third = hand_result(&dir, 3, "three", 0);
    assert_eq!(
        jobs::observe(&ops, JOB_STEP, &mut job, &|_| false),
        JobPoll::Lost,
        "a gone worker with an item left is lost, not done"
    );
    assert_eq!(job.done, 2);

    let (code, text) = run_worker(&bin, &dir, &job_env(&[(jobs::JOB_TOKEN_VAR, &nonce)]));
    assert_eq!(code, Some(0), "{text}");
    assert!(text.contains("ran [2], had a result [1, 3]"), "{text}");
    assert_eq!(
        marks.iter().map(|m| m.exists()).collect::<Vec<_>>(),
        [false, true, false]
    );
    let read = |n: u32| std::fs::read_to_string(files::job_result_path(&dir, n)).unwrap();
    assert_eq!((read(1), read(3)), (first, third), "a result is never rewritten");
    let second: ItemResult = serde_json::from_str(&read(2)).unwrap();
    assert_eq!((second.n, second.name.as_str(), second.code), (2, "two", Some(0)));
    assert!(second.ok() && second.started_at.is_some() && second.ended_at.is_some());
    match jobs::observe(&ops, JOB_STEP, &mut job, &|_| false) {
        JobPoll::Ended(end) => {
            assert!(end.ok, "{:?}", end.error);
            assert_eq!(end.results.len(), 3);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(job.done, 3);

    // A job that stops at its first failure: a worker started again after item 1 failed runs nothing more.
    let step = "20260101-0002-worktree-G1-S1";
    let marks: Vec<_> = (1..=2).map(|n| work.join(format!("again-{n}"))).collect();
    let items = vec![
        marker_item("first", &work, &marks[0]),
        marker_item("second", &work, &marks[1]),
    ];
    let (mut job, nonce) = jobs::create(&ops, &job_task(step, items), Utc::now()).unwrap();
    let dir = files::job_dir(&ops, step);
    hand_result(&dir, 1, "first", 1);
    let (code, text) = run_worker(&bin, &dir, &job_env(&[(jobs::JOB_TOKEN_VAR, &nonce)]));
    assert_eq!(code, Some(0), "{text}");
    assert!(text.contains("stopped at item 1"), "{text}");
    assert!(!marks[0].exists() && !marks[1].exists());
    match jobs::observe(&ops, step, &mut job, &|_| true) {
        JobPoll::Ended(end) => {
            assert!(!end.ok);
            let error = end.error.unwrap();
            assert!(error.starts_with("job item 1 of 2 (first) failed (exit 1)"), "{error}");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn job_item_timeout_kills_its_tree() {
    let tmp = tempfile::tempdir().unwrap();
    let (ops, work) = (tmp.path().join("ops"), tmp.path().join("work"));
    std::fs::create_dir_all(&work).unwrap();
    let bin = worker_bin(tmp.path());
    let (pid, child, after) = (work.join("pid"), work.join("child"), work.join("after"));
    // The item spawns a sleeping child, then streams a line every ten minutes; its timeout is 2 s.
    let slow = fake_item(
        "slow",
        &work,
        &[
            "--pid-file".into(),
            fwd(&pid),
            "--child-pid-file".into(),
            fwd(&child),
            "--delay-ms".into(),
            "600000".into(),
        ],
        2,
    );
    let items = vec![slow, marker_item("after", &work, &after)];
    let (mut job, nonce) = jobs::create(&ops, &job_task(JOB_STEP, items), Utc::now()).unwrap();
    let dir = files::job_dir(&ops, JOB_STEP);
    let t0 = Instant::now();
    let (code, text) = run_worker(&bin, &dir, &job_env(&[(jobs::JOB_TOKEN_VAR, &nonce)]));
    assert_eq!(code, Some(0), "{text}");
    assert!(t0.elapsed() < Duration::from_secs(300), "the timeout cut the item");
    assert!(ends_soon(&pid), "the item was killed");
    assert!(ends_soon(&child), "and the child it started");
    assert!(!after.exists(), "the job stopped at the item that timed out");
    assert!(!dir.join(files::JOB_RUNNING_FILE).exists());
    match jobs::observe(&ops, JOB_STEP, &mut job, &|_| false) {
        JobPoll::Ended(end) => {
            assert!(!end.ok);
            assert!(end.results[0].timed_out && end.results[0].code.is_none());
            assert!(end.error.unwrap().contains("(slow) failed (timed out)"));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn job_results_are_written_create_new() {
    let project = Project::new();
    let ctx = project.ctx();
    let ops = project.ops();
    let work = project.repo.scratch().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let mut runner = ProcessJobs::new(worker_bin(project.repo.scratch()));
    let dir = files::job_dir(&ops, JOB_STEP);
    // Item 1 writes its pid where its own result goes; the worker publishes create-new, so that file stays, and
    // the engine reads it as a malformed result: a failure, never a pass. Item 2 still runs (it did not fail).
    let squatter = fake_item(
        "squat",
        &work,
        &["--pid-file".into(), fwd(&files::job_result_path(&dir, 1))],
        300,
    );
    let after = work.join("after");
    let task = job_task(JOB_STEP, vec![squatter, marker_item("after", &work, &after)]);
    let job = runner.start(&ctx, &task).unwrap();
    assert!(job.pid.is_some() && job.pid_started.is_some(), "{job:?}");
    assert_eq!((job.items, job.done), (2, 0));
    let mut rec = StepRecord::default();
    rec.step = JOB_STEP.into();
    rec.kind = StepKind::Worktree;
    rec.job = Some(job);
    let deadline = Instant::now() + Duration::from_secs(300);
    let end = loop {
        match runner.poll(&ctx, &mut rec) {
            JobPoll::Ended(end) => break end,
            JobPoll::Running => {}
            JobPoll::Lost => panic!(
                "lost: {}",
                std::fs::read_to_string(dir.join(jobs::WORKER_LOG)).unwrap_or_default()
            ),
        }
        assert!(Instant::now() < deadline, "the job did not end");
        std::thread::sleep(Duration::from_millis(100));
    };
    assert!(!end.ok);
    assert_eq!(end.error.as_deref(), Some("results/1.json is malformed"));
    let squatted = std::fs::read_to_string(files::job_result_path(&dir, 1)).unwrap();
    assert!(squatted.trim().parse::<u32>().is_ok(), "never rewritten: {squatted}");
    assert!(after.exists());
    let second: ItemResult =
        serde_json::from_str(&std::fs::read_to_string(files::job_result_path(&dir, 2)).unwrap()).unwrap();
    assert!(second.ok());
    assert!(!runner.alive(rec.job.as_ref().unwrap()), "the worker ended");
    assert!(
        std::fs::read_dir(dir.join("tmp")).unwrap().next().is_none(),
        "no unpublished result is left"
    );
    // A second start for the same step is refused: the engine starts a job only in a directory it makes.
    let err = runner.start(&ctx, &task).unwrap_err();
    assert_eq!(err.code, ErrorCode::TxnConflict, "{}", err.message);
}

#[test]
fn job_results_are_read_only_from_the_engines_own_job_dir() {
    let tmp = tempfile::tempdir().unwrap();
    let (ops, work) = (tmp.path().join("ops"), tmp.path().join("work"));
    std::fs::create_dir_all(&work).unwrap();
    let task = job_task(JOB_STEP, vec![marker_item("one", &work, &work.join("m"))]);
    let (job, _) = jobs::create(&ops, &task, Utc::now()).unwrap();
    let dir = files::job_dir(&ops, JOB_STEP);
    hand_result(&dir, 1, "one", 0);
    let ended_ok =
        |job: &mut StepJob| matches!(jobs::observe(&ops, JOB_STEP, job, &|_| false), JobPoll::Ended(e) if e.ok);
    let failed_with = |job: &mut StepJob, want: &str| match jobs::observe(&ops, JOB_STEP, job, &|_| false) {
        JobPoll::Ended(end) => {
            let error = end.error.unwrap_or_default();
            assert!(!end.ok && error.contains(want), "{error}");
        }
        other => panic!("{other:?}"),
    };
    assert!(ended_ok(&mut job.clone()));

    // A record that points elsewhere.
    let mut moved = job.clone();
    moved.dir = fwd(&work);
    failed_with(&mut moved, "not one the engine made");
    // A result of another item's name, an extra file, or a result for an item the job does not have.
    hand_result(&dir, 1, "two", 0);
    failed_with(&mut job.clone(), "is not item 1's result");
    hand_result(&dir, 1, "one", 0);
    for extra in ["01.json", "2.json", "notes.txt"] {
        let path = dir.join(files::JOB_RESULTS_DIR).join(extra);
        std::fs::write(&path, "{}").unwrap();
        failed_with(&mut job.clone(), "is not a result of this job");
        std::fs::remove_file(&path).unwrap();
    }
    // A result that says it passed is not a result.
    let path = files::job_result_path(&dir, 1);
    std::fs::write(&path, r#"{"n":1,"name":"one","code":1,"timed_out":false,"ok":true}"#).unwrap();
    failed_with(&mut job.clone(), "results/1.json is malformed");
    hand_result(&dir, 1, "one", 0);
    assert!(ended_ok(&mut job.clone()));
    // job.json changed after the engine wrote it.
    let spec = dir.join(files::JOB_FILE);
    let text = std::fs::read_to_string(&spec).unwrap();
    std::fs::write(&spec, text.replace("\"one\"", "\"uno\"")).unwrap();
    failed_with(&mut job.clone(), "changed since the engine wrote it");
}

#[test]
fn job_cancel_kills_the_worker_and_its_item() {
    let project = Project::new();
    let ctx = project.ctx();
    let work = project.repo.scratch().join("work");
    std::fs::create_dir_all(&work).unwrap();
    let bin = worker_bin(project.repo.scratch());
    let mut runner = ProcessJobs::new(&bin);
    let (pid, child) = (work.join("pid"), work.join("child"));
    let slow = fake_item(
        "slow",
        &work,
        &[
            "--pid-file".into(),
            fwd(&pid),
            "--child-pid-file".into(),
            fwd(&child),
            "--delay-ms".into(),
            "600000".into(),
        ],
        1200,
    );
    let mut rec = StepRecord::default();
    rec.step = JOB_STEP.into();
    rec.kind = StepKind::Worktree;
    rec.job = Some(runner.start(&ctx, &job_task(JOB_STEP, vec![slow])).unwrap());
    let running = files::job_dir(&project.ops(), JOB_STEP).join(files::JOB_RUNNING_FILE);
    assert!(appears(&child, 150) && appears(&running, 150), "the item runs");
    assert_eq!(runner.poll(&ctx, &mut rec), JobPoll::Running);
    assert!(runner.alive(rec.job.as_ref().unwrap()));

    runner.cancel(&mut rec);
    assert!(ends_soon(&pid), "the item was killed");
    assert!(ends_soon(&child), "and the child it started");
    let deadline = Instant::now() + Duration::from_secs(60);
    while runner.alive(rec.job.as_ref().unwrap()) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(!runner.alive(rec.job.as_ref().unwrap()), "the worker was killed");
    assert_eq!(runner.poll(&ctx, &mut rec), JobPoll::Lost, "no result: nothing passed");

    // A worker started again does not run the item the killed one had started: it fails it.
    let first_pid = std::fs::read_to_string(&pid).unwrap();
    let dir = files::job_dir(&project.ops(), JOB_STEP);
    let digest = rec.job.as_ref().unwrap().digest.clone();
    let nonce = "e5".repeat(16);
    files::write_job_token(&dir, &files::JobToken::new(nonce.clone(), digest, Utc::now())).unwrap();
    let (code, text) = run_worker(&bin, &dir, &job_env(&[(jobs::JOB_TOKEN_VAR, &nonce)]));
    assert_eq!(code, Some(0), "{text}");
    assert!(
        text.contains("ran [], had a result [], interrupted before [1], stopped at item 1"),
        "{text}"
    );
    assert_eq!(
        std::fs::read_to_string(&pid).unwrap(),
        first_pid,
        "the item did not start again"
    );
    match runner.poll(&ctx, &mut rec) {
        JobPoll::Ended(end) => {
            assert!(!end.ok);
            assert_eq!(end.results[0].error.as_deref(), Some(jobs::INTERRUPTED));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn job_items_never_see_a_token() {
    let tmp = tempfile::tempdir().unwrap();
    let (ops, work) = (tmp.path().join("ops"), tmp.path().join("work"));
    std::fs::create_dir_all(&work).unwrap();
    let bin = worker_bin(tmp.path());
    let (overlaid, cleared) = (work.join("overlay.json"), work.join("clear.json"));
    let mut overlay = fake_item("overlay", &work, &["--env-file".into(), fwd(&overlaid)], 300);
    overlay.env = JobEnv::Overlay {
        set: [("SET_HERE".to_string(), "1".to_string())].into(),
        remove: vec!["REMOVED".into()],
    };
    let clear = fake_item("clear", &work, &["--env-file".into(), fwd(&cleared)], 300);
    let (_, nonce) = jobs::create(&ops, &job_task(JOB_STEP, vec![overlay, clear]), Utc::now()).unwrap();
    let dir = files::job_dir(&ops, JOB_STEP);
    let value = format!("v-{}", std::process::id());
    let env = job_env(&[
        (jobs::JOB_TOKEN_VAR, &nonce),
        ("CASTER_ENGINE_TOKEN", &value),
        ("CASTER_STEP_TOKEN", &value),
        ("CASTER_UP_TOKEN", &value),
        ("CASTER_LATER_TOKEN", &value),
        ("VISIBLE", "yes"),
        ("REMOVED", "no"),
    ]);
    let (code, text) = run_worker(&bin, &dir, &env);
    assert_eq!(code, Some(0), "{text}");
    let seen = |file: &Path| -> std::collections::BTreeMap<String, String> {
        let dump: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
        serde_json::from_value(dump["env"].clone()).unwrap()
    };
    let (o, c) = (seen(&overlaid), seen(&cleared));
    for vars in [&o, &c] {
        assert!(
            !vars
                .iter()
                .any(|(k, v)| k.to_ascii_uppercase().contains("TOKEN") || *v == nonce || *v == value),
            "{vars:?}"
        );
    }
    assert_eq!(
        o.get("VISIBLE").map(String::as_str),
        Some("yes"),
        "overlay passes the rest"
    );
    assert_eq!(o.get("SET_HERE").map(String::as_str), Some("1"));
    assert!(!o.contains_key("REMOVED"));
    assert!(!c.contains_key("VISIBLE"), "clear keeps only what it names: {c:?}");
}

/// A `[lane] setup` command that holds until the test releases it (TK.c: an event, not a delay): `fake-exec` writes
/// its pid to `pid`, prints its first line, then waits for `<gate>.<n>` before its line `n`.
fn held_setup(pid: &Path, gate: &Path) -> String {
    format!(
        "FAKE_EXEC_GATE={} {} --no-stdin --pid-file {}",
        sh_quoted(gate),
        sh_quoted(&caster_testkit::built_bin("fake-exec")),
        sh_quoted(pid)
    )
}

/// Lets a command [`held_setup`] holds go on to its end.
fn release_setup(gate: &Path) {
    for n in 1..=32 {
        let mut file = gate.as_os_str().to_owned();
        file.push(format!(".{n}"));
        std::fs::write(std::path::PathBuf::from(file), "").unwrap();
    }
}

/// Ticks until `ok`, for at most `secs` seconds: a job's worker runs beside the ticks.
fn ticks_while_jobs_run(engine: &mut Engine, project: &Project, what: &str, secs: u64, mut ok: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(secs);
    while !ok() {
        assert!(Instant::now() < deadline, "{what}: {:#?}", step_states(project));
        engine.tick().unwrap();
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The worker's own output of a job step, for a failure message.
fn worker_log(project: &Project, step: &str) -> String {
    std::fs::read_to_string(files::job_dir(&project.ops(), step).join(jobs::WORKER_LOG)).unwrap_or_default()
}

/// SP11.b: a launch's `[lane] setup` command runs as a job, so a long one never holds the loop. The tick that starts
/// it ends at once, the ticks after it go on while it runs and start no build, a stop leaves its worker running and
/// the next start re-attaches it, and the build starts on the tick that reads its end.
#[test]
fn long_setup_job_does_not_block_tick() {
    let project = Project::new();
    project.briefed(S1, "Add the greeting", "src/greeting.txt");
    let scratch = project.repo.scratch().to_path_buf();
    let (pid, gate) = (scratch.join("setup.pid"), scratch.join("setup.gate"));
    project.lane_setup(&[held_setup(&pid, &gate)]);
    project.push();
    let ops = project.ops();
    let bin = worker_bin(&scratch);
    let lane = mech::lane_dir(project.ctx().project().unwrap(), S1);
    let mut engine = project.engine_with_jobs(
        Box::new(ScriptedAgents::new(hanging_build(S1))),
        Box::new(ProcessJobs::new(&bin)),
    );
    let guard = engine.open().unwrap();

    // The launch's tick: the worktree and the lane's record are made, the command starts as a job, and the tick ends.
    let started = engine.tick().unwrap();
    assert_eq!(started.len(), 1, "{started:?}");
    let step = started[0].clone();
    let wt = files::read_step(&ops, &step).unwrap();
    assert_eq!((wt.kind, wt.state), (StepKind::Worktree, StepState::Running), "{wt:#?}");
    let job = wt.job.clone().expect("the step records its job");
    assert_eq!((job.items, job.done), (1, 0));
    assert!(job.pid.is_some(), "{job:?}");
    assert!(
        wt.result.ends_with("; lane setup runs 1 step as a job"),
        "{}",
        wt.result
    );
    assert!(lane.join("README.md").is_file(), "the worktree is made in the tick");
    let lanes = std::fs::read_to_string(ops.join("lanes.json")).unwrap();
    assert!(
        lanes.contains(S1),
        "the lane is recorded before its command runs: {lanes}"
    );
    assert!(appears(&pid, 300), "the command runs: {}", worker_log(&project, &step));

    // The command holds until the test releases it: the ticks go on meanwhile, and none starts the build.
    for _ in 0..3 {
        assert!(engine.tick().unwrap().is_empty());
    }
    assert_eq!(files::read_step(&ops, &step).unwrap().state, StepState::Running);
    assert!(builds_of(&project, S1).is_empty());

    // A stop leaves the worker running; the next start re-attaches it, without a restart.
    engine.shutdown("test restart").unwrap();
    drop(guard);
    drop(engine);
    let held = files::read_step(&ops, &step).unwrap();
    assert_eq!(held.state, StepState::Running, "{held:#?}");
    let runner = ProcessJobs::new(&bin);
    assert!(
        runner.alive(held.job.as_ref().unwrap()),
        "the worker outlives the engine"
    );
    let agents = ScriptedAgents::new(hanging_build(S1));
    let calls = agents.calls();
    let mut engine = project.engine_with_jobs(Box::new(agents), Box::new(ProcessJobs::new(&bin)));
    let _guard = engine.open().unwrap();
    let attached = files::read_step(&ops, &step).unwrap();
    assert_eq!((attached.state, attached.recoveries), (StepState::Running, 0));
    assert_eq!(
        attached.job.as_ref().unwrap().pid,
        job.pid,
        "the same worker, followed again"
    );

    // Released, the command ends; the tick that reads its end starts the build, in the lane's worktree.
    release_setup(&gate);
    ticks_while_jobs_run(&mut engine, &project, "the build starts", 600, || {
        !builds_of(&project, S1).is_empty()
    });
    let wt = files::read_step(&ops, &step).unwrap();
    assert_eq!(wt.state, StepState::Done, "{wt:#?}");
    assert!(wt.result.ends_with("; lane setup ran 1 step"), "{}", wt.result);
    assert_eq!(wt.job.as_ref().unwrap().done, 1);
    let build = builds_of(&project, S1).remove(0);
    assert_eq!(build.state, StepState::Running, "{build:#?}");
    assert_eq!((build.attempt, build.action.as_str()), (wt.attempt, wt.action.as_str()));
    assert!(build.started_at >= wt.ended_at, "{build:#?}");
    assert_eq!(build.agent.as_ref().unwrap().cwd, fwd(&lane));
    assert_eq!(
        *calls.lock().unwrap(),
        [Call::Start {
            step: build.step.clone(),
            kind: StepKind::Build,
            slice: Some(S1.into()),
        }]
    );
    engine.shutdown("test over").unwrap();
}

/// SP11.b: the build of a launch whose setup job runs starts on the tick its job ends done, and only then; the plan
/// starts a build for a done worktree step that is its slice's last step, and for no other.
#[test]
fn build_starts_after_its_setup_job_ends() {
    let project = Project::new();
    project.briefed(S1, "Add the greeting", "src/greeting.txt");
    project.lane_setup(&["echo one".into(), "echo two".into()]);
    project.push();
    let ops = project.ops();
    let jobs = ScriptedJobs::new(JobScript {
        jobs: vec![JobScriptStep {
            kind: StepKind::Worktree,
            slice: Some(S1.into()),
            polls: 2,
            ..JobScriptStep::default()
        }],
        ..JobScript::default()
    });
    let job_calls = jobs.calls();
    let agents = ScriptedAgents::new(hanging_build(S1));
    let calls = agents.calls();
    let mut engine = project.engine_with_jobs(Box::new(agents), Box::new(jobs));
    let _guard = engine.open().unwrap();

    // The launch: the worktree step starts its job, one item per command, and no build.
    let started = engine.tick().unwrap();
    assert_eq!(started.len(), 1, "{started:?}");
    let step = started[0].clone();
    assert_eq!(
        *job_calls.lock().unwrap(),
        [JobCall::Start {
            step: step.clone(),
            kind: StepKind::Worktree,
            slice: Some(S1.into()),
            items: vec!["echo one".into(), "echo two".into()],
        }]
    );
    // Two ticks while the job runs: no build.
    for _ in 0..2 {
        assert!(engine.tick().unwrap().is_empty());
        assert!(calls.lock().unwrap().is_empty(), "{:?}", calls.lock().unwrap());
        assert_eq!(files::read_step(&ops, &step).unwrap().state, StepState::Running);
    }
    // The tick that reads the job's end starts the build.
    let started = engine.tick().unwrap();
    let wt = files::read_step(&ops, &step).unwrap();
    assert_eq!(wt.state, StepState::Done, "{wt:#?}");
    assert!(wt.result.ends_with("; lane setup ran 2 steps"), "{}", wt.result);
    let builds = builds_of(&project, S1);
    assert_eq!(started, [builds[0].step.clone()]);
    assert_eq!(builds[0].state, StepState::Running);
    assert_eq!(calls.lock().unwrap().len(), 1, "{:?}", calls.lock().unwrap());
    engine.tick().unwrap();
    assert_eq!(builds_of(&project, S1).len(), 1, "one build");
    engine.shutdown("test over").unwrap();

    // The plan: a done worktree step that is its slice's last step has its build due, and a launch `next` proposes
    // for that slice waits; not once another step follows it, nor for a merged slice, nor without agents.
    let why = "briefed, dependencies merged";
    let wt = ended_step(
        "20260101-0001-worktree-G1-S1",
        StepKind::Worktree,
        Some(S1),
        StepState::Done,
        why,
    );
    let cfg = caster_contracts::config::ProjectConfig::default();
    let mut view = TickView::default();
    view.actions = vec![action(ActionKind::Launch, Some(S1), why)];
    let p = plan(&view, std::slice::from_ref(&wt), &cfg, true, 2, &[], None);
    assert_eq!(kinds_of(&p), [(StepKind::Build, Some(S1.to_string()))]);
    assert!(!p.starts[0].launch, "the worktree is there");
    assert_eq!(p.starts[0].action.why, why);
    let failed = ended_step(
        "20260101-0002-build-G1-S1",
        StepKind::Build,
        Some(S1),
        StepState::Failed,
        why,
    );
    let view = TickView::default();
    assert!(
        plan(&view, &[wt.clone(), failed], &cfg, true, 2, &[], None)
            .starts
            .is_empty()
    );
    let mut merged = TickView::default();
    merged.merged = vec![S1.into()];
    assert!(
        plan(&merged, std::slice::from_ref(&wt), &cfg, true, 2, &[], None)
            .starts
            .is_empty()
    );
    assert!(
        plan(&view, std::slice::from_ref(&wt), &cfg, false, 2, &[], None)
            .starts
            .is_empty()
    );
    let mut moved_on = TickView::default();
    moved_on.actions = vec![action(ActionKind::Review, Some(S1), "reported")];
    let p = plan(&moved_on, std::slice::from_ref(&wt), &cfg, true, 2, &[], None);
    assert_eq!(
        kinds_of(&p),
        [(StepKind::Review, Some(S1.to_string()))],
        "the slice moved on"
    );
    // A specialist that starts nothing holds its slice's build back, and the reason says how to lift it.
    let team = team_config(&[], &[]);
    let doc = ended_step(
        "20260101-0003-worktree-DOC1-S1",
        StepKind::Worktree,
        Some("DOC1-S1"),
        StepState::Done,
        why,
    );
    let mut held = TickView::default();
    held.paused_specialists = [("alpha".to_string(), "`alpha` is held by the owner".to_string())].into();
    let p = plan(&held, std::slice::from_ref(&doc), &team, true, 2, &[], None);
    assert!(p.starts.is_empty(), "{:?}", kinds_of(&p));
    assert_eq!(p.state, EngineWord::Waiting, "{}", p.reason);
    assert!(p.reason.contains("`alpha` is held by the owner"), "{}", p.reason);
    let mut running = wt.clone();
    running.state = StepState::Running;
    assert!(
        plan(&view, &[running], &cfg, true, 2, &[], None).starts.is_empty(),
        "its job still runs"
    );
}

/// SP11.b: a setup command that fails fails the launch as `lane setup` did: the worktree step fails with the
/// command, how it ended and its output's tail, the commands after it never run, and no build starts.
#[test]
fn failed_setup_job_fails_the_launch() {
    let project = Project::new();
    project.briefed(S1, "Add the greeting", "src/greeting.txt");
    let scratch = project.repo.scratch().to_path_buf();
    let after = scratch.join("after-ran");
    project.lane_setup(&[
        "echo preparing the lane; exit 3".into(),
        format!("echo ran > {}", sh_quoted(&after)),
    ]);
    project.push();
    let ops = project.ops();
    let agents = ScriptedAgents::new(hanging_build(S1));
    let calls = agents.calls();
    let mut engine = project.engine_with_jobs(Box::new(agents), Box::new(ProcessJobs::new(worker_bin(&scratch))));
    let _guard = engine.open().unwrap();
    let step = engine.tick().unwrap().remove(0);
    ticks_while_jobs_run(&mut engine, &project, "the setup job ends", 600, || {
        files::read_step(&ops, &step).unwrap().state != StepState::Running
    });
    let wt = files::read_step(&ops, &step).unwrap();
    assert_eq!(wt.state, StepState::Failed, "{wt:#?}");
    let error = wt.error.clone().unwrap_or_default();
    assert!(
        error.starts_with("GATE_FAILED: lane setup step 1 of 2 failed (exit 3): echo preparing the lane; exit 3"),
        "{error}\n{}",
        worker_log(&project, &step)
    );
    assert!(error.contains("\npreparing the lane"), "the output's tail: {error}");
    assert!(!after.exists(), "the job stops at the first command that fails");
    for _ in 0..2 {
        engine.tick().unwrap();
    }
    assert!(builds_of(&project, S1).is_empty());
    assert!(
        calls.lock().unwrap().is_empty(),
        "no build: {:?}",
        calls.lock().unwrap()
    );
    engine.shutdown("test over").unwrap();
}

/// Jobs that make a job's files and start no worker: the record names a pid that has ended, as after a crash.
struct DeadWorkerJobs;

impl Jobs for DeadWorkerJobs {
    fn start(&mut self, ctx: &caster_op::Ctx, task: &JobTask) -> Result<StepJob, caster_contracts::CasterError> {
        let ops = ctx.project()?.ops_dir.clone();
        let (mut job, _) = jobs::create(&ops, task, ctx.now())?;
        job.pid = Some(dead_pid());
        Ok(job)
    }

    fn poll(&mut self, _ctx: &caster_op::Ctx, _step: &mut StepRecord) -> JobPoll {
        JobPoll::Running
    }

    fn cancel(&mut self, _step: &mut StepRecord) {}

    fn restart(&mut self, _ctx: &caster_op::Ctx, _step: &StepRecord) -> Result<StepJob, caster_contracts::CasterError> {
        Err(caster_contracts::CasterError::new(
            ErrorCode::Internal,
            "this engine restarts no job",
        ))
    }
}

/// SP11.b: an engine that starts after a setup job's worker died gives it a new worker, which runs only the
/// commands that have no result: a command that has one never runs again, and the build starts once the job ends.
#[test]
fn recovered_job_reruns_only_missing_items() {
    let project = Project::new();
    project.briefed(S1, "Add the greeting", "src/greeting.txt");
    let scratch = project.repo.scratch().to_path_buf();
    let log = scratch.join("setup.log");
    let cmds: Vec<String> = (1..=3).map(|n| format!("echo {n} >> {}", sh_quoted(&log))).collect();
    project.lane_setup(&cmds);
    project.push();
    let ops = project.ops();

    // The first engine starts the launch's job, whose worker dies after the first command's result; so does the
    // engine.
    let mut engine = project.engine_with_jobs(
        Box::new(ScriptedAgents::new(Script::default())),
        Box::new(DeadWorkerJobs),
    );
    let guard = engine.open().unwrap();
    let step = engine.tick().unwrap().remove(0);
    drop(guard);
    drop(engine);
    let dead = files::read_step(&ops, &step).unwrap().job.unwrap().pid;
    assert!(dead.is_some());
    let dir = files::job_dir(&ops, &step);
    let spec: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join(files::JOB_FILE)).unwrap()).unwrap();
    assert_eq!(spec["items"][0]["name"], cmds[0].as_str());
    let first = hand_result(&dir, 1, &cmds[0], 0);

    // The next start finds the worker gone with two commands left: a new worker, once, for those two only.
    let agents = ScriptedAgents::new(hanging_build(S1));
    let calls = agents.calls();
    let mut engine = project.engine_with_jobs(Box::new(agents), Box::new(ProcessJobs::new(worker_bin(&scratch))));
    let _guard = engine.open().unwrap();
    let rec = files::read_step(&ops, &step).unwrap();
    assert_eq!((rec.state, rec.recoveries), (StepState::Running, 1), "{rec:#?}");
    assert_ne!(rec.job.as_ref().unwrap().pid, dead, "a new worker");
    ticks_while_jobs_run(
        &mut engine,
        &project,
        "the build starts after the recovered job",
        600,
        || !builds_of(&project, S1).is_empty(),
    );
    let rec = files::read_step(&ops, &step).unwrap();
    assert_eq!(rec.state, StepState::Done, "{rec:#?}");
    assert!(rec.result.ends_with("; lane setup ran 3 steps"), "{}", rec.result);
    let ran: Vec<String> = std::fs::read_to_string(&log)
        .unwrap()
        .lines()
        .map(|l| l.trim().to_string())
        .collect();
    assert_eq!(
        ran,
        ["2", "3"],
        "the first command never ran again: {}",
        worker_log(&project, &step)
    );
    assert_eq!(
        std::fs::read_to_string(files::job_result_path(&dir, 1)).unwrap(),
        first,
        "its result is never rewritten"
    );
    assert!(
        worker_log(&project, &step).contains("ran [2, 3], had a result [1]"),
        "{}",
        worker_log(&project, &step)
    );
    let ledger = std::fs::read_to_string(ops.join("ledger.jsonl")).unwrap();
    assert!(
        ledger
            .lines()
            .any(|l| l.contains("\"step.started\"") && l.contains(&step) && l.contains("\"resumed\":true")),
        "the new worker is a resume of the step"
    );
    let build = builds_of(&project, S1).remove(0);
    assert_eq!(build.state, StepState::Running);
    assert_eq!(calls.lock().unwrap().len(), 1);
    engine.shutdown("test over").unwrap();
}

/// Jobs whose start dies with the engine, after the step recorded its job and before the job's directory is made.
struct CrashingJobs;

impl Jobs for CrashingJobs {
    fn start(&mut self, _ctx: &caster_op::Ctx, _task: &JobTask) -> Result<StepJob, caster_contracts::CasterError> {
        panic!("the engine dies while it starts a job (on purpose)");
    }

    fn poll(&mut self, _ctx: &caster_op::Ctx, _step: &mut StepRecord) -> JobPoll {
        JobPoll::Running
    }

    fn cancel(&mut self, _step: &mut StepRecord) {}

    fn restart(&mut self, _ctx: &caster_op::Ctx, _step: &StepRecord) -> Result<StepJob, caster_contracts::CasterError> {
        Err(caster_contracts::CasterError::new(
            ErrorCode::Internal,
            "this engine restarts no job",
        ))
    }
}

/// SP11.b: an engine that died after a launch recorded its setup job and before the job's directory existed leaves a
/// step none of whose commands ran; `next` proposes no launch of a slice whose lane is recorded, so the next start
/// starts that job, and the build follows.
#[test]
fn recovery_starts_a_setup_job_whose_start_never_ran() {
    let project = Project::new();
    project.briefed(S1, "Add the greeting", "src/greeting.txt");
    let scratch = project.repo.scratch().to_path_buf();
    let log = scratch.join("setup.log");
    project.lane_setup(&[format!("echo ran >> {}", sh_quoted(&log))]);
    project.push();
    let ops = project.ops();
    let mut engine = project.engine_with_jobs(Box::new(ScriptedAgents::new(Script::default())), Box::new(CrashingJobs));
    let guard = engine.open().unwrap();
    let crashed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| engine.tick()));
    assert!(crashed.is_err(), "the start died");
    drop(guard);
    drop(engine);
    let left: Vec<StepRecord> = files::read_steps(&ops);
    assert_eq!(left.len(), 1, "{left:#?}");
    let step = left[0].step.clone();
    let job = left[0].job.clone().expect("the step recorded its job before the start");
    assert_eq!((left[0].kind, left[0].state), (StepKind::Worktree, StepState::Running));
    assert!(job.pid.is_none() && !Path::new(&job.dir).exists(), "{job:?}");

    let agents = ScriptedAgents::new(hanging_build(S1));
    let mut engine = project.engine_with_jobs(Box::new(agents), Box::new(ProcessJobs::new(worker_bin(&scratch))));
    let _guard = engine.open().unwrap();
    let rec = files::read_step(&ops, &step).unwrap();
    assert_eq!(rec.state, StepState::Running, "{rec:#?}");
    assert!(rec.job.as_ref().is_some_and(|j| j.pid.is_some()), "{rec:#?}");
    ticks_while_jobs_run(&mut engine, &project, "the build starts after the job", 600, || {
        !builds_of(&project, S1).is_empty()
    });
    let rec = files::read_step(&ops, &step).unwrap();
    assert_eq!(rec.state, StepState::Done, "{rec:#?}");
    assert!(rec.result.ends_with("; lane setup ran 1 step"), "{}", rec.result);
    let ran = std::fs::read_to_string(&log).unwrap();
    assert_eq!(ran.lines().map(str::trim).collect::<Vec<_>>(), ["ran"], "once");
    engine.shutdown("test over").unwrap();
}

/// SP11.b: a setup job whose worker is lost under a running engine gets one new worker, recorded as a resume; lost
/// again, the step fails, the item a dead worker may have left is killed, and no build starts.
#[test]
fn lost_setup_job_gets_one_new_worker_then_fails() {
    let project = Project::new();
    project.briefed(S1, "Add the greeting", "src/greeting.txt");
    project.lane_setup(&["echo one".into()]);
    project.push();
    let ops = project.ops();
    let jobs = ScriptedJobs::new(JobScript {
        jobs: vec![JobScriptStep {
            kind: StepKind::Worktree,
            slice: Some(S1.into()),
            lost: true,
            lost_again: true,
            ..JobScriptStep::default()
        }],
        ..JobScript::default()
    });
    let job_calls = jobs.calls();
    let agents = ScriptedAgents::new(hanging_build(S1));
    let calls = agents.calls();
    let mut engine = project.engine_with_jobs(Box::new(agents), Box::new(jobs));
    let _guard = engine.open().unwrap();
    let step = engine.tick().unwrap().remove(0);

    // Lost: a new worker, once.
    engine.tick().unwrap();
    let rec = files::read_step(&ops, &step).unwrap();
    assert_eq!((rec.state, rec.recoveries), (StepState::Running, 1), "{rec:#?}");
    // Lost again: the step fails, and its job is cancelled.
    engine.tick().unwrap();
    let rec = files::read_step(&ops, &step).unwrap();
    assert_eq!(rec.state, StepState::Failed, "{rec:#?}");
    let error = rec.error.unwrap_or_default();
    assert!(error.contains("ended again after its one restart"), "{error}");
    let kinds: Vec<&str> = job_calls
        .lock()
        .unwrap()
        .iter()
        .map(|c| match c {
            JobCall::Start { .. } => "start",
            JobCall::Poll { .. } => "poll",
            JobCall::Restart { .. } => "restart",
            JobCall::Cancel { .. } => "cancel",
        })
        .collect();
    assert_eq!(kinds, ["start", "poll", "restart", "poll", "cancel"]);
    let ledger = std::fs::read_to_string(ops.join("ledger.jsonl")).unwrap();
    assert!(
        ledger
            .lines()
            .any(|l| l.contains("\"step.started\"") && l.contains(&step) && l.contains("\"resumed\":true"))
    );
    engine.tick().unwrap();
    assert!(builds_of(&project, S1).is_empty());
    assert!(calls.lock().unwrap().is_empty());
    engine.shutdown("test over").unwrap();
}

// The proof step (SP13.b, specialists §7.3): a built slice whose diff touches an exam item gets a proof job before its
// review; the worker runs the item on the would-be merge commit, keeps its evidence, and the engine records the
// receipt, judging the value itself. Instruments are `.sh` files (a test machine may lack Python).

/// A project whose integration head holds `alpha`'s exam: one item `alpha.check`, affected by `src/**`, run by
/// `tools/proof/check.sh` (`script`, given `{out}` as `$1`), passing at a `score` of at most 1; `[proof]` also gets
/// `proof`. The slice `G1-S1` is briefed to add `src/greeting.txt`.
fn proof_project(script: &str, proof: &str) -> Project {
    let project = exam_project(script, proof, "");
    project.briefed(S1, "Add the greeting", "src/greeting.txt");
    project.push();
    project
}

/// [`proof_project`] before any slice is planned, `classes` appended to `alpha`'s exam.
fn exam_project(script: &str, proof: &str, classes: &str) -> Project {
    let project = Project::new();
    project.team("");
    project.configure(&format!("\n[proof]\ninstrument_paths = [\"tools/proof/**\"]\n{proof}"));
    let exam = format!(
        "[items.\"alpha.check\"]\nkind = \"judge\"\ntier = \"metric\"\nlabel = \"the greeting scores\"\n\
         instrument = \"tools/proof/check.sh\"\nuses = [\"tools/proof/check.sh\"]\nargs = \"{{out}}\"\n\
         affected_by = [\"src/**\"]\n\n[items.\"alpha.check\".threshold.score]\nvalue = 1.0\n\
         direction = \"lower_is_tighter\"\n{classes}"
    );
    for (rel, text) in [
        ("specialists/alpha/proof/exam.toml", exam.as_str()),
        ("tools/proof/check.sh", script),
    ] {
        let path = project.root().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    project.git(&["add", "-A", "--", "specialists", "tools"]);
    project.git(&[
        "commit",
        "-q",
        "-m",
        "Owner 2026-01-01: alpha's exam\n\nCaster-Stage: owner",
    ]);
    project
}

/// The slice's proof steps.
fn proofs_of(project: &Project, id: &str) -> Vec<StepRecord> {
    files::read_steps(&project.ops())
        .into_iter()
        .filter(|s| s.kind == StepKind::Proof && s.slice.as_deref() == Some(id))
        .collect()
}

/// The receipts in the ledger.
fn receipts(project: &Project) -> Vec<caster_contracts::proof::Receipt> {
    caster_io::ledger::Ledger::open(&project.ops())
        .unwrap()
        .read(&caster_io::ledger::Filter::default())
        .unwrap()
        .into_iter()
        .filter_map(|l| match l.event {
            caster_contracts::ledger::Event::ProofRan(r) => Some(r),
            _ => None,
        })
        .collect()
}

/// Runs the engine with the real worker until `G1-S1`'s proof step ends; returns its record and the receipt.
fn proved(project: &Project) -> (StepRecord, caster_contracts::proof::Receipt) {
    proved_by(project, build_and_review(S1, "src/greeting.txt"))
}

/// [`proved`], the agents playing `script`.
fn proved_by(project: &Project, script: Script) -> (StepRecord, caster_contracts::proof::Receipt) {
    let bin = worker_bin(project.repo.scratch());
    let mut engine = project.engine_with_jobs(Box::new(ScriptedAgents::new(script)), Box::new(ProcessJobs::new(&bin)));
    let _guard = engine.open().unwrap();
    ticks_while_jobs_run(&mut engine, project, "the proof step ends", 1200, || {
        proofs_of(project, S1)
            .first()
            .is_some_and(|s| matches!(s.state, StepState::Done | StepState::Failed))
    });
    let rec = proofs_of(project, S1).remove(0);
    let job = rec.job.clone().unwrap_or_default();
    assert_eq!(
        rec.state,
        StepState::Done,
        "{rec:#?}\n{}",
        worker_log(project, &rec.step)
    );
    assert!(!job.dir.is_empty(), "{rec:#?}");
    engine.shutdown("test over").unwrap();
    let r = receipts(project);
    assert_eq!(r.len(), 1, "{r:#?}");
    assert_eq!(
        rec.proof.as_ref().map(|p| p.receipt.clone()),
        Some(caster_state::proof::receipt_digest(&r[0])),
        "the step keeps the digest of the line it recorded"
    );
    (rec, r[0].clone())
}

#[test]
fn proof_receipt_records_subject_and_fingerprint() {
    let script = "printf 'artifact\\n' > \"$1/shot.txt\"\nprintf '{\"value\": 0.5}' > \"$1/result.json\"\n";
    let project = proof_project(script, "fingerprint = [\"git --version\"]\n");
    let (rec, r) = proved(&project);
    // The pair, the subject the step made, and the step that backs the line.
    let main = project.git(&["rev-parse", "main"]);
    let lane = project.git(&["rev-parse", &mech::lane_branch(S1)]);
    assert_eq!((r.id.as_str(), r.step.as_str()), (S1, rec.step.as_str()));
    assert_eq!(
        (r.integration.as_str(), r.lane_head.as_str()),
        (main.as_str(), lane.as_str())
    );
    assert_eq!(
        project.git(&["rev-parse", &format!("{}^1", r.subject)]),
        main,
        "the integration head first"
    );
    assert_eq!(project.git(&["rev-parse", &format!("{}^2", r.subject)]), lane);
    let pair = rec.proof.clone().expect("the step records its pair");
    assert_eq!(
        (
            pair.lane_head.as_str(),
            pair.integration.as_str(),
            pair.subject.as_str()
        ),
        (lane.as_str(), main.as_str(), r.subject.as_str())
    );
    // The fingerprint and the variation (no item takes `{seed}`).
    assert!(!r.fingerprint.os.is_empty(), "{:?}", r.fingerprint);
    assert_eq!(r.fingerprint.commands.len(), 1);
    assert_eq!(r.fingerprint.commands[0].command, "git --version");
    assert!(
        r.fingerprint.commands[0].output.starts_with("git version"),
        "{:?}",
        r.fingerprint
    );
    assert_eq!(r.variation.seed, None);
    // The run, judged by the engine, and its evidence moved under the ops dir with its manifest.
    assert_eq!(r.label, caster_contracts::proof::ReceiptLabel::Passed, "{r:#?}");
    assert_eq!(r.items.len(), 1);
    let item = &r.items[0];
    assert_eq!((item.item.as_str(), item.value), ("alpha.check", Some(0.5)));
    assert_eq!(item.result, caster_contracts::proof::ItemResult::Pass);
    assert_eq!(item.evidence, format!("evidence/{S1}/{}/alpha.check", r.subject));
    let dir = project.ops().join(&item.evidence);
    assert_eq!(std::fs::read_to_string(dir.join("shot.txt")).unwrap(), "artifact\n");
    let m: caster_contracts::proof::EvidenceManifest =
        serde_json::from_str(&std::fs::read_to_string(dir.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(
        (m.item.as_str(), m.subject.as_str()),
        ("alpha.check", r.subject.as_str())
    );
    assert_eq!(m.instrument, "tools/proof/check.sh");
    assert_eq!(m.instrument_sha256, caster_io::fsx::sha256_hex(script.as_bytes()));
    let names: Vec<&str> = m.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(names, ["result.json", "shot.txt"]);
    assert_eq!(m.files[1].sha256, caster_io::fsx::sha256_hex(b"artifact\n"));
    assert!(
        m.argv.iter().any(|a| a.ends_with("tools/proof/check.sh")),
        "{:?}",
        m.argv
    );
    // With the receipt, the review runs; no second proof of the same pair.
    let actions = caster_state::next(&project.ctx(), 20).unwrap();
    assert!(!actions.iter().any(|a| a.kind == ActionKind::Proof), "{actions:#?}");
    assert_eq!(proofs_of(&project, S1).len(), 1);
}

#[test]
fn instrument_pass_field_is_ignored() {
    // The instrument says it passed; its value is over the threshold, and only the engine's comparison counts.
    let script = "printf '{\"value\": 5, \"pass\": true}' > \"$1/result.json\"\n";
    let project = proof_project(script, "");
    let (rec, r) = proved(&project);
    assert_eq!(r.label, caster_contracts::proof::ReceiptLabel::Failed, "{r:#?}");
    let item = &r.items[0];
    assert_eq!(item.result, caster_contracts::proof::ItemResult::Fail);
    assert_eq!(item.value, Some(5.0));
    assert!(item.note.contains("score 5, at most 1"), "{}", item.note);
    assert!(
        rec.result.starts_with("failed: 0 of 1 proof runs passed"),
        "{}",
        rec.result
    );
    assert!(
        rec.result.contains("alpha.check: fail: score 5, at most 1"),
        "{}",
        rec.result
    );
}

#[test]
fn evidence_over_cap_fails_item() {
    // Two MiB of artifact against a one MB cap: the value passes, the item fails, and only the manifest is kept.
    let script = "s=x\ni=0\nwhile [ $i -lt 21 ]; do s=\"$s$s\"; i=$((i+1)); done\nprintf '%s' \"$s\" > \"$1/big.bin\"\n\
                  printf '{\"value\": 0.5}' > \"$1/result.json\"\n";
    let project = proof_project(script, "evidence_cap_mb = 1\n");
    let (_, r) = proved(&project);
    assert_eq!(r.label, caster_contracts::proof::ReceiptLabel::Failed, "{r:#?}");
    let item = &r.items[0];
    assert_eq!(
        (item.result, item.value),
        (caster_contracts::proof::ItemResult::Fail, Some(0.5))
    );
    assert!(item.note.starts_with("EVIDENCE_TOO_LARGE: "), "{}", item.note);
    let dir = project.ops().join(&item.evidence);
    let listing: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(listing, ["manifest.json"], "nothing over the cap is kept");
    let m: caster_contracts::proof::EvidenceManifest =
        serde_json::from_str(&std::fs::read_to_string(dir.join("manifest.json")).unwrap()).unwrap();
    assert!(m.over_cap);
    let big = m.files.iter().find(|f| f.path == "big.bin").expect("listed");
    assert_eq!(big.bytes, 2 * 1024 * 1024);
}

// `threshold_from` (SP14.b, specialists §3.3, §5.2): a consumer's bound comes from a hand-off file read at the
// integration head when the step starts, never from the proof tree, where the slice's own commits could move it.

/// The file the Head hands to `alpha` (`produces`) in [`threshold_from_project`]'s project.
const LIMITS: &str = "shared/limits.toml";

/// [`proof_project`] where `alpha.check`'s `score` bound is the number at `alpha.max` of [`LIMITS`] (`threshold_from`),
/// committed on the integration branch as `limits`.
fn threshold_from_project(script: &str, limits: &str) -> Project {
    let project = Project::new();
    project.team("");
    project.configure(&format!(
        "\n[proof]\ninstrument_paths = [\"tools/proof/**\"]\n\n[[specialists.head.produces]]\npath = \"{LIMITS}\"\n\
         to = [\"alpha\"]\n"
    ));
    let exam = format!(
        "[items.\"alpha.check\"]\nkind = \"judge\"\ntier = \"metric\"\nlabel = \"the greeting scores\"\n\
         instrument = \"tools/proof/check.sh\"\nuses = [\"tools/proof/check.sh\"]\nargs = \"{{out}}\"\n\
         affected_by = [\"src/**\"]\nthreshold_from = {{ path = \"{LIMITS}\", key = \"alpha.max\" }}\n\n\
         [items.\"alpha.check\".threshold.score]\ndirection = \"lower_is_tighter\"\n"
    );
    for (rel, text) in [
        ("specialists/alpha/proof/exam.toml", exam.as_str()),
        ("tools/proof/check.sh", script),
        (LIMITS, limits),
    ] {
        let path = project.root().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    project.git(&["add", "-A", "--", "specialists", "tools", "shared"]);
    project.git(&[
        "commit",
        "-q",
        "-m",
        "Owner 2026-01-01: alpha's exam and its limits\n\nCaster-Stage: owner",
    ]);
    project.briefed(S1, "Add the greeting", "src/greeting.txt");
    project.push();
    project
}

/// `G1-S1`'s build and review, the build also raising the bound in its own copy of [`LIMITS`].
fn limit_raising_build() -> Script {
    let mut script = build_and_review(S1, "src/greeting.txt");
    script.steps[0]
        .files
        .insert(LIMITS.to_string(), "[alpha]\nmax = 10\n".to_string());
    script
}

#[test]
fn threshold_from_reads_the_integration_head_value() {
    // A score of 5: over the integration head's bound of 2, under the 10 the lane's tree says.
    let script = "printf '{\"value\": 5}' > \"$1/result.json\"\n";
    let project = threshold_from_project(script, "[alpha]\nmax = 2\n");
    let (_, r) = proved_by(&project, limit_raising_build());
    let lane = project.git(&["rev-parse", &mech::lane_branch(S1)]);
    assert_eq!(
        project.git(&["show", &format!("{lane}:{LIMITS}")]),
        "[alpha]\nmax = 10",
        "the lane raised its own bound"
    );
    assert_eq!(r.label, caster_contracts::proof::ReceiptLabel::Failed, "{r:#?}");
    let item = &r.items[0];
    assert_eq!(
        (item.result, item.value),
        (caster_contracts::proof::ItemResult::Fail, Some(5.0))
    );
    assert!(item.note.contains("score 5, at most 2"), "{}", item.note);
}

#[test]
fn threshold_from_missing_key_fails_item() {
    // The integration head's file has no `alpha.max`; the lane's copy has one, which is never read. The run is
    // recorded missing instead of run: no value could be judged.
    let marker = "printf 'ran\\n' > \"$1/ran.txt\"\nprintf '{\"value\": 0.5}' > \"$1/result.json\"\n";
    let project = threshold_from_project(marker, "[alpha]\nother = 2\n");
    let (rec, r) = proved_by(&project, limit_raising_build());
    assert_eq!(r.label, caster_contracts::proof::ReceiptLabel::Failed, "{r:#?}");
    let item = &r.items[0];
    assert_eq!(
        (item.item.as_str(), item.result, item.value),
        ("alpha.check", caster_contracts::proof::ItemResult::Missing, None)
    );
    assert!(
        item.note.contains(&format!(
            "its threshold_from does not read: {LIMITS} has no key alpha.max"
        )),
        "{}",
        item.note
    );
    assert!(item.evidence.is_empty(), "the instrument never ran: {item:#?}");
    assert!(rec.result.contains("alpha.check: missing"), "{}", rec.result);
}

/// Specialists §6.5 (SP19.a): the plan entry rebaselines `alpha.check`, so its proof runs it in report mode. Its
/// failing value counts toward no label and no finding, its evidence is a candidate golden (marked in its manifest),
/// and the step's result says so; `alpha.steady`, run by the same diff, still counts, and labels the receipt.
#[test]
fn rebaseline_items_run_in_report_mode() {
    let script = "printf 'shot\\n' > \"$1/shot.txt\"\nif [ \"$2\" = steady ]; then v=0.5; else v=5; fi\n\
                  printf '{\"value\": %s}' \"$v\" > \"$1/result.json\"\n";
    let steady = "\n[items.\"alpha.steady\"]\nkind = \"judge\"\ntier = \"metric\"\ninstrument = \"tools/proof/check.sh\"\n\
                  uses = [\"tools/proof/check.sh\"]\nargs = \"{out} steady\"\naffected_by = [\"src/**\"]\n\
                  threshold = { score = { value = 1.0, direction = \"lower_is_tighter\" } }\n";
    let project = exam_project(script, "", steady);
    project.op(
        "slice.new",
        json!({"id": S1, "title": "Add the greeting", "commit": true, "rebaseline": ["alpha.check"]}),
    );
    project.brief_slice(S1, "Add the greeting", "src/greeting.txt");
    project.push();
    let (rec, r) = proved(&project);
    use caster_contracts::proof::{EvidenceManifest, ItemResult as Run, ReceiptLabel};
    // The rebaselined run failed and is marked; the other passed, so the receipt passes.
    assert_eq!(r.label, ReceiptLabel::Passed, "{r:#?}");
    let runs: Vec<(&str, Run, bool)> = r.items.iter().map(|i| (i.item.as_str(), i.result, i.report)).collect();
    assert_eq!(
        runs,
        [("alpha.check", Run::Fail, true), ("alpha.steady", Run::Pass, false)]
    );
    assert_eq!(r.items[0].value, Some(5.0));
    // Its evidence is kept as a candidate golden; the counted run's is not one.
    let manifest = |i: usize| -> EvidenceManifest {
        let dir = project.ops().join(&r.items[i].evidence);
        serde_json::from_str(&std::fs::read_to_string(dir.join("manifest.json")).unwrap()).unwrap()
    };
    let check = manifest(0);
    assert!(check.candidate, "{check:#?}");
    assert_eq!(
        check.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(),
        ["result.json", "shot.txt"]
    );
    assert!(!manifest(1).candidate);
    // The step's result counts only the run that counts, and names the one in report mode.
    assert!(
        rec.result.starts_with("passed: 1 of 1 proof runs passed on ") && rec.result.contains("; 1 run in report mode"),
        "{}",
        rec.result
    );
    assert!(
        rec.result
            .contains("alpha.check: fail: score 5, at most 1 (report mode: a candidate golden for the owner's accept)"),
        "{}",
        rec.result
    );
    // The receipt stands: no second proof of the pair.
    let actions = caster_state::next(&project.ctx(), 20).unwrap();
    assert!(!actions.iter().any(|a| a.kind == ActionKind::Proof), "{actions:#?}");
}

/// SP13.b: a proof runs as a job, so a long item never holds the loop. While the instrument holds, the ticks go on
/// and a mechanical step (a push) runs; a stop leaves the worker running and the next start re-attaches it; the
/// receipt is recorded on the tick that reads the job's end.
#[test]
fn long_proof_job_does_not_block_tick() {
    let scratch = tempfile::tempdir().unwrap();
    let (marker, gate) = (scratch.path().join("started"), scratch.path().join("gate"));
    let script = format!(
        "printf started > {}\nwhile [ ! -f {} ]; do sleep 0.05; done\nprintf '{{\"value\": 0.5}}' > \"$1/result.json\"\n",
        sh_quoted(&marker),
        sh_quoted(&gate)
    );
    let project = proof_project(&script, "");
    let ops = project.ops();
    let bin = worker_bin(project.repo.scratch());
    let mut engine = project.engine_with_jobs(
        Box::new(ScriptedAgents::new(build_and_review(S1, "src/greeting.txt"))),
        Box::new(ProcessJobs::new(&bin)),
    );
    let guard = engine.open().unwrap();
    ticks_while_jobs_run(&mut engine, &project, "the proof step starts", 600, || {
        !proofs_of(&project, S1).is_empty()
    });
    let step = proofs_of(&project, S1).remove(0);
    assert_eq!(step.state, StepState::Running, "{step:#?}");
    let job = step.job.clone().expect("the step records its job");
    assert_eq!((job.items, job.done), (2, 0), "the fingerprint and the one item");
    assert!(job.pid.is_some(), "{job:?}");
    assert!(
        appears(&marker, 600),
        "the instrument runs: {}",
        worker_log(&project, &step.step)
    );

    // The instrument holds: a push owed runs meanwhile, and the proof step stays running.
    project.git(&["update-ref", "refs/remotes/origin/main", "main~1"]);
    ticks_while_jobs_run(&mut engine, &project, "the push runs", 300, || {
        files::read_steps(&ops)
            .iter()
            .any(|s| s.kind == StepKind::Push && s.state == StepState::Done)
    });
    assert_eq!(files::read_step(&ops, &step.step).unwrap().state, StepState::Running);
    assert!(receipts(&project).is_empty());

    // A stop leaves the worker running; the next start re-attaches it, without a restart.
    engine.shutdown("test restart").unwrap();
    drop(guard);
    drop(engine);
    let held = files::read_step(&ops, &step.step).unwrap();
    assert_eq!(held.state, StepState::Running, "{held:#?}");
    assert!(ProcessJobs::new(&bin).alive(held.job.as_ref().unwrap()));
    let mut engine = project.engine_with_jobs(
        Box::new(ScriptedAgents::new(build_and_review(S1, "src/greeting.txt"))),
        Box::new(ProcessJobs::new(&bin)),
    );
    let _guard = engine.open().unwrap();
    let attached = files::read_step(&ops, &step.step).unwrap();
    assert_eq!((attached.state, attached.recoveries), (StepState::Running, 0));

    // Released, the item ends; the tick that reads the job's end records the receipt.
    std::fs::write(&gate, "").unwrap();
    ticks_while_jobs_run(&mut engine, &project, "the receipt", 600, || {
        !receipts(&project).is_empty()
    });
    let done = files::read_step(&ops, &step.step).unwrap();
    assert_eq!(done.state, StepState::Done, "{done:#?}");
    assert_eq!(
        receipts(&project)[0].label,
        caster_contracts::proof::ReceiptLabel::Passed
    );
    engine.shutdown("test over").unwrap();
}

// Fail-to-pass (SP13.c, specialists §7.3 step 8): an item a class lists in `fail_to_pass` runs on the integration head
// too and must fail there; its base reading is cached for the next slice on the same head.

/// `alpha`'s exam class `core`: it requires `alpha.check`, which must fail on the integration head.
const FTP_CLASS: &str = "\n[classes.core]\nrequired = [\"alpha.check\"]\nfail_to_pass = [\"alpha.check\"]\n";

/// alpha's slice beside `G1-S1` (`S1`).
const FTP_DOC: &str = "DOC1-S1";

/// [`exam_project`] with [`FTP_CLASS`] and `script`; each slice of `slices` (ID, the file its build adds) planned in
/// the class `core` and briefed with the `proof:` line the class requires (BR010).
fn ftp_project(script: &str, slices: &[(&str, &str)]) -> Project {
    let project = exam_project(script, "", FTP_CLASS);
    for (id, file) in slices {
        let title = format!("Add {file}");
        project.op(
            "slice.new",
            json!({"id": id, "title": title, "class": "core", "commit": true}),
        );
        let rel = project.op("brief.new", json!({"id": id}))["path"]
            .as_str()
            .unwrap()
            .to_string();
        let run = format!("run: test -f {file}\n");
        let text = brief(id, &title, file).replace(&run, &format!("{run}proof: alpha.check\n"));
        std::fs::write(project.root().join(rel), text).unwrap();
        project.op("brief.commit", json!({"ids": [id], "summary": format!("brief {id}")}));
    }
    project.push();
    project
}

/// A script step: the build of `id` that adds `file`, or its review, which never ends (so nothing merges).
fn ftp_build(id: &str, file: &str) -> ScriptStep {
    build_and_review(id, file).steps.remove(0)
}

fn ftp_review(id: &str) -> ScriptStep {
    ScriptStep {
        kind: StepKind::Review,
        slice: Some(id.into()),
        outcome: Outcome::Hang,
        ..ScriptStep::default()
    }
}

/// Runs an engine with the real worker (`bin`) over `steps` until `id`'s proof step ends, then stops it; returns the
/// step's record, done.
fn ftp_proved(project: &Project, bin: &Path, steps: Vec<ScriptStep>, id: &str) -> StepRecord {
    let mut engine = project.engine_with_jobs(
        Box::new(ScriptedAgents::new(Script {
            steps,
            ..Script::default()
        })),
        Box::new(ProcessJobs::new(bin)),
    );
    let guard = engine.open().unwrap();
    ticks_while_jobs_run(&mut engine, project, "the proof step ends", 1200, || {
        proofs_of(project, id)
            .first()
            .is_some_and(|s| matches!(s.state, StepState::Done | StepState::Failed))
    });
    engine.shutdown("test over").unwrap();
    drop(guard);
    let rec = proofs_of(project, id).remove(0);
    assert_eq!(
        rec.state,
        StepState::Done,
        "{rec:#?}\n{}",
        worker_log(project, &rec.step)
    );
    rec
}

/// The receipt of `id`'s proof step `rec`.
fn receipt_of(project: &Project, rec: &StepRecord) -> caster_contracts::proof::Receipt {
    receipts(project)
        .into_iter()
        .find(|r| r.step == rec.step)
        .expect("the step's receipt")
}

fn base_cache(project: &Project) -> caster_engine::proof::BaseCache {
    let path = caster_engine::proof::base_cache_path(&project.ops());
    serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap()
}

/// An instrument that passes (score 0.5) on a tree holding a slice's file and fails (score 5) on one that holds
/// none, the integration head, adding one `x` to `count` each time it runs there.
fn ftp_script(count: &Path) -> String {
    format!(
        "if [ -f src/greeting.txt ] || [ -f src/doc.txt ]; then printf '{{\"value\": 0.5}}' > \"$1/result.json\"\n\
         else printf x >> {}; printf '{{\"value\": 5}}' > \"$1/result.json\"; fi\n",
        sh_quoted(count)
    )
}

#[test]
fn fail_to_pass_item_must_fail_on_integration_head() {
    // The instrument passes everywhere: on the integration head too, so the change shows nothing.
    let project = ftp_project(
        "printf '{\"value\": 0.5}' > \"$1/result.json\"\n",
        &[(S1, "src/greeting.txt")],
    );
    let bin = worker_bin(project.repo.scratch());
    let rec = ftp_proved(
        &project,
        &bin,
        vec![ftp_build(S1, "src/greeting.txt"), ftp_review(S1)],
        S1,
    );
    let main = project.git(&["rev-parse", "main"]);
    assert_eq!(
        rec.job.as_ref().map(|j| j.items),
        Some(3),
        "the fingerprint, the run on the integration head, the run on the subject"
    );
    let r = receipt_of(&project, &rec);
    assert_eq!(r.label, caster_contracts::proof::ReceiptLabel::Failed, "{r:#?}");
    assert_eq!(r.items.len(), 1, "the base run is no receipt run: {r:#?}");
    let item = &r.items[0];
    assert_eq!(
        (item.item.as_str(), item.result, item.value),
        ("alpha.check", caster_contracts::proof::ItemResult::Fail, Some(0.5))
    );
    assert_eq!(
        item.note,
        format!(
            "passes without the change: it passes on the integration head {} too, value 0.5",
            &main[..7]
        )
    );
    assert!(
        rec.result.contains("alpha.check: fail: passes without the change"),
        "{}",
        rec.result
    );
    // The base run kept its evidence under the integration head, and its reading is cached.
    let dir = project.ops().join(format!("evidence/{S1}/{main}/alpha.check@base"));
    let m: caster_contracts::proof::EvidenceManifest =
        serde_json::from_str(&std::fs::read_to_string(dir.join("manifest.json")).unwrap()).unwrap();
    assert_eq!((m.item.as_str(), m.subject.as_str()), ("alpha.check", main.as_str()));
    let cache = base_cache(&project);
    assert_eq!(cache.entries.len(), 1, "{cache:#?}");
    let e = &cache.entries[0];
    assert_eq!(
        (e.item.as_str(), e.integration.as_str(), e.reading.step.as_str()),
        ("alpha.check", main.as_str(), rec.step.as_str())
    );
    assert_eq!(e.reading.result, caster_contracts::proof::ItemResult::Pass);
    assert_eq!(e.reading.value, Some(0.5));
}

#[test]
fn fail_to_pass_base_result_is_cached() {
    let scratch = tempfile::tempdir().unwrap();
    let count = scratch.path().join("base-runs");
    let project = ftp_project(
        &ftp_script(&count),
        &[(S1, "src/greeting.txt"), (FTP_DOC, "src/doc.txt")],
    );
    let bin = worker_bin(project.repo.scratch());
    let main = project.git(&["rev-parse", "main"]);
    // alpha is held, so its slice waits while G1-S1 is proved first.
    project.op("hold", json!({"specialist": "alpha"}));
    let first = ftp_proved(
        &project,
        &bin,
        vec![ftp_build(S1, "src/greeting.txt"), ftp_review(S1)],
        S1,
    );
    assert_eq!(first.job.as_ref().map(|j| j.items), Some(3));
    assert_eq!(
        std::fs::read_to_string(&count).unwrap(),
        "x",
        "one run on the integration head"
    );
    let r = receipt_of(&project, &first);
    assert_eq!(r.label, caster_contracts::proof::ReceiptLabel::Passed, "{r:#?}");
    assert_eq!(
        r.items[0].note,
        format!(
            "fails on the integration head {}, value 5, as a fail-to-pass item must",
            &main[..7]
        )
    );
    let cache = base_cache(&project);
    assert_eq!(cache.entries.len(), 1, "{cache:#?}");
    assert_eq!(
        (cache.entries[0].reading.result, cache.entries[0].reading.value),
        (caster_contracts::proof::ItemResult::Fail, Some(5.0))
    );

    // The next slice on the same head reuses the reading: its job runs only the slice's own run.
    project.op("go", json!({"specialist": "alpha"}));
    let second = ftp_proved(
        &project,
        &bin,
        vec![ftp_build(FTP_DOC, "src/doc.txt"), ftp_review(S1), ftp_review(FTP_DOC)],
        FTP_DOC,
    );
    assert_eq!(
        second.job.as_ref().map(|j| j.items),
        Some(2),
        "the fingerprint and the run on the subject"
    );
    assert_eq!(
        std::fs::read_to_string(&count).unwrap(),
        "x",
        "no second run on the integration head"
    );
    let r = receipt_of(&project, &second);
    assert_eq!(r.integration, main, "the same integration head");
    assert_eq!(r.label, caster_contracts::proof::ReceiptLabel::Passed, "{r:#?}");
    assert!(r.items[0].note.starts_with("fails on the integration head"), "{r:#?}");
    assert_eq!(base_cache(&project), cache, "a reused reading is not written again");
}

#[test]
fn fail_to_pass_cache_misses_on_changed_definition() {
    let scratch = tempfile::tempdir().unwrap();
    let count = scratch.path().join("base-runs");
    let project = ftp_project(
        &ftp_script(&count),
        &[(S1, "src/greeting.txt"), (FTP_DOC, "src/doc.txt")],
    );
    let bin = worker_bin(project.repo.scratch());
    project.op("hold", json!({"specialist": "alpha"}));
    let first = ftp_proved(
        &project,
        &bin,
        vec![ftp_build(S1, "src/greeting.txt"), ftp_review(S1)],
        S1,
    );
    assert_eq!(std::fs::read_to_string(&count).unwrap(), "x");
    // The cached reading was taken under another definition of the item (an exam or a reading of it that changed):
    // on the same head, the next slice's run does not reuse it.
    let mut cache = base_cache(&project);
    let definition = cache.entries[0].definition.clone();
    cache.entries[0].definition = "0".repeat(64);
    std::fs::write(
        caster_engine::proof::base_cache_path(&project.ops()),
        serde_json::to_string_pretty(&cache).unwrap(),
    )
    .unwrap();

    project.op("go", json!({"specialist": "alpha"}));
    let second = ftp_proved(
        &project,
        &bin,
        vec![ftp_build(FTP_DOC, "src/doc.txt"), ftp_review(S1), ftp_review(FTP_DOC)],
        FTP_DOC,
    );
    assert_eq!(
        second.job.as_ref().map(|j| j.items),
        Some(3),
        "the item runs on the integration head again"
    );
    assert_eq!(std::fs::read_to_string(&count).unwrap(), "xx");
    let r = receipt_of(&project, &second);
    assert_eq!(r.integration, receipt_of(&project, &first).integration);
    assert_eq!(r.label, caster_contracts::proof::ReceiptLabel::Passed, "{r:#?}");
    let cache = base_cache(&project);
    assert_eq!(cache.entries.len(), 2, "{cache:#?}");
    let newest = &cache.entries[1];
    assert_eq!(
        (newest.definition.as_str(), newest.reading.step.as_str()),
        (definition.as_str(), second.step.as_str()),
        "the new reading, under the item's own definition"
    );
}

/// The proof view's exam reader (`caster_state::proof::exams_at`, which cannot call caster-flow) and the brief
/// lint's (`caster_flow::exam::exam_at`, SP10.c) take the same exams: a regular file that parses, executable or not,
/// never a link, a directory, a file over the cap, one that does not parse, or one under a directory whose name is
/// no specialist ID.
#[test]
fn proof_exam_readers_agree_on_every_exam_shape() {
    let project = Project::new();
    let exam = |id: &str| {
        format!(
            "[items.\"{id}.check\"]\nkind = \"judge\"\ntier = \"metric\"\nlabel = \"it scores\"\n\
             instrument = \"tools/proof/check.sh\"\nargs = \"{{out}}\"\n"
        )
    };
    let big = format!("{}# {}\n", exam("gamma"), "x".repeat(300 * 1024));
    for (rel, text) in [
        ("specialists/alpha/proof/exam.toml", exam("alpha")),
        ("specialists/beta/proof/exam.toml", "items = [\n".to_string()),
        ("specialists/gamma/proof/exam.toml", big),
        ("specialists/delta/proof/exam.toml/inner.toml", exam("delta")),
        ("specialists/Bad_Id/proof/exam.toml", exam("alpha")),
        ("specialists/zeta/proof/exam.toml", exam("zeta")),
    ] {
        let path = project.root().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    project.git(&["add", "-A", "--", "specialists"]);
    project.git(&["update-index", "--chmod=+x", "--", "specialists/zeta/proof/exam.toml"]);
    let target = project.git(&["hash-object", "-w", "--", "specialists/alpha/proof/exam.toml"]);
    project.git(&[
        "update-index",
        "--add",
        "--cacheinfo",
        &format!("120000,{target},specialists/eps/proof/exam.toml"),
    ]);
    project.git(&["commit", "-q", "-m", "Owner 2026-01-01: exams\n\nCaster-Stage: owner"]);
    let head = project.git(&["rev-parse", "HEAD"]);
    let ctx = project.ctx();
    let git = caster_io::gitx::Git::open_with(project.root(), caster_state::paths::git_env(&ctx.env)).unwrap();
    let state = caster_state::proof::exams_at(&git, &head).unwrap();
    let flow: std::collections::BTreeMap<String, caster_contracts::proof::Exam> =
        ["alpha", "beta", "gamma", "delta", "Bad_Id", "eps", "zeta"]
            .into_iter()
            .filter_map(|id| caster_flow::exam::exam_at(&ctx, project.root(), &head, id).map(|e| (id.to_string(), e)))
            .collect();
    assert_eq!(state.keys().collect::<Vec<_>>(), ["alpha", "zeta"]);
    assert_eq!(state, flow);
    // The merge's reader, which judges the receipts against the same exams (R-SPEC-03).
    assert_eq!(caster_merge::exams_at(&git, &head).unwrap(), state);
    // Every exam that is no exam, with why, read alike by `next` and the merge (EXAM_INVALID at the integration
    // head, SP14.c); a directory whose name is no specialist ID holds none.
    let read = caster_state::proof::exams_read_at(&git, &head).unwrap();
    assert_eq!(caster_merge::exams_read_at(&git, &head).unwrap(), read);
    assert_eq!(
        read.keys().collect::<Vec<_>>(),
        ["alpha", "beta", "delta", "eps", "gamma", "zeta"]
    );
    for (id, want) in [
        ("beta", "does not parse"),
        ("gamma", "is over"),
        ("delta", "is not a regular file"),
        ("eps", "is not a regular file"),
    ] {
        assert!(
            read[id].as_ref().is_err_and(|why| why.starts_with(want)),
            "{id}: {:?}",
            read[id]
        );
    }
}

/// The scripted fake's brief step (the acceptance's scripted pass): it asks its question through `ask add`, then its
/// structured output is applied as a `claude -p` run's is, through `brief lint` and `brief commit`; a structured
/// output the lint refuses fails the step and commits nothing.
#[test]
fn scripted_brief_step_asks_and_applies_its_structured_output() {
    let project = Project::new();
    project.plan_slice(S1, "Add the greeting");
    project.plan_slice(S2, "Add the farewell");
    let ask = caster_engine::scripted::ScriptAsk {
        title: "A taste question".into(),
        question: "Which greeting?".into(),
        options: vec!["a=Hello".into(), "b=Hi".into()],
        default: Some("a".into()),
    };
    let good = ScriptStep {
        kind: StepKind::Brief,
        slice: Some(S1.into()),
        ask: vec![ask],
        structured: Some(json!({"brief": brief(S1, "Add the greeting", "src/greeting.txt")})),
        ..ScriptStep::default()
    };
    let bad = ScriptStep {
        kind: StepKind::Brief,
        slice: Some(S2.into()),
        structured: Some(json!({"brief": "# G1-S2: no sections\n"})),
        ..ScriptStep::default()
    };
    let mut engine = project.engine(Box::new(ScriptedAgents::new(Script {
        steps: vec![good, bad],
        ..Script::default()
    })));
    let _guard = engine.open().unwrap();
    let ended = |id: &str| {
        files::read_steps(&project.ops())
            .into_iter()
            .find(|s| s.kind == StepKind::Brief && s.slice.as_deref() == Some(id) && s.ended_at.is_some())
    };
    // 300 s: the scripted steps run beside the ticks, and a machine running other builds stretched it past 60 s.
    let deadline = Instant::now() + Duration::from_secs(300);
    while ended(S1).is_none() || ended(S2).is_none() {
        assert!(Instant::now() < deadline, "{:#?}", step_states(&project));
        engine.tick().unwrap();
        std::thread::sleep(Duration::from_millis(50));
    }
    let done = ended(S1).unwrap();
    assert_eq!(done.state, StepState::Done, "{done:#?}");
    assert!(done.result.contains("lint clean, committed"), "{}", done.result);
    let shown = project.op("brief.show", json!({"id": S1}));
    assert!(shown.to_string().contains("src/greeting.txt"), "{shown:#}");
    let asked = project.op("ask.list", json!({"open": true}));
    assert!(asked.to_string().contains("A taste question"), "{asked:#}");
    let refused = ended(S2).unwrap();
    assert_eq!(refused.state, StepState::Failed, "{refused:#?}");
    assert!(
        refused.error.as_deref().is_some_and(|e| e.contains("lint")),
        "{refused:#?}"
    );
    let log = project.git(&["log", "--format=%s", "main"]);
    assert!(
        !log.contains("G1-S2"),
        "nothing of the refused brief is committed: {log}"
    );
    engine.shutdown("test over").unwrap();
}

// The kill table (SP17.a, specialists §7.6 lock 5): a slice that changes exam data gets a proof job that runs every
// armed judge of the candidate exam that reads `{from}` against each golden of its source item (must pass), each of
// its known-bads and each mutant made from a golden (must fail), and records `ratchet.ran`. The judges are `.sh`
// files that read only shell builtins.

/// alpha's exam in the kill table tests: a producer `alpha.shot` and two judges of its artifacts, `alpha.edge`
/// (score 0.5 on a shot whose first line starts with `good`, else 5; at most 1 passes) and `alpha.size` (the first
/// line's length; at most 100 passes). Nothing the slices change affects them, so no item is selected.
const KILL_EXAM: &str = "[items.\"alpha.edge\"]\nkind = \"judge\"\ntier = \"metric\"\nlabel = \"the edge holds\"\n\
     instrument = \"tools/proof/edge.sh\"\nuses = [\"tools/proof/edge.sh\"]\nfrom = \"alpha.shot\"\n\
     args = \"{from} {out}\"\naffected_by = [\"app/**\"]\n\n[items.\"alpha.edge\".threshold.score]\nvalue = 1.0\n\
     direction = \"lower_is_tighter\"\n\n\
     [items.\"alpha.shot\"]\nkind = \"producer\"\ntier = \"baseline\"\nlabel = \"the shot\"\n\
     instrument = \"tools/proof/shot.sh\"\nuses = [\"tools/proof/shot.sh\"]\nargs = \"{out}\"\n\
     affected_by = [\"app/**\"]\n\n\
     [items.\"alpha.size\"]\nkind = \"judge\"\ntier = \"metric\"\nlabel = \"the shot is small\"\n\
     instrument = \"tools/proof/size.sh\"\nuses = [\"tools/proof/size.sh\"]\nfrom = \"alpha.shot\"\n\
     args = \"{from} {out}\"\naffected_by = [\"app/**\"]\n\n[items.\"alpha.size\".threshold.chars]\nvalue = 100.0\n\
     direction = \"lower_is_tighter\"\n";

const KILL_EDGE: &str = "read -r line < \"$1/shot.txt\" || line=\n\
     case \"$line\" in good*) v=0.5 ;; *) v=5 ;; esac\n\
     printf '{\"value\": %s}' \"$v\" > \"$2/result.json\"\n";

const KILL_SIZE: &str = "read -r line < \"$1/shot.txt\" || line=\n\
     printf '{\"value\": %s}' \"${#line}\" > \"$2/result.json\"\n";

/// alpha's proof directory.
const KILL_PROOF: &str = "specialists/alpha/proof";

/// A project whose integration head holds [`KILL_EXAM`], its judges, the golden `golden/alpha.shot/shot.txt` and
/// `head` (paths from the repository root); each slice of `slices` briefed to add `src/<its file>`.
fn kill_project(head: &[(&str, String)], slices: &[(&str, &str)]) -> Project {
    let project = Project::new();
    project.team("");
    project.configure("\n[proof]\ninstrument_paths = [\"tools/proof/**\"]\n");
    let mut files: Vec<(String, String)> = vec![
        (format!("{KILL_PROOF}/exam.toml"), KILL_EXAM.into()),
        (format!("{KILL_PROOF}/golden/alpha.shot/shot.txt"), "good\n".into()),
        ("tools/proof/edge.sh".into(), KILL_EDGE.into()),
        ("tools/proof/size.sh".into(), KILL_SIZE.into()),
        (
            "tools/proof/shot.sh".into(),
            "printf 'good\\n' > \"$1/shot.txt\"\n".into(),
        ),
    ];
    files.extend(head.iter().map(|(p, t)| ((*p).to_string(), t.clone())));
    for (rel, text) in &files {
        let path = project.root().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    project.git(&["add", "-A", "--", "specialists", "tools"]);
    project.git(&[
        "commit",
        "-q",
        "-m",
        "Owner 2026-01-01: alpha's exam and its goldens\n\nCaster-Stage: owner",
    ]);
    for (id, file) in slices {
        project.briefed(id, &format!("Add {file}"), file);
    }
    project.push();
    project
}

/// The build of `id`: it adds `file`, as the brief asks, and `data` under alpha's proof directory.
fn kill_build(id: &str, file: &str, data: &[(&str, &str)]) -> ScriptStep {
    let mut step = build_and_review(id, file).steps.remove(0);
    for (rel, text) in data {
        step.files.insert(format!("{KILL_PROOF}/{rel}"), (*text).to_string());
    }
    step
}

/// The `ratchet.ran` lines of the ledger.
fn kill_tables(project: &Project) -> Vec<caster_contracts::proof::KillTable> {
    caster_io::ledger::Ledger::open(&project.ops())
        .unwrap()
        .read(&caster_io::ledger::Filter::default())
        .unwrap()
        .into_iter()
        .filter_map(|l| match l.event {
            caster_contracts::ledger::Event::RatchetRan(t) => Some(t),
            _ => None,
        })
        .collect()
}

/// A kill row as `(item, against, expect, value, ok)`.
fn kill_row(r: &caster_contracts::proof::KillRow) -> (&str, &str, &str, Option<f64>, bool) {
    (r.item.as_str(), r.against.as_str(), r.expect.as_str(), r.value, r.ok)
}

#[test]
fn kill_table_runs_judges_against_goldens_and_known_bads() {
    let project = kill_project(&[], &[(S1, "src/greeting.txt")]);
    let bin = worker_bin(project.repo.scratch());
    // Two known-bads of alpha.edge, each a directory `{from}` is made of: one it fails (killed), one it passes; and
    // one under a name that is no item, which no judge takes.
    let build = kill_build(
        S1,
        "src/greeting.txt",
        &[
            ("known-bad/alpha.edge/thin/shot.txt", "thin\n"),
            ("known-bad/alpha.edge/sly/shot.txt", "good, but not\n"),
            ("known-bad/alpha.edgy/typo/shot.txt", "thin\n"),
        ],
    );
    let rec = ftp_proved(&project, &bin, vec![build, ftp_review(S1)], S1);
    let pair = rec.proof.clone().unwrap_or_default();
    assert_eq!(
        rec.job.as_ref().map(|j| j.items),
        Some(5),
        "the fingerprint and the four rows that run: {rec:#?}"
    );
    assert!(receipts(&project).is_empty(), "nothing was selected, so no receipt");
    assert!(pair.receipt.is_empty(), "{pair:#?}");
    let tables = kill_tables(&project);
    assert_eq!(tables.len(), 1, "{tables:#?}");
    let t = &tables[0];
    assert_eq!(
        (
            t.id.as_str(),
            t.step.as_str(),
            t.lane_head.as_str(),
            t.integration.as_str(),
            t.subject.as_str()
        ),
        (
            S1,
            rec.step.as_str(),
            pair.lane_head.as_str(),
            pair.integration.as_str(),
            pair.subject.as_str()
        )
    );
    assert_eq!(t.exam, [format!("{KILL_PROOF}/exam.toml")]);
    let rows: Vec<_> = t.rows.iter().map(kill_row).collect();
    assert_eq!(
        rows,
        [
            ("", "known-bad/alpha.edgy/typo", "fail", None, false),
            ("alpha.edge", "golden/alpha.shot", "pass", Some(0.5), true),
            ("alpha.edge", "known-bad/alpha.edge/sly", "fail", Some(0.5), false),
            ("alpha.edge", "known-bad/alpha.edge/thin", "fail", Some(5.0), true),
            ("alpha.size", "golden/alpha.shot", "pass", Some(4.0), true),
        ],
        "{t:#?}"
    );
    assert_eq!(
        t.rows[0].note,
        "alpha.edgy is no item of the candidate exam or the rubric"
    );
    assert!(t.rows[2].note.starts_with("not killed: it passes"), "{t:#?}");
    assert!(t.params.is_empty() && !t.passed());
    // The step keeps the digest of the line, so the table counts; its result says which row does not hold.
    assert_eq!(pair.kill_table, caster_state::proof::kill_table_digest(t));
    let counted = caster_state::proof::KillTables::read(&project.ops()).unwrap();
    assert_eq!(counted.for_pair(S1, &pair.lane_head, &pair.integration), Some(t));
    assert!(rec.result.contains("kill table: 3 of 5 rows hold"), "{}", rec.result);
    assert!(
        rec.result
            .contains("alpha.edge against known-bad/alpha.edge/sly (must fail): not killed: it passes"),
        "{}",
        rec.result
    );
    // Nothing of a row is kept as evidence.
    assert!(!project.ops().join(format!("evidence/{S1}")).exists());
}

/// alpha's mutant spec in [`mutant_params_are_drawn_per_run_and_recorded`]: the operator `smudge` over the golden, an
/// integer and a number drawn from wide ranges.
const KILL_MUTANTS: &str = "[[mutant]]\nitem = \"alpha.edge\"\nop = \"smudge\"\n\
     params = { level = [1, 1000000000], amount = [0.0, 1.0] }\ngolden = \"golden/alpha.shot/shot.txt\"\n";

/// The operator `smudge`: it logs its arguments to `log`, checks it was given the golden, and writes the mutant.
fn kill_operator(log: &Path) -> String {
    format!(
        "printf '%s\\n' \"$*\" >> {}\n\
         while [ $# -gt 1 ]; do case \"$1\" in --in) in=$2 ;; --out) out=$2 ;; esac; shift 2; done\n\
         read -r line < \"$in\" || exit 3\n\
         case \"$line\" in good*) ;; *) exit 4 ;; esac\n\
         printf 'smudged\\n' > \"$out\"\n",
        sh_quoted(log)
    )
}

/// The value of `--<name>` in one logged operator call.
fn kill_arg<'a>(call: &'a str, name: &str) -> &'a str {
    let words: Vec<&str> = call.split_whitespace().collect();
    let at = words.iter().position(|w| *w == format!("--{name}")).unwrap();
    words[at + 1]
}

#[test]
fn mutant_params_are_drawn_per_run_and_recorded() {
    let scratch = tempfile::tempdir().unwrap();
    let log = scratch.path().join("smudge.log");
    let project = kill_project(
        &[("tools/proof/mutate/smudge.sh", kill_operator(&log))],
        &[(S1, "src/greeting.txt"), (FTP_DOC, "src/doc.txt")],
    );
    let bin = worker_bin(project.repo.scratch());
    // Both slices add the same mutant spec; alpha is held, so its slice waits while G1-S1 is proved first.
    project.op("hold", json!({"specialist": "alpha"}));
    let spec = [("mutants.toml", KILL_MUTANTS)];
    let first = ftp_proved(
        &project,
        &bin,
        vec![kill_build(S1, "src/greeting.txt", &spec), ftp_review(S1)],
        S1,
    );
    project.op("go", json!({"specialist": "alpha"}));
    let second = ftp_proved(
        &project,
        &bin,
        vec![
            kill_build(FTP_DOC, "src/doc.txt", &spec),
            ftp_review(S1),
            ftp_review(FTP_DOC),
        ],
        FTP_DOC,
    );
    let tables = kill_tables(&project);
    assert_eq!(tables.len(), 2, "{tables:#?}");
    let calls: Vec<String> = std::fs::read_to_string(&log)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect();
    assert_eq!(
        calls.len(),
        2,
        "the operator ran once per job, nothing cached: {calls:#?}"
    );
    let mut drawn = Vec::new();
    for ((t, rec), call) in tables.iter().zip([&first, &second]).zip(&calls) {
        assert_eq!(t.step, rec.step);
        let mutant = t
            .rows
            .iter()
            .find(|r| r.against == "mutants.toml#1")
            .expect("the mutant's row");
        assert_eq!(
            kill_row(mutant),
            ("alpha.edge", "mutants.toml#1", "fail", Some(5.0), true),
            "{t:#?}"
        );
        assert!(t.passed(), "{t:#?}");
        assert_eq!(t.params.len(), 1, "{t:#?}");
        let p = &t.params[0];
        assert_eq!(
            (p.against.as_str(), p.item.as_str(), p.op.as_str(), p.golden.as_str()),
            ("mutants.toml#1", "alpha.edge", "smudge", "golden/alpha.shot/shot.txt")
        );
        // Each value inside its range, as recorded, and as the operator got it.
        let level: i64 = p.values["level"].parse().unwrap();
        let amount: f64 = p.values["amount"].parse().unwrap();
        assert!((1..=1_000_000_000).contains(&level), "{p:#?}");
        assert!((0.0..=1.0).contains(&amount), "{p:#?}");
        assert_eq!(kill_arg(call, "level"), p.values["level"], "{call}");
        assert_eq!(kill_arg(call, "amount"), p.values["amount"], "{call}");
        assert!(call.contains("--in ") && call.contains("--out "), "{call}");
        assert_eq!(
            rec.proof.as_ref().unwrap().kill_table,
            caster_state::proof::kill_table_digest(t)
        );
        drawn.push(p.values.clone());
    }
    assert_ne!(drawn[0], drawn[1], "drawn again for each run");
}

// Which items a kill table kills (SP17.b, specialists §7.6, lock 5 of §7.7): only a known-bad the owner or the engine
// committed, or a mutant of the integration head's golden failed by a near miss; every other item is `unkilled`, in
// the table and in the receipts whose runs measure it, and a pass of it never proves. Instruments a slice changes run
// only after the owner's Allow of its lane head; exam data alone runs the integration head's.

/// The job a proof step ran, read back from its directory through the digest its record keeps.
fn proof_job(rec: &StepRecord) -> caster_engine::proof::ProofJob {
    let job = rec.job.as_ref().expect("the step's job");
    jobs::load_spec(Path::new(&job.dir), &job.digest)
        .unwrap()
        .proof
        .expect("a proof job")
}

/// The exam and the producer that arm alpha.shot (a frame count of at least 1, its shot recording 1), so a slice
/// touching `app/` runs every item of [`KILL_EXAM`].
fn armed_shot() -> Vec<(String, String)> {
    vec![
        (
            format!("{KILL_PROOF}/exam.toml"),
            format!(
                "{KILL_EXAM}\n[items.\"alpha.shot\".threshold.frames]\nvalue = 1.0\n\
                 direction = \"higher_is_tighter\"\n"
            ),
        ),
        (
            "tools/proof/shot.sh".into(),
            "printf 'good\\n' > \"$1/shot.txt\"\nprintf '{\"value\": 1}' > \"$1/result.json\"\n".into(),
        ),
    ]
}

/// A mutant operator that logs nothing and writes `text`'s line (`printf` format) at `--out`.
fn writing_operator(text: &str) -> String {
    format!(
        "while [ $# -gt 1 ]; do case \"$1\" in --out) out=$2 ;; esac; shift 2; done\n\
         printf '{text}' > \"$out\"\n"
    )
}

#[test]
fn far_mutant_does_not_count() {
    // `smudge` makes a shot alpha.edge scores 5 (more than twice its threshold of 1: far); `widen` one of 150
    // characters, which alpha.size fails against its 100 by a near miss (at most twice).
    let project = kill_project(
        &[
            ("tools/proof/mutate/smudge.sh", writing_operator("smudged\\n")),
            ("tools/proof/mutate/widen.sh", writing_operator("%0150d\\n")),
        ],
        &[(S1, "src/greeting.txt")],
    );
    let bin = worker_bin(project.repo.scratch());
    let specs = "[[mutant]]\nitem = \"alpha.edge\"\nop = \"smudge\"\nparams = { level = [1, 3] }\n\
         golden = \"golden/alpha.shot/shot.txt\"\n\n[[mutant]]\nitem = \"alpha.size\"\nop = \"widen\"\n\
         params = { level = [1, 3] }\ngolden = \"golden/alpha.shot/shot.txt\"\n";
    let build = kill_build(S1, "src/greeting.txt", &[("mutants.toml", specs)]);
    let rec = ftp_proved(&project, &bin, vec![build, ftp_review(S1)], S1);
    let tables = kill_tables(&project);
    assert_eq!(tables.len(), 1, "{tables:#?}");
    let t = &tables[0];
    let mutants: Vec<_> = t
        .rows
        .iter()
        .filter(|r| r.against.starts_with("mutants.toml"))
        .collect();
    assert_eq!(
        mutants.iter().map(|r| kill_row(r)).collect::<Vec<_>>(),
        [
            ("alpha.edge", "mutants.toml#1", "fail", Some(5.0), true),
            ("alpha.size", "mutants.toml#2", "fail", Some(150.0), true),
        ],
        "{t:#?}"
    );
    // Both rows hold, so the table passes; only the near one kills.
    assert!(t.passed(), "{t:#?}");
    assert!(
        mutants[0].note.starts_with("kills nothing: far: score 5 is beyond 2"),
        "{t:#?}"
    );
    assert!(mutants[1].note.is_empty(), "{t:#?}");
    assert_eq!(
        t.unkilled.as_deref(),
        Some(&["alpha.edge".to_string(), "alpha.shot".to_string()][..]),
        "the far mutant leaves alpha.edge unkilled, and the producer has no row"
    );
    assert!(
        rec.result
            .contains("unkilled (their passes never prove): alpha.edge, alpha.shot"),
        "{}",
        rec.result
    );
}

/// Specialists §6.5 (SP19.d): a slice whose plan entry rebaselines `alpha.shot` gets the kill table in the proof job
/// that keeps its candidate golden, and the table judges the golden the owner's accept would write: alpha's judges run
/// against the candidate (never the integration head's `good` shot), and the mutant its spec makes is made from the
/// candidate and must still fail. Here the operator leaves a shot holding `new` as it is, so alpha.edge passes that
/// mutant: its row does not hold and the table fails, which the merge refuses (`RATCHET`) before any accept.
#[test]
fn mutant_must_fail_against_new_golden() {
    let scratch = tempfile::tempdir().unwrap();
    let log = scratch.path().join("smudge.log");
    let operator = format!(
        "while [ $# -gt 1 ]; do case \"$1\" in --in) in=$2 ;; --out) out=$2 ;; esac; shift 2; done\n\
         read -r line < \"$in\" || exit 3\n\
         printf '%s\\n' \"$line\" >> {}\n\
         case \"$line\" in *new*) printf '%s\\n' \"$line\" > \"$out\" ;; *) printf 'smudged\\n' > \"$out\" ;; esac\n",
        sh_quoted(&log)
    );
    let mut head: Vec<(String, String)> = armed_shot();
    // The producer now makes a new shot: the candidate golden differs from the integration head's `good`.
    head[1].1 = "printf 'good new\\n' > \"$1/shot.txt\"\nprintf '{\"value\": 1}' > \"$1/result.json\"\n".into();
    head.push(("tools/proof/mutate/smudge.sh".into(), operator));
    head.push((
        format!("{KILL_PROOF}/mutants.toml"),
        "[[mutant]]\nitem = \"alpha.edge\"\nop = \"smudge\"\nparams = { level = [1, 3] }\n\
         golden = \"golden/alpha.shot/shot.txt\"\n"
            .into(),
    ));
    let head: Vec<(&str, String)> = head.iter().map(|(p, t)| (p.as_str(), t.clone())).collect();
    let project = kill_project(&head, &[]);
    project.op(
        "slice.new",
        json!({"id": S1, "title": "Add the greeting", "commit": true, "rebaseline": ["alpha.shot"]}),
    );
    project.brief_slice(S1, "Add the greeting", "src/greeting.txt");
    project.push();
    let bin = worker_bin(project.repo.scratch());
    let build = kill_build(S1, "src/greeting.txt", &[]);
    let rec = ftp_proved(&project, &bin, vec![build, ftp_review(S1)], S1);
    // The rebaselined producer ran in report mode and kept its candidate.
    let r = receipt_of(&project, &rec);
    let shot = r
        .items
        .iter()
        .find(|i| i.item == "alpha.shot")
        .expect("the rebaselined run");
    assert!(shot.report && !shot.evidence.is_empty(), "{r:#?}");
    assert_eq!(
        std::fs::read_to_string(project.ops().join(&shot.evidence).join("shot.txt")).unwrap(),
        "good new\n"
    );
    // Its kill table, recorded by the same step, judged the candidate.
    let tables = kill_tables(&project);
    assert_eq!(tables.len(), 1, "{tables:#?}");
    let t = &tables[0];
    assert_eq!(t.step, rec.step);
    assert_eq!(
        t.rows.iter().map(kill_row).collect::<Vec<_>>(),
        [
            ("alpha.edge", "golden/alpha.shot", "pass", Some(0.5), true),
            ("alpha.size", "golden/alpha.shot", "pass", Some(8.0), true),
            ("alpha.edge", "mutants.toml#1", "fail", Some(0.5), false),
        ],
        "{t:#?}"
    );
    assert!(t.rows[2].note.starts_with("not killed: it passes"), "{t:#?}");
    assert!(!t.passed());
    assert_eq!(
        std::fs::read_to_string(&log).unwrap(),
        "good new\n",
        "the operator was given the candidate, never the integration head's golden"
    );
    let job = proof_job(&rec);
    let kill = job.kill.as_ref().expect("the table was planned");
    let mutant = kill.rows.iter().find(|c| c.against == "mutants.toml#1").unwrap();
    assert!(mutant.rebaselined.is_some() && !mutant.kills, "{mutant:#?}");
    assert!(
        mutant.weak.contains("the candidate of a rebaselined item"),
        "{mutant:#?}"
    );
    assert!(
        rec.result
            .contains("alpha.edge against mutants.toml#1 (must fail): not killed: it passes"),
        "{}",
        rec.result
    );
}

#[test]
fn unkilled_item_pass_does_not_prove() {
    // The owner committed a known-bad of alpha.edge; the slice brings one of alpha.size (a line of 150 characters),
    // which its judge fails but which kills nothing. Both slices touch app/, so every item runs in their proofs.
    let armed = armed_shot();
    let mut head: Vec<(&str, String)> = armed.iter().map(|(p, t)| (p.as_str(), t.clone())).collect();
    head.push((
        "specialists/alpha/proof/known-bad/alpha.edge/thin/shot.txt",
        "thin\n".to_string(),
    ));
    let project = kill_project(&head, &[(S1, "app/greeting.txt"), (FTP_DOC, "app/doc.txt")]);
    let bin = worker_bin(project.repo.scratch());
    let long = format!("{}\n", "x".repeat(150));
    project.op("hold", json!({"specialist": "alpha"}));
    let first = ftp_proved(
        &project,
        &bin,
        vec![
            kill_build(
                S1,
                "app/greeting.txt",
                &[("known-bad/alpha.size/long/shot.txt", long.as_str())],
            ),
            ftp_review(S1),
        ],
        S1,
    );
    let tables = kill_tables(&project);
    assert_eq!(tables.len(), 1, "{tables:#?}");
    let t = &tables[0];
    let rows: Vec<_> = t.rows.iter().map(kill_row).collect();
    assert_eq!(
        rows,
        [
            ("alpha.edge", "golden/alpha.shot", "pass", Some(0.5), true),
            ("alpha.edge", "known-bad/alpha.edge/thin", "fail", Some(5.0), true),
            ("alpha.size", "golden/alpha.shot", "pass", Some(4.0), true),
            ("alpha.size", "known-bad/alpha.size/long", "fail", Some(150.0), true),
        ],
        "{t:#?}"
    );
    assert!(t.rows[1].note.is_empty(), "the owner's known-bad kills: {t:#?}");
    assert!(
        t.rows[3]
            .note
            .starts_with("kills nothing: the slice brings or changes this known-bad"),
        "{t:#?}"
    );
    let unkilled = ["alpha.shot".to_string(), "alpha.size".to_string()];
    assert_eq!(t.unkilled.as_deref(), Some(&unkilled[..]));
    // The receipt passes every run, alpha.size's included, and names the items whose passes prove nothing.
    let r = receipt_of(&project, &first);
    assert_eq!(r.label, caster_contracts::proof::ReceiptLabel::Passed, "{r:#?}");
    let size = r.items.iter().find(|i| i.item == "alpha.size").expect("alpha.size ran");
    assert_eq!(size.result, caster_contracts::proof::ItemResult::Pass);
    assert_eq!(r.unkilled.as_deref(), Some(&unkilled[..]), "{r:#?}");

    // Another slice's proof, with no table of its own, takes the verdict of the table that judged the same
    // definitions under the same instruments.
    project.op("go", json!({"specialist": "alpha"}));
    let second = ftp_proved(
        &project,
        &bin,
        vec![ftp_build(FTP_DOC, "app/doc.txt"), ftp_review(S1), ftp_review(FTP_DOC)],
        FTP_DOC,
    );
    assert_eq!(
        kill_tables(&project).len(),
        1,
        "no table for a slice that changes no exam data"
    );
    let r = receipt_of(&project, &second);
    assert_eq!(r.label, caster_contracts::proof::ReceiptLabel::Passed, "{r:#?}");
    assert_eq!(r.unkilled.as_deref(), Some(&unkilled[..]), "{r:#?}");
    assert_eq!(proof_job(&second).killed, ["alpha.edge"]);
}

#[test]
fn exam_data_change_runs_integration_head_instruments() {
    // The slice adds a judge whose instrument only it could bring (it brings none, so it changes no instrument path)
    // and a known-bad: the table runs at once, with no owner act, under the integration head's instruments.
    let project = kill_project(&[], &[(S1, "src/greeting.txt")]);
    let bin = worker_bin(project.repo.scratch());
    let exam = format!(
        "{KILL_EXAM}\n[items.\"alpha.edge2\"]\nkind = \"judge\"\ntier = \"metric\"\nlabel = \"another edge\"\n\
         instrument = \"tools/proof/edge2.sh\"\nuses = [\"tools/proof/edge2.sh\"]\nfrom = \"alpha.shot\"\n\
         args = \"{{from}} {{out}}\"\n\n[items.\"alpha.edge2\".threshold.score]\nvalue = 1.0\n\
         direction = \"lower_is_tighter\"\n"
    );
    let build = kill_build(
        S1,
        "src/greeting.txt",
        &[
            ("exam.toml", exam.as_str()),
            ("known-bad/alpha.edge/thin/shot.txt", "thin\n"),
        ],
    );
    let rec = ftp_proved(&project, &bin, vec![build, ftp_review(S1)], S1);
    let job = proof_job(&rec);
    assert_eq!(job.allowed, None, "no Allow binds anything here");
    let main = project.git(&["rev-parse", "main"]);
    let tree = caster_io::gitx::Git::open(project.root())
        .unwrap()
        .tree_files(&main)
        .unwrap();
    assert_eq!(
        job.instruments,
        caster_engine::proof::instruments_digest(&job.proof, &tree),
        "the runs use the integration head's instruments"
    );
    assert_eq!(
        job.kill.as_ref().map(|k| k.instruments.clone()),
        Some(job.instruments.clone())
    );
    let tables = kill_tables(&project);
    assert_eq!(tables.len(), 1, "{tables:#?}");
    let t = &tables[0];
    let edge2 = t
        .rows
        .iter()
        .find(|r| r.item == "alpha.edge2")
        .expect("the new judge's row");
    assert!(!edge2.ok, "{t:#?}");
    assert!(
        edge2
            .note
            .contains("item alpha.edge2 needs tools/proof/edge2.sh, which the integration head"),
        "{t:#?}"
    );
    let thin = t
        .rows
        .iter()
        .find(|r| r.against == "known-bad/alpha.edge/thin")
        .expect("the known-bad's row");
    assert_eq!(
        kill_row(thin),
        ("alpha.edge", "known-bad/alpha.edge/thin", "fail", Some(5.0), true)
    );
}

/// Appends what `merge stage` and the owner's Allow leave for slice `id`'s commit `sha` changing `paths`: the
/// `PROTECTED_PATH_TOUCHED` refusal of that commit and an `allow_protected` act bound to it, from the terminal.
fn allow_at(project: &Project, id: &str, sha: &str, paths: &[&str]) {
    use caster_contracts::ledger::{ActKind, Event, MergeRefused, OwnerAct, Provenance, Role, Source, TtyProvenance};
    let ledger = caster_io::ledger::Ledger::open(&project.ops()).unwrap();
    let mut refused = MergeRefused::default();
    refused.id = id.into();
    refused.code = "PROTECTED_PATH_TOUCHED".into();
    refused.paths = paths.iter().map(|p| (*p).to_string()).collect();
    refused.sha = sha.into();
    ledger
        .append(Event::MergeRefused(refused), Source::cli("merge.stage", Role::Merger))
        .unwrap();
    let mut act = OwnerAct::default();
    act.act = ActKind::AllowProtected;
    act.id = Some(id.into());
    act.sha = Some(sha.into());
    act.paths = paths.iter().map(|p| (*p).to_string()).collect();
    act.provenance = Some(Provenance::Tty(TtyProvenance::default()));
    ledger
        .append(Event::OwnerAct(act), Source::cli("allow-protected", Role::Owner))
        .unwrap();
}

#[test]
fn instrument_kill_table_waits_for_allow() {
    // The slice rewrites alpha.edge's instrument (0.7 for a good shot, where the integration head's gives 0.5) and
    // touches app/, so its proof would run every item.
    let armed = armed_shot();
    let head: Vec<(&str, String)> = armed.iter().map(|(p, t)| (p.as_str(), t.clone())).collect();
    let project = kill_project(&head, &[(S1, "app/greeting.txt")]);
    let bin = worker_bin(project.repo.scratch());
    let edited = "read -r line < \"$1/shot.txt\" || line=\n\
         case \"$line\" in good*) v=0.7 ;; *) v=5 ;; esac\n\
         printf '{\"value\": %s}' \"$v\" > \"$2/result.json\"\n";
    let mut build = ftp_build(S1, "app/greeting.txt");
    build.files.insert("tools/proof/edge.sh".into(), edited.into());
    // Before the owner's Allow: no proof and no table, so the review runs without waiting for one and the merge
    // refuses the instrument change.
    let review = build_and_review(S1, "app/greeting.txt").steps.remove(1);
    let mut engine = project.engine_with_jobs(
        Box::new(ScriptedAgents::new(Script {
            steps: vec![build, review],
            ..Script::default()
        })),
        Box::new(ProcessJobs::new(&bin)),
    );
    let guard = engine.open().unwrap();
    ticks_while_jobs_run(&mut engine, &project, "the merge ends", 1200, || {
        files::read_steps(&project.ops())
            .iter()
            .any(|s| s.kind == StepKind::Merge && matches!(s.state, StepState::Done | StepState::Failed))
    });
    engine.shutdown("test over").unwrap();
    drop(guard);
    assert!(
        proofs_of(&project, S1).is_empty(),
        "no proof before the Allow: {:#?}",
        step_states(&project)
    );
    assert!(receipts(&project).is_empty() && kill_tables(&project).is_empty());

    // The owner allows the refused commit: the proof and the table run with the slice's instruments.
    let lane = project.git(&["rev-parse", &mech::lane_branch(S1)]);
    allow_at(&project, S1, &lane, &["tools/proof/edge.sh"]);
    let rec = ftp_proved(&project, &bin, vec![ftp_review(S1)], S1);
    let job = proof_job(&rec);
    assert_eq!(job.allowed.as_deref(), Some(lane.as_str()));
    let r = receipt_of(&project, &rec);
    let edge = r.items.iter().find(|i| i.item == "alpha.edge").expect("alpha.edge ran");
    assert_eq!(edge.value, Some(0.7), "the allowed instrument measured it: {r:#?}");
    let tables = kill_tables(&project);
    assert_eq!(tables.len(), 1, "{tables:#?}");
    let t = &tables[0];
    assert_eq!(
        t.exam,
        [format!("{KILL_PROOF}/exam.toml")],
        "every specialist with an exam"
    );
    assert_eq!(
        t.rows.iter().map(kill_row).collect::<Vec<_>>(),
        [
            ("alpha.edge", "golden/alpha.shot", "pass", Some(0.7), true),
            ("alpha.size", "golden/alpha.shot", "pass", Some(4.0), true),
        ],
        "{t:#?}"
    );
    let all = ["alpha.edge", "alpha.shot", "alpha.size"].map(String::from);
    assert_eq!(t.unkilled.as_deref(), Some(&all[..]));
    assert_eq!(r.unkilled.as_deref(), Some(&all[..]));
}

// The reviewer's evidence copy (SP15.a, specialists §7.4): before a review of a slice with a receipt, the engine stages
// the receipt's evidence and the goldens the rubric names in `<worktrees>/.evidence/<nonce>/`, read-only, and hashes
// the copy again before the review is recorded. The proof runs with the real worker, the review with the scripted
// fake.

/// The instrument of the evidence tests: an artifact and a passing value.
const EVIDENCE_SCRIPT: &str =
    "printf 'artifact\\n' > \"$1/shot.txt\"\nprintf '{\"value\": 0.5}' > \"$1/result.json\"\n";

/// The golden `alpha`'s rubric names: bytes that are no UTF-8.
const GOLDEN: &[u8] = &[0x89, b'P', b'N', b'G', 0xff, 0x00, 0xfe, b'\n'];

/// [`proof_project`] with [`EVIDENCE_SCRIPT`], and `alpha`'s rubric naming one golden, committed by the owner.
fn evidence_project() -> Project {
    let project = proof_project(EVIDENCE_SCRIPT, "");
    let proof = project.root().join("specialists/alpha/proof");
    std::fs::create_dir_all(proof.join("golden")).unwrap();
    std::fs::write(
        proof.join("rubric.toml"),
        "[[item]]\nid = \"r1\"\nquestion = \"Does the artifact match the golden?\"\nseverity = \"must\"\n\
         golden = \"golden/ref.bin\"\n",
    )
    .unwrap();
    std::fs::write(proof.join("golden/ref.bin"), GOLDEN).unwrap();
    project.git(&["add", "-A", "--", "specialists"]);
    project.git(&[
        "commit",
        "-q",
        "-m",
        "Owner 2026-01-01: alpha's rubric\n\nCaster-Stage: owner",
    ]);
    project.push();
    project
}

/// An engine of `project` with the real worker for its proof and the scripted fake for its agents: a build of
/// `G1-S1`, then a review that runs `polls` polls before it records; and the fake's calls.
fn evidence_engine(project: &Project, polls: u32) -> (Engine, Arc<Mutex<Vec<Call>>>) {
    let mut script = build_and_review(S1, "src/greeting.txt");
    script.steps[1].polls = polls;
    let agents = ScriptedAgents::new(script);
    let calls = agents.calls();
    let bin = worker_bin(project.repo.scratch());
    (
        project.engine_with_jobs(Box::new(agents), Box::new(ProcessJobs::new(&bin))),
        calls,
    )
}

/// The review steps of `id`, oldest first.
fn reviews_of(project: &Project, id: &str) -> Vec<StepRecord> {
    files::read_steps(&project.ops())
        .into_iter()
        .filter(|s| s.kind == StepKind::Review && s.slice.as_deref() == Some(id))
        .collect()
}

/// `<worktrees>/.evidence`.
fn stage_root(project: &Project) -> std::path::PathBuf {
    mech::worktrees_dir(project.ctx().project().unwrap()).join(caster_engine::evidence::STAGE_DIR)
}

/// Ticks until `G1-S1`'s first review runs with its copy staged; returns the step and the copy.
fn review_staged(engine: &mut Engine, project: &Project) -> (StepRecord, std::path::PathBuf) {
    ticks_while_jobs_run(engine, project, "the review runs with its copy", 1200, || {
        reviews_of(project, S1).first().is_some_and(|s| {
            s.state == StepState::Running && caster_engine::evidence::read_listing(&project.ops(), &s.step).is_some()
        })
    });
    let review = reviews_of(project, S1).remove(0);
    let listing = caster_engine::evidence::read_listing(&project.ops(), &review.step).unwrap();
    (review, std::path::PathBuf::from(listing.dir))
}

/// The reviewer-facing calls of the fake: how many review steps it was asked to start.
fn review_starts(calls: &Arc<Mutex<Vec<Call>>>) -> usize {
    calls
        .lock()
        .unwrap()
        .iter()
        .filter(|c| {
            matches!(
                c,
                Call::Start {
                    kind: StepKind::Review,
                    ..
                }
            )
        })
        .count()
}

/// A link at `link` to the directory `target`: a symbolic link on Unix, a junction on Windows (no privilege needed).
fn link_dir(target: &Path, link: &Path) -> bool {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).is_ok()
    }
    #[cfg(windows)]
    {
        std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link.to_string_lossy().replace('/', "\\"))
            .arg(target.to_string_lossy().replace('/', "\\"))
            .output()
            .is_ok_and(|o| o.status.success())
    }
}

/// Makes a read-only file of a copy writable and writes `text` over it, as a process that tampers with it would.
fn tamper(path: &Path, text: &str) {
    assert!(
        std::fs::metadata(path).unwrap().permissions().readonly(),
        "{} is staged read-only",
        path.display()
    );
    read_only(path, false);
    std::fs::write(path, text).unwrap();
}

#[test]
fn evidence_copy_refuses_reparse_point() {
    let project = evidence_project();
    // `.evidence` under the worktrees dir is a junction (a symbolic link on Unix) to a directory elsewhere.
    let outside = project.repo.scratch().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    let base = stage_root(&project);
    std::fs::create_dir_all(base.parent().unwrap()).unwrap();
    assert!(link_dir(&outside, &base), "the link could not be made");
    let (mut engine, calls) = evidence_engine(&project, 0);
    let _guard = engine.open().unwrap();
    ticks_while_jobs_run(&mut engine, &project, "the review ends", 1200, || {
        reviews_of(&project, S1).first().is_some_and(|s| s.ended_at.is_some())
    });
    let review = reviews_of(&project, S1).remove(0);
    assert_eq!(review.state, StepState::Failed, "{review:#?}");
    let error = review.error.clone().unwrap_or_default();
    assert!(
        error.contains("evidence copy") && error.contains("goes through the link"),
        "{error}"
    );
    assert!(review.agent.is_none(), "no reviewer started: {review:#?}");
    assert_eq!(review_starts(&calls), 0, "the fake was never asked to review");
    assert!(
        std::fs::read_dir(&outside).unwrap().next().is_none(),
        "nothing was written through the link"
    );
    assert!(!project.kinds().iter().any(|k| k == "review.recorded"));
    engine.shutdown("test over").unwrap();
}

#[test]
fn evidence_extra_file_blocks_review() {
    let project = evidence_project();
    let (mut engine, calls) = evidence_engine(&project, 8);
    let _guard = engine.open().unwrap();
    let (first, copy) = review_staged(&mut engine, &project);
    // An extra file appears in the copy while the review runs, and one in the evidence the ops dir keeps.
    std::fs::write(copy.join("alpha.check/notes.txt"), "planted\n").unwrap();
    let receipt = receipts(&project).remove(0);
    let kept = project.ops().join(&receipt.items[0].evidence);
    std::fs::write(kept.join("planted.txt"), "planted\n").unwrap();
    ticks_while_jobs_run(&mut engine, &project, "both review attempts end", 1200, || {
        let r = reviews_of(&project, S1);
        r.len() == 2 && r.iter().all(|s| s.ended_at.is_some())
    });
    let reviews = reviews_of(&project, S1);
    // The first review ran and is not recorded: its copy holds a file nobody staged.
    assert_eq!(reviews[0].step, first.step);
    assert_eq!(reviews[0].state, StepState::Failed, "{:#?}", reviews[0]);
    let error = reviews[0].error.clone().unwrap_or_default();
    assert!(
        error.contains("alpha.check/notes.txt is an extra file") && error.contains("not recorded"),
        "{error}"
    );
    assert!(
        !copy.exists(),
        "the ended review's copy is removed, read-only files and all"
    );
    // The second is refused before it starts: the evidence is not what its manifest lists.
    assert_eq!(reviews[1].state, StepState::Failed, "{:#?}", reviews[1]);
    let error = reviews[1].error.clone().unwrap_or_default();
    assert!(
        error.contains("not what its manifest lists: planted.txt is an extra file"),
        "{error}"
    );
    assert_eq!(review_starts(&calls), 1, "only the first review reached the fake");
    assert!(!project.kinds().iter().any(|k| k == "review.recorded"));
    let left: Vec<_> = std::fs::read_dir(stage_root(&project)).unwrap().collect();
    assert!(left.is_empty(), "no copy is left: {left:?}");
    engine.shutdown("test over").unwrap();
}

#[test]
fn evidence_rehash_mismatch_blocks_review_record() {
    let project = evidence_project();
    let (mut engine, _calls) = evidence_engine(&project, 8);
    let _guard = engine.open().unwrap();
    let (review, copy) = review_staged(&mut engine, &project);
    // The copy: outside the lane and the ops dir, the run's evidence and manifest, and the rubric's golden as the
    // integration head has it, byte for byte, each file read-only.
    let lane = mech::lane_dir(project.ctx().project().unwrap(), S1);
    assert!(
        !copy.starts_with(&lane) && !copy.starts_with(project.ops()),
        "{}",
        copy.display()
    );
    assert_eq!(copy.parent(), Some(stage_root(&project).as_path()));
    let listing = caster_engine::evidence::read_listing(&project.ops(), &review.step).unwrap();
    let names: Vec<&str> = listing.files.keys().map(String::as_str).collect();
    assert_eq!(
        names,
        [
            "alpha.check/manifest.json",
            "alpha.check/result.json",
            "alpha.check/shot.txt",
            "specialists/alpha/proof/golden/ref.bin",
        ]
    );
    let receipt = receipts(&project).remove(0);
    assert_eq!(listing.receipt, receipt.step);
    assert_eq!(std::fs::read(copy.join("alpha.check/shot.txt")).unwrap(), b"artifact\n");
    assert_eq!(
        std::fs::read(copy.join("specialists/alpha/proof/golden/ref.bin")).unwrap(),
        GOLDEN
    );
    let kept = project.ops().join(&receipt.items[0].evidence);
    assert_eq!(
        std::fs::read(copy.join("alpha.check/manifest.json")).unwrap(),
        std::fs::read(kept.join("manifest.json")).unwrap()
    );
    // A staged file changes while the review runs: the review is not recorded.
    tamper(&copy.join("alpha.check/shot.txt"), "tampered\n");
    ticks_while_jobs_run(&mut engine, &project, "the review ends", 1200, || {
        reviews_of(&project, S1).first().is_some_and(|s| s.ended_at.is_some())
    });
    let ended = reviews_of(&project, S1).remove(0);
    assert_eq!(ended.state, StepState::Failed, "{ended:#?}");
    let error = ended.error.clone().unwrap_or_default();
    assert!(
        error.starts_with("TXN_CONFLICT: ")
            && error.contains("alpha.check/shot.txt changed")
            && error.contains("not recorded"),
        "{error}"
    );
    assert!(!project.kinds().iter().any(|k| k == "review.recorded"));
    assert!(!copy.exists(), "the ended review's copy is removed");
    assert!(
        caster_engine::evidence::read_listing(&project.ops(), &review.step).is_some(),
        "the listing stays: what the reviewer was given"
    );
    engine.shutdown("test over").unwrap();
}

/// Marks a file read-only (`yes`) or writable again.
fn read_only(path: &Path, yes: bool) {
    let mut perm = std::fs::metadata(path).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    perm.set_readonly(yes);
    std::fs::set_permissions(path, perm).unwrap();
}

#[test]
fn evidence_sweep_removes_orphan_copies_never_through_a_link() {
    let project = Project::new();
    let base = stage_root(&project);
    // A copy no review step names, with a read-only file and a link inside, as an engine that stopped leaves it.
    let orphan = base.join("0123456789abcdef0123456789abcdef");
    std::fs::create_dir_all(orphan.join("alpha.check")).unwrap();
    let staged = orphan.join("alpha.check/shot.txt");
    std::fs::write(&staged, "artifact\n").unwrap();
    read_only(&staged, true);
    // Links to a directory outside, one among the copies and one inside the orphan.
    let outside = project.repo.scratch().join("outside");
    std::fs::create_dir_all(&outside).unwrap();
    let kept = outside.join("keep.txt");
    std::fs::write(&kept, "keep\n").unwrap();
    read_only(&kept, true);
    let planted = base.join("fedcba9876543210fedcba9876543210");
    assert!(link_dir(&outside, &planted), "the link could not be made");
    assert!(
        link_dir(&outside, &orphan.join("alpha.check/out")),
        "the link could not be made"
    );
    let mut engine = project.engine(Box::new(ScriptedAgents::new(Script::default())));
    let guard = engine.open().unwrap();
    assert!(!orphan.exists(), "the orphan copy is removed, read-only file and all");
    assert!(
        std::fs::symlink_metadata(&planted).is_err(),
        "the link itself is removed"
    );
    assert_eq!(
        std::fs::read_to_string(&kept).unwrap(),
        "keep\n",
        "nothing is removed through a link"
    );
    assert!(
        std::fs::metadata(&kept).unwrap().permissions().readonly(),
        "no attribute is changed through a link"
    );
    read_only(&kept, false);
    drop(guard);
}

// Retention of the evidence (SP15.c, specialists §7.4): the engine's `evidence gc`, once a day at a tick, keeps an
// unmerged slice's latest bundle and a merged one's for `[proof] evidence_keep_days`; it never follows a link out of
// `@ops/evidence/`, and never removes a bundle of a slice whose proof or review step may still run.

/// `@ops/evidence/<id>/<sha>/`, a bundle of slice `id`: one run with a manifest and a read-only file.
fn plant_bundle(project: &Project, id: &str, sha: &str) -> std::path::PathBuf {
    let dir = project.ops().join("evidence").join(id).join(sha);
    let run = dir.join("alpha.check");
    std::fs::create_dir_all(&run).unwrap();
    std::fs::write(run.join("manifest.json"), "{}\n").unwrap();
    let shot = run.join("shot.txt");
    std::fs::write(&shot, "artifact\n").unwrap();
    read_only(&shot, true);
    dir
}

/// A directory outside the ops dir holding a read-only file, and a link to it where bundle `sha` of slice `id`
/// would be: the file and the link.
fn plant_link_bundle(project: &Project, id: &str, sha: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let outside = project.repo.scratch().join(format!("outside-{id}"));
    std::fs::create_dir_all(&outside).unwrap();
    let kept = outside.join("keep.txt");
    std::fs::write(&kept, "keep\n").unwrap();
    read_only(&kept, true);
    let link = project.ops().join("evidence").join(id).join(sha);
    std::fs::create_dir_all(link.parent().unwrap()).unwrap();
    assert!(link_dir(&outside, &link), "the link could not be made");
    (kept, link)
}

/// The file outside is as it was: nothing was removed or made writable through a link.
fn untouched(kept: &Path) {
    assert_eq!(
        std::fs::read_to_string(kept).unwrap(),
        "keep\n",
        "nothing is removed through a link"
    );
    assert!(
        std::fs::metadata(kept).unwrap().permissions().readonly(),
        "no attribute is changed through a link"
    );
}

#[test]
fn evidence_gc_keeps_latest_unmerged_bundle() {
    let project = evidence_project();
    // A bundle of a slice no receipt names, left before the engine starts: the first tick's gc removes it.
    let orphan = plant_bundle(&project, "G9-S9", &"9".repeat(40));
    let (mut engine, _calls) = evidence_engine(&project, 8);
    let _guard = engine.open().unwrap();
    let (review, _copy) = review_staged(&mut engine, &project);
    assert!(
        !orphan.exists(),
        "the first tick's gc removed the orphan, read-only file and all"
    );
    assert!(
        !orphan.parent().unwrap().exists(),
        "and its slice directory, left empty"
    );
    assert!(files::dir(&project.ops()).join("evidence-gc.json").is_file());
    // Once a day: another tick of the same day removes nothing.
    let again = plant_bundle(&project, "G9-S9", &"8".repeat(40));
    engine.tick().unwrap();
    assert!(again.exists(), "a tick of the same day runs no gc");
    let receipt = receipts(&project).remove(0);
    let latest = project.ops().join("evidence").join(S1).join(&receipt.subject);
    assert!(latest.join("alpha.check/manifest.json").is_file());
    // An older bundle, a link to a directory outside, and an entry that is no bundle.
    let older = plant_bundle(&project, S1, &"a".repeat(40));
    let (kept, link) = plant_link_bundle(&project, S1, &"b".repeat(40));
    let notes = project.ops().join("evidence").join(S1).join("notes.txt");
    std::fs::write(&notes, "notes\n").unwrap();
    // The review a stop cancelled resumes: nothing of its slice goes, whatever the age; the other slice's does.
    engine.shutdown("test over").unwrap();
    let later = Utc::now() + chrono::Duration::days(1000);
    assert_eq!(
        caster_engine::evidence::gc(&project.ops(), 90, later).unwrap(),
        [format!("G9-S9/{}", "8".repeat(40))]
    );
    assert!(older.exists() && link.exists());
    // Once the review can no longer run, all but the newest receipt's bundle goes, however old: a link itself.
    let mut ended = files::read_step(&project.ops(), &review.step).unwrap();
    assert_eq!(ended.state, StepState::Cancelled, "{ended:#?}");
    ended.state = StepState::Failed;
    ended.resumable = false;
    store::write_step(&project.ops(), &ended).unwrap();
    let removed = caster_engine::evidence::gc(&project.ops(), 90, later).unwrap();
    assert_eq!(
        removed,
        [format!("{S1}/{}", "a".repeat(40)), format!("{S1}/{}", "b".repeat(40))]
    );
    assert!(!older.exists(), "the older bundle is removed, read-only file and all");
    assert!(std::fs::symlink_metadata(&link).is_err(), "the link itself is removed");
    untouched(&kept);
    assert!(
        latest.join("alpha.check/manifest.json").is_file(),
        "the latest bundle stays"
    );
    assert!(notes.is_file(), "an entry that is no bundle stays");
    read_only(&kept, false);
}

#[test]
fn evidence_gc_drops_merged_after_keep_days() {
    use caster_contracts::ledger::{Event, MergedEvent, Source};
    let project = Project::new();
    let ops = project.ops();
    let bundle = plant_bundle(&project, S1, &"a".repeat(40));
    let (kept, link) = plant_link_bundle(&project, S1, &"b".repeat(40));
    let merged_at = Utc::now() - chrono::Duration::days(400);
    let mut m = MergedEvent::default();
    m.id = S1.into();
    m.sha = "c".repeat(40);
    caster_io::ledger::Ledger::open(&ops)
        .unwrap()
        .append_at(merged_at, Event::Merged(m), Source::engine())
        .unwrap();
    // A slice whose proof step is running: its worker writes the bundle before its receipt exists.
    let running = plant_bundle(&project, S2, &"d".repeat(40));
    let mut proof = StepRecord::default();
    proof.step = "20260101-0001-proof-G1-S2".into();
    proof.kind = StepKind::Proof;
    proof.state = StepState::Running;
    proof.slice = Some(S2.into());
    store::write_step(&ops, &proof).unwrap();

    // A merged slice keeps its bundles for `evidence_keep_days` after its merge.
    let day = chrono::Duration::days(1);
    let gc = |now| caster_engine::evidence::gc(&ops, 30, now).unwrap();
    assert_eq!(gc(merged_at + chrono::Duration::days(30) - day), Vec::<String>::new());
    assert!(bundle.exists() && link.exists() && running.exists());
    // Then they go, the link itself and never what it points to, and the slice's directory with them; the running
    // proof's bundle stays.
    assert_eq!(
        gc(merged_at + chrono::Duration::days(30) + day),
        [format!("{S1}/{}", "a".repeat(40)), format!("{S1}/{}", "b".repeat(40))]
    );
    assert!(!ops.join("evidence").join(S1).exists(), "{}", bundle.display());
    untouched(&kept);
    assert!(running.join("alpha.check/manifest.json").is_file());
    // Once the proof step ended with no receipt, its bundle is read by nothing and goes; but while a step record does
    // not read, nothing goes.
    proof.state = StepState::Failed;
    store::write_step(&ops, &proof).unwrap();
    let broken = files::steps_dir(&ops).join("20260101-0002-proof-G1-S3.json");
    std::fs::write(&broken, "{ not json").unwrap();
    let e = caster_engine::evidence::gc(&ops, 30, Utc::now()).unwrap_err();
    assert!(e.message.contains("does not read now"), "{}", e.message);
    assert!(running.exists());
    std::fs::remove_file(&broken).unwrap();
    assert_eq!(gc(Utc::now()), [format!("{S2}/{}", "d".repeat(40))]);
    read_only(&kept, false);
}

/// A proof step of the job directory `dir` (`None`: the night job's, no slice) in `state`, measuring `sha` on the
/// integration head itself, ended `ended` (`None`: not ended).
fn job_step(
    project: &Project,
    n: u32,
    dir: Option<&str>,
    sha: &str,
    state: StepState,
    ended: Option<chrono::DateTime<Utc>>,
) -> StepRecord {
    let mut rec = StepRecord::default();
    rec.step = format!(
        "20260101-{n:04}-proof{}",
        dir.map(|d| format!("-{}", d.replace('@', "_"))).unwrap_or_default()
    );
    rec.kind = StepKind::Proof;
    rec.state = state;
    rec.slice = dir.map(str::to_string);
    let mut pair = caster_contracts::engine::StepProof::default();
    pair.lane_head = sha.into();
    pair.integration = sha.into();
    pair.subject = sha.into();
    rec.proof = Some(pair);
    rec.ended_at = ended;
    store::write_step(&project.ops(), &rec).unwrap();
    rec
}

/// Specialists §7.4, §8, §6.2: the night job's bundles (`nightly/<head>/`, its step has no slice) and a debt job's
/// (`debt@<id>/<head>/`) are no slice's. Nothing of either goes while its job may still run, and once none runs each
/// keeps its newest done step's bundle whatever its age, and its other done steps' for `evidence_keep_days`; a bundle
/// no done step measured goes.
#[test]
fn evidence_gc_keeps_night_and_debt_bundles_by_their_own_rule() {
    let project = Project::new();
    let ops = project.ops();
    let now = Utc::now();
    let day = chrono::Duration::days(1);
    let (old, newest, orphan) = ("1".repeat(40), "2".repeat(40), "3".repeat(40));
    let night: Vec<std::path::PathBuf> = [&old, &newest, &orphan]
        .iter()
        .map(|sha| plant_bundle(&project, caster_state::proof::NIGHTLY, sha))
        .collect();
    let debt: Vec<std::path::PathBuf> = [&old, &newest, &orphan]
        .iter()
        .map(|sha| plant_bundle(&project, "debt@alpha", sha))
        .collect();
    // Two done steps of each, the older ended long ago, the newer also past the keep days.
    job_step(&project, 1, None, &old, StepState::Done, Some(now - day * 400));
    job_step(&project, 2, None, &newest, StepState::Done, Some(now - day * 100));
    job_step(
        &project,
        3,
        Some("debt@alpha"),
        &old,
        StepState::Done,
        Some(now - day * 400),
    );
    job_step(
        &project,
        4,
        Some("debt@alpha"),
        &newest,
        StepState::Done,
        Some(now - day * 10),
    );
    // A night job and a debt job under way: their workers write bundles no done step names yet.
    let mut running_night = job_step(&project, 5, None, &orphan, StepState::Running, None);
    let mut running_debt = job_step(&project, 6, Some("debt@alpha"), &orphan, StepState::Running, None);
    let gc = || caster_engine::evidence::gc(&ops, 30, now).unwrap();
    assert_eq!(gc(), Vec::<String>::new(), "nothing of a job that may still run goes");
    assert!(night.iter().chain(&debt).all(|b| b.exists()));

    // Ended with no receipt: the bundle no done step measured goes, and the one past the keep days of a step that is
    // not the newest; the newest done step's stays, however old, and so does one ended within the keep days.
    running_night.state = StepState::Failed;
    store::write_step(&ops, &running_night).unwrap();
    running_debt.state = StepState::Failed;
    store::write_step(&ops, &running_debt).unwrap();
    assert_eq!(
        gc(),
        [
            format!("debt@alpha/{old}"),
            format!("debt@alpha/{orphan}"),
            format!("nightly/{old}"),
            format!("nightly/{orphan}"),
        ]
    );
    assert!(
        night[1].join("alpha.check/manifest.json").is_file(),
        "the newest night bundle stays"
    );
    assert!(
        debt[1].join("alpha.check/manifest.json").is_file(),
        "the newest debt bundle stays"
    );
    // A `merged` line under a job's name keeps nothing more, and a slice's rules are unchanged beside them.
    let mut m = caster_contracts::ledger::MergedEvent::default();
    m.id = caster_state::proof::NIGHTLY.into();
    m.sha = "c".repeat(40);
    caster_io::ledger::Ledger::open(&ops)
        .unwrap()
        .append_at(
            now,
            caster_contracts::ledger::Event::Merged(m),
            caster_contracts::ledger::Source::engine(),
        )
        .unwrap();
    let late = plant_bundle(&project, caster_state::proof::NIGHTLY, &"4".repeat(40));
    assert_eq!(gc(), [format!("nightly/{}", "4".repeat(40))]);
    assert!(!late.exists() && night[1].exists() && debt[1].exists());
}

// Machine leases (SP18.b, specialists §8): `@machine/display` in a slice's `touches` and `lease = "display"` on an
// exam item serialize the work that takes the display.

/// A briefed slice `id` whose plan entry touches `token` beside its brief's `file`.
fn briefed_with_lease(project: &Project, id: &str, file: &str, token: &str) {
    let title = format!("Add {file}");
    project.op(
        "slice.new",
        json!({"id": id, "title": title, "touches": [token], "commit": true}),
    );
    project.brief_slice(id, &title, file);
}

/// A build of `id` that writes `file`, commits and reports after `polls` polls.
fn lease_build(id: &str, file: &str, polls: u32) -> ScriptStep {
    ScriptStep {
        kind: StepKind::Build,
        slice: Some(id.into()),
        polls,
        files: [(file.to_string(), "hello\n".to_string())].into(),
        commit: Some(format!("add {file}")),
        report: Some(REPORT.into()),
        ..ScriptStep::default()
    }
}

/// A clean review of `id`.
fn lease_review(id: &str) -> ScriptStep {
    ScriptStep {
        kind: StepKind::Review,
        slice: Some(id.into()),
        review: Some(clean_review()),
        ..ScriptStep::default()
    }
}

/// The steps of `id` of `kind`, oldest first.
fn steps_of(project: &Project, id: &str, kind: StepKind) -> Vec<StepRecord> {
    files::read_steps(&project.ops())
        .into_iter()
        .filter(|s| s.kind == kind && s.slice.as_deref() == Some(id))
        .collect()
}

/// A proof job and a lane that take the display never run at once. While `G1-S2`'s lane, whose `touches` name
/// `@machine/display`, builds, `G1-S1`'s proof, whose item takes the display, waits (the engine's reason and `next`
/// say why; by day the owner's `machine` act lets it go, specialists §8); the lane built, the proof runs, and while
/// its job runs `G1-S3`, touching the display too, does not launch, while `G1-S4`, on no lease, does. The job ended,
/// `G1-S3` launches.
#[test]
fn display_lease_serializes_proof_job_and_lane() {
    const S4: &str = "G1-S4";
    let display = caster_state::MACHINE_DISPLAY;
    let scratch = tempfile::tempdir().unwrap();
    let (marker, gate) = (scratch.path().join("started"), scratch.path().join("gate"));
    let script = format!(
        "printf started > {}\nwhile [ ! -f {} ]; do sleep 0.05; done\nprintf '{{\"value\": 0.5}}' > \"$1/result.json\"\n",
        sh_quoted(&marker),
        sh_quoted(&gate)
    );
    let project = display_project(&script, "");
    // Slots are not what holds a launch back here.
    project.configure("\n[engine]\nmax_agents = 4\n");
    project.briefed(S1, "Add the greeting", "src/greeting.txt");
    briefed_with_lease(&project, S2, "docs/two.txt", display);
    briefed_with_lease(&project, S3, "docs/three.txt", display);
    project.push();
    let ops = project.ops();
    let bin = worker_bin(project.repo.scratch());
    let script = Script {
        steps: vec![
            lease_build(S1, "src/greeting.txt", 1),
            lease_review(S1),
            lease_build(S2, "docs/two.txt", 4),
            lease_review(S2),
            hanging(S3),
            hanging(S4),
        ],
        ..Script::default()
    };
    let mut engine = project.engine_with_jobs(Box::new(ScriptedAgents::new(script)), Box::new(ProcessJobs::new(&bin)));
    let _guard = engine.open().unwrap();

    // The lane holds the display: G1-S1 built, its proof waits for it, and says so. By day it also waits for the
    // owner's `machine` act (specialists §8), made once the engine queued it. Each wait allows 600 s: the jobs'
    // workers and the scripted steps run beside the ticks, and a machine running other builds stretched one wait
    // past 120 s.
    ticks_while_jobs_run(&mut engine, &project, "the proof waits for the lane", 600, || {
        engine_reason(&project).contains("the proof of G1-S1 waits for `@machine/display`, which G1-S2's lane holds")
    });
    assert!(machine_queue(&project).iter().any(|w| w.slice == S1));
    project.op("machine", json!({}));
    engine.tick().unwrap();
    assert!(
        engine_reason(&project).contains("the proof of G1-S1 waits for `@machine/display`, which G1-S2's lane holds"),
        "{}",
        engine_reason(&project)
    );
    assert!(steps_of(&project, S1, StepKind::Proof).is_empty());
    assert_eq!(steps_of(&project, S2, StepKind::Build)[0].state, StepState::Running);
    let proof = caster_state::next(&project.ctx(), 50)
        .unwrap()
        .into_iter()
        .find(|a| a.kind == ActionKind::Proof)
        .expect("the proof is ranked");
    assert!(
        proof
            .why
            .ends_with("; waits for `@machine/display`, which G1-S2's lane holds"),
        "{}",
        proof.why
    );
    assert!(
        steps_of(&project, S3, StepKind::Worktree).is_empty(),
        "G1-S2 holds the display"
    );

    // The lane built, the proof runs; its job holds the display.
    ticks_while_jobs_run(&mut engine, &project, "the proof step starts", 600, || {
        !steps_of(&project, S1, StepKind::Proof).is_empty()
    });
    let lane = steps_of(&project, S2, StepKind::Build).remove(0);
    let job = steps_of(&project, S1, StepKind::Proof).remove(0);
    assert_eq!(lane.state, StepState::Done, "{lane:#?}");
    assert!(
        lane.ended_at <= job.started_at,
        "the proof started after the lane ended"
    );
    assert!(
        appears(&marker, 600),
        "the instrument runs: {}",
        worker_log(&project, &job.step)
    );
    let view = caster_state::tick_view(&project.ctx()).unwrap();
    assert_eq!(
        view.leases.held.get(display),
        Some(&vec![caster_state::LeaseHolder::new(
            S1,
            caster_state::HolderKind::Proof
        )]),
        "{:#?}",
        view.leases
    );

    // While the job runs, a slice on no lease launches, and G1-S3 on the display does not.
    project.briefed(S4, "Add the fourth", "docs/four.txt");
    project.push();
    ticks_while_jobs_run(&mut engine, &project, "G1-S4 launches", 600, || {
        !steps_of(&project, S4, StepKind::Build).is_empty()
    });
    for _ in 0..3 {
        engine.tick().unwrap();
    }
    assert!(
        steps_of(&project, S3, StepKind::Worktree).is_empty(),
        "the proof job holds the display"
    );
    assert_eq!(files::read_step(&ops, &job.step).unwrap().state, StepState::Running);

    // The job ends: the display is free, and G1-S3 launches.
    std::fs::write(&gate, "").unwrap();
    ticks_while_jobs_run(&mut engine, &project, "G1-S3 launches", 600, || {
        !steps_of(&project, S3, StepKind::Worktree).is_empty()
    });
    let ended = files::read_step(&ops, &job.step).unwrap();
    assert_eq!(ended.state, StepState::Done, "{ended:#?}");
    let launched = steps_of(&project, S3, StepKind::Worktree).remove(0);
    assert!(
        ended.ended_at <= launched.started_at,
        "G1-S3 launched after the job ended"
    );
    engine.shutdown("test over").unwrap();
}

/// The engine's reason, as `state.json` says it.
fn engine_reason(project: &Project) -> String {
    files::read_state(&project.ops()).map(|s| s.reason).unwrap_or_default()
}

/// [`exam_project`] whose item `alpha.check` takes the display (`lease = "display"`), `proof` under `[proof]`.
fn display_project(script: &str, proof: &str) -> Project {
    let project = exam_project(script, proof, "");
    let exam = project.root().join("specialists/alpha/proof/exam.toml");
    let text = std::fs::read_to_string(&exam).unwrap();
    let leased = text.replacen(
        "affected_by = [\"src/**\"]\n",
        "affected_by = [\"src/**\"]\nlease = \"display\"\n",
        1,
    );
    assert_ne!(text, leased);
    std::fs::write(&exam, leased).unwrap();
    project.git(&["add", "--", "specialists"]);
    project.git(&[
        "commit",
        "-q",
        "-m",
        "Owner 2026-01-01: alpha's item takes the display\n\nCaster-Stage: owner",
    ]);
    project
}

/// The proof jobs the engine queued for the machine, as `state.json` says (specialists §8).
fn machine_queue(project: &Project) -> Vec<caster_contracts::engine::MachineWait> {
    files::read_state(&project.ops()).map(|s| s.machine).unwrap_or_default()
}

/// The owner's `machine` act, recorded at the clock's time (a TTY provenance).
fn machine_act(project: &Project, clock: &Arc<caster_op::fakes::FixedClock>) {
    let mut ctx = project.owner_ctx();
    ctx.clock = clock.clone();
    let out = caster::registry().run_json(&ctx, "machine", json!({})).unwrap();
    assert_eq!(out.json["act"]["act"], "machine", "{}", out.json);
    assert_eq!(out.json["recorded"], true);
}

/// `next`'s owner card of the proof jobs that wait for the machine: its `do` is `caster machine`.
fn machine_card(actions: &[caster_contracts::state::NextAction]) -> Option<&caster_contracts::state::NextAction> {
    actions
        .iter()
        .find(|a| a.kind == ActionKind::AskOwner && a.do_.cmd.as_deref() == Some("caster machine"))
}

/// The passing instrument: a score of 0.5.
const PASSING: &str = "printf '{\"value\": 0.5}' > \"$1/result.json\"\n";

/// Specialists §8: by day a proof job whose item takes `@machine/display` waits, and no act lets it go but one made
/// after the engine queued it: the owner's act recorded before is stale and lets no later queue go. The engine's
/// reason and `next`'s proof action say what it waits for, and `next` raises the owner card that says who needs the
/// screen and for how long, its `do` the owner's own `caster machine`. Once the night window opens, it runs with no
/// act.
#[test]
fn display_job_waits_by_day_without_the_act() {
    let t0 = Utc::now();
    let window = window_around(t0, 60, 180);
    let project = display_project(PASSING, &format!("night = \"{window}\"\n"));
    project.briefed(S1, "Add the greeting", "src/greeting.txt");
    project.push();
    let (mut engine, clock) = night_engine(
        &project,
        t0,
        Box::new(ScriptedAgents::new(build_and_review(S1, "src/greeting.txt"))),
        caster_engine::Awake::off(),
    );
    // An act before anything waits: it lets no later queue go.
    machine_act(&project, &clock);
    clock.set(t0 + chrono::Duration::minutes(1));
    let _guard = engine.open().unwrap();
    let waits = format!(
        "the proof of G1-S1 waits for the owner's `caster machine` or the night window {window} (its items take \
         `@machine/display`)"
    );
    ticks_while_jobs_run(&mut engine, &project, "the proof waits for the machine", 600, || {
        engine_reason(&project).contains(&waits)
    });
    for _ in 0..3 {
        engine.tick().unwrap();
    }
    assert!(proofs_of(&project, S1).is_empty(), "{:#?}", step_states(&project));
    let state = files::read_state(&project.ops()).unwrap();
    assert_eq!(
        state.state,
        caster_contracts::engine::EngineWord::Waiting,
        "{}",
        state.reason
    );
    let queue = machine_queue(&project);
    assert_eq!(queue.len(), 1, "{queue:#?}");
    assert_eq!(
        (queue[0].slice.as_str(), queue[0].since),
        (S1, Some(t0 + chrono::Duration::minutes(1)))
    );
    // `next` says why the proof waits, and the owner card says who needs the screen, for how long (no earlier run: the
    // item's timeout), and when it runs otherwise.
    let actions = next_at(&project, &clock);
    let proof = actions
        .iter()
        .find(|a| a.kind == ActionKind::Proof && a.id.as_deref() == Some(S1))
        .expect("the proof is ranked");
    assert!(
        proof.why.ends_with(&format!(
            "; waits for the owner's `caster machine` or the night window {window} (its items take \
             `@machine/display`)"
        )),
        "{}",
        proof.why
    );
    let card = machine_card(&actions).expect("the owner card");
    assert_eq!(
        card.why,
        format!(
            "alpha needs the screen for ~30 min. Release it now? `caster machine` (or `machine`) lets it run; else it \
             waits for the night window, {window}"
        )
    );
    assert_eq!(card.id, None);
    // The night window opens: the proof runs with no act, and the card is gone.
    clock.set(t0 + chrono::Duration::minutes(90));
    ticks_while_jobs_run(&mut engine, &project, "the proof step ends", 1200, || {
        proofs_of(&project, S1)
            .first()
            .is_some_and(|s| matches!(s.state, StepState::Done | StepState::Failed))
    });
    let rec = proofs_of(&project, S1).remove(0);
    assert_eq!(
        rec.state,
        StepState::Done,
        "{rec:#?}\n{}",
        worker_log(&project, &rec.step)
    );
    assert_eq!(receipts(&project).len(), 1);
    assert!(machine_card(&next_at(&project, &clock)).is_none());
    engine.shutdown("test over").unwrap();
}

/// Specialists §8, R-OWN-02: by day, the owner's `machine` act lets the proof jobs the engine had queued for the
/// machine run at once: `G1-S1`'s, queued before the act, starts at the next tick and records its receipt, though the
/// act was made while the engine was stopped (the queue is kept across the restart). One queued after the act,
/// `G1-S2`'s, waits for a new act, and the card comes back for it alone.
#[test]
fn machine_act_lets_queued_display_work_run() {
    let t0 = Utc::now();
    let project = display_project(PASSING, "");
    project.briefed(S1, "Add the greeting", "src/greeting.txt");
    project.push();
    let script = Script {
        steps: vec![
            lease_build(S1, "src/greeting.txt", 1),
            lease_review(S1),
            lease_build(S2, "src/two.txt", 1),
            lease_review(S2),
        ],
        ..Script::default()
    };
    let (mut engine, clock) = night_engine(
        &project,
        t0,
        Box::new(ScriptedAgents::new(script.clone())),
        caster_engine::Awake::off(),
    );
    let guard = engine.open().unwrap();
    // No night window: by day all day, the proof waits for the owner.
    let waits = "the proof of G1-S1 waits for the owner's `caster machine` (its items take `@machine/display`; \
                 `[proof] night` sets no window)";
    ticks_while_jobs_run(&mut engine, &project, "the proof waits for the machine", 600, || {
        engine_reason(&project).contains(waits)
    });
    assert!(proofs_of(&project, S1).is_empty());
    assert!(machine_card(&next_at(&project, &clock)).is_some());
    // The engine stops, and the owner acts a minute later while it is down. The queue is kept in `state.json`: the
    // engine started again a minute after the act still has the job queued at its first look, so the act lets it go
    // and it starts at once, and runs to its receipt.
    engine.shutdown("stopped by the owner").unwrap();
    drop(guard);
    clock.set(t0 + chrono::Duration::minutes(1));
    machine_act(&project, &clock);
    let (mut engine, clock) = night_engine(
        &project,
        t0 + chrono::Duration::minutes(2),
        Box::new(ScriptedAgents::new(script)),
        caster_engine::Awake::off(),
    );
    let _guard = engine.open().unwrap();
    engine.tick().unwrap();
    let started = proofs_of(&project, S1);
    assert_eq!(started.len(), 1, "{:#?}", step_states(&project));
    assert!(!engine_reason(&project).contains("waits for the owner's `caster machine`"));
    ticks_while_jobs_run(&mut engine, &project, "the proof step ends", 1200, || {
        proofs_of(&project, S1)
            .first()
            .is_some_and(|s| matches!(s.state, StepState::Done | StepState::Failed))
    });
    let rec = proofs_of(&project, S1).remove(0);
    assert_eq!(
        rec.state,
        StepState::Done,
        "{rec:#?}\n{}",
        worker_log(&project, &rec.step)
    );
    assert_eq!(receipts(&project).len(), 1);
    // A job queued after the act waits for a new one: the card is back, for it alone.
    clock.set(t0 + chrono::Duration::minutes(3));
    project.briefed(S2, "Add the second", "src/two.txt");
    project.push();
    let waits = waits.replace(S1, S2);
    ticks_while_jobs_run(&mut engine, &project, "the later proof waits", 600, || {
        engine_reason(&project).contains(&waits)
    });
    for _ in 0..3 {
        engine.tick().unwrap();
    }
    assert!(proofs_of(&project, S2).is_empty(), "{:#?}", step_states(&project));
    let queue = machine_queue(&project);
    assert_eq!(
        queue.iter().map(|w| w.slice.as_str()).collect::<Vec<_>>(),
        [S2],
        "{queue:#?}"
    );
    assert!(queue[0].since > Some(t0 + chrono::Duration::minutes(1)));
    let card = machine_card(&next_at(&project, &clock))
        .map(|a| a.why.clone())
        .unwrap_or_default();
    assert!(card.starts_with("alpha needs the screen for ~1 min."), "{card}");
    engine.shutdown("test over").unwrap();
}

/// Specialists §8: the plan check accepts the two machine leases in `touches` and names any other `@` word once
/// (not again through `slice new`'s own refusal).
#[test]
fn check_plan_names_an_unknown_machine_token_once() {
    let project = Project::new();
    let entry = |touches: &[&str]| {
        let mut e = caster_contracts::engine::PlanEntry::new("G1-S1", "Do the work", vec![]);
        e.touches = touches.iter().map(|t| t.to_string()).collect();
        e
    };
    let reg = caster::registry();
    let problems = mech::check_plan(&reg, &project.ctx(), &[entry(&["src/**", " @machine/gpu "])]).unwrap_err();
    assert_eq!(
        problems,
        [
            "`G1-S1` touches `@machine/gpu`, which is no machine lease: a touches entry that starts with @ is \
          @machine/display or @machine/quiet"
        ]
    );
    let ok = entry(&["src/**", caster_state::MACHINE_DISPLAY, caster_state::MACHINE_QUIET]);
    let checked = mech::check_plan(&reg, &project.ctx(), &[ok]).unwrap();
    assert_eq!(
        checked[0].touches,
        ["src/**", caster_state::MACHINE_DISPLAY, caster_state::MACHINE_QUIET]
    );
}

/// Specialists §8: a proof job still running past one item timeout per job item and one more is stopped (its worker
/// cancelled) and its step failed by the next tick, which frees its machine lease and the proof trees. The time counts
/// from the step's start or this engine run's start, whichever is later: a job an engine finds running after a stop
/// gets its whole time again.
#[test]
fn overdue_proof_job_is_stopped_and_fails() {
    let project = Project::new();
    project.push();
    let ops = project.ops();
    let t0 = Utc::now();
    let clock = Arc::new(caster_op::fakes::FixedClock::new(t0));
    let env = project.env_with(&[("CASTER_ENGINE", "1")]);
    let at = clock.clone();
    let factory: caster_engine::CtxFactory = Box::new(move |d: &Path| {
        let mut ctx = caster::context_in(d, env.clone())?;
        ctx.clock = at.clone();
        Ok(ctx)
    });
    // A proof job of two items recorded running since ten hours before this engine run, its worker alive.
    let mut rec = StepRecord::default();
    rec.step = "20260101-0001-proof-G1-S1".into();
    rec.kind = StepKind::Proof;
    rec.slice = Some(S1.into());
    rec.state = StepState::Running;
    rec.started_at = Some(t0 - chrono::Duration::hours(10));
    let mut job = StepJob::default();
    job.pid = Some(4242);
    job.dir = "fake-jobs/20260101-0001-proof-G1-S1".into();
    job.items = 2;
    rec.job = Some(job);
    store::write_step(&ops, &rec).unwrap();
    let jobs = ScriptedJobs::new(JobScript {
        jobs: vec![JobScriptStep {
            kind: StepKind::Proof,
            outcome: Outcome::Hang,
            ..JobScriptStep::default()
        }],
        live_pids: vec![4242],
    });
    let calls = jobs.calls();
    let cancelled = || {
        calls
            .lock()
            .unwrap()
            .iter()
            .any(|c| matches!(c, JobCall::Cancel { step } if step == "20260101-0001-proof-G1-S1"))
    };
    let mut opts = caster_engine::EngineOptions::default();
    opts.tick = Duration::from_millis(100);
    let mut engine = Engine::new(
        project.root().to_path_buf(),
        ops.clone(),
        factory,
        Box::new(ScriptedAgents::new(Script::default())),
        opts,
    )
    .with_jobs(Box::new(jobs));
    let _guard = engine.open().unwrap();

    // Within three item timeouts of the run's start, it runs on, though its step started long before.
    clock.set(t0 + chrono::Duration::minutes(89));
    engine.tick().unwrap();
    assert_eq!(files::read_step(&ops, &rec.step).unwrap().state, StepState::Running);
    assert!(!cancelled());

    // Past them, its worker is cancelled and the step fails, saying why.
    clock.set(t0 + chrono::Duration::minutes(91));
    engine.tick().unwrap();
    let ended = files::read_step(&ops, &rec.step).unwrap();
    assert_eq!(ended.state, StepState::Failed, "{ended:#?}");
    let error = ended.error.unwrap_or_default();
    assert!(
        error.starts_with("the proof job ran past its items' timeouts (90 min for 2 items)"),
        "{error}"
    );
    assert!(cancelled());
    engine.shutdown("test over").unwrap();
}

// The night job (SP18.d, specialists §8): the quiet items run on the integration head inside `[proof] night`, when
// it changed since their last receipt and no agent step runs; a failure raises one owner card; a keep-awake holder
// lives while the job is queued or running. The engine runs on a fixed clock, and each window is written around that
// clock's local time, so a test holds whatever the machine's zone; a day later is the next night.

/// The local `HH:MM-HH:MM` window from `from` to `to` minutes after `at`.
fn window_around(at: chrono::DateTime<Utc>, from: i64, to: i64) -> String {
    let local = |m: i64| (at + chrono::Duration::minutes(m)).with_timezone(&chrono::Local);
    format!("{}-{}", local(from).format("%H:%M"), local(to).format("%H:%M"))
}

/// A project whose integration head holds `alpha`'s exam with one quiet item, `alpha.soak` (in `[nightly]`, lease
/// quiet), run by `tools/proof/soak.sh` (`script`, given `{out}` as `$1`, run at the root of its tree) and passing at
/// a `load` of at most 1, with `[proof] night = window`.
fn night_project(script: &str, window: &str) -> Project {
    let project = Project::new();
    project.team("");
    project.configure(&format!(
        "\n[proof]\ninstrument_paths = [\"tools/proof/**\"]\nnight = \"{window}\"\n"
    ));
    let exam = "[items.\"alpha.soak\"]\nkind = \"producer\"\ntier = \"simulation\"\nlabel = \"the soak holds\"\n\
                instrument = \"tools/proof/soak.sh\"\nuses = [\"tools/proof/soak.sh\"]\nargs = \"{out}\"\n\
                lease = \"quiet\"\n\n[items.\"alpha.soak\".threshold.load]\nvalue = 1.0\n\
                direction = \"lower_is_tighter\"\n\n[nightly]\nitems = [\"alpha.soak\"]\n";
    for (rel, text) in [
        ("specialists/alpha/proof/exam.toml", exam),
        ("tools/proof/soak.sh", script),
    ] {
        let path = project.root().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    project.git(&["add", "-A", "--", "specialists", "tools"]);
    project.git(&[
        "commit",
        "-q",
        "-m",
        "Owner 2026-01-01: alpha's exam\n\nCaster-Stage: owner",
    ]);
    project.push();
    project
}

/// The soak instrument: its load is `level.txt` at the root of its tree, else 0.5.
const SOAK: &str =
    "v=0.5\nif [ -f level.txt ]; then v=$(cat level.txt); fi\nprintf '{\"value\": %s}' \"$v\" > \"$1/result.json\"\n";

/// The real job worker under an engine on a fixed clock: the worker checks its one-time token against the real time
/// (not from the future, not expired), so the token is written at the real time whatever the engine's clock says.
struct RealTimeJobs(ProcessJobs);

impl RealTimeJobs {
    fn real(ctx: &caster_op::Ctx) -> caster_op::Ctx {
        let mut ctx = ctx.clone();
        ctx.clock = Arc::new(caster_op::SystemClock);
        ctx
    }
}

impl Jobs for RealTimeJobs {
    fn start(&mut self, ctx: &caster_op::Ctx, task: &JobTask) -> Result<StepJob, caster_contracts::CasterError> {
        self.0.start(&Self::real(ctx), task)
    }

    fn poll(&mut self, ctx: &caster_op::Ctx, step: &mut StepRecord) -> JobPoll {
        self.0.poll(ctx, step)
    }

    fn cancel(&mut self, step: &mut StepRecord) {
        self.0.cancel(step);
    }

    fn restart(&mut self, ctx: &caster_op::Ctx, step: &StepRecord) -> Result<StepJob, caster_contracts::CasterError> {
        self.0.restart(&Self::real(ctx), step)
    }

    fn alive(&self, job: &StepJob) -> bool {
        self.0.alive(job)
    }
}

/// An engine of `project` on a clock fixed at `t0`, with `agents`, the real job worker and `awake` as its keep-awake
/// holder; the clock, and the context factory's own environment.
fn night_engine(
    project: &Project,
    t0: chrono::DateTime<Utc>,
    agents: Box<dyn caster_engine::Agents>,
    awake: caster_engine::Awake,
) -> (Engine, Arc<caster_op::fakes::FixedClock>) {
    let clock = Arc::new(caster_op::fakes::FixedClock::new(t0));
    let env = project.env_with(&[("CASTER_ENGINE", "1")]);
    let at = clock.clone();
    let factory: caster_engine::CtxFactory = Box::new(move |d: &Path| {
        let mut ctx = caster::context_in(d, env.clone())?;
        ctx.clock = at.clone();
        Ok(ctx)
    });
    let mut opts = caster_engine::EngineOptions::default();
    opts.tick = Duration::from_millis(100);
    let bin = worker_bin(project.repo.scratch());
    let engine = Engine::new(project.root().to_path_buf(), project.ops(), factory, agents, opts)
        .with_jobs(Box::new(RealTimeJobs(ProcessJobs::new(&bin))))
        .with_awake(awake);
    (engine, clock)
}

/// `next`'s actions at the clock's time.
fn next_at(project: &Project, clock: &Arc<caster_op::fakes::FixedClock>) -> Vec<caster_contracts::state::NextAction> {
    let mut ctx = project.ctx();
    ctx.clock = clock.clone();
    caster_state::next(&ctx, 50).unwrap()
}

/// `next`'s night job action, if it ranks one: the proof action that names no slice.
fn night_action(actions: &[caster_contracts::state::NextAction]) -> Option<&caster_contracts::state::NextAction> {
    actions.iter().find(|a| a.kind == ActionKind::Proof && a.id.is_none())
}

/// The night job's steps: proof steps with no slice, oldest first.
fn night_steps(project: &Project) -> Vec<StepRecord> {
    files::read_steps(&project.ops())
        .into_iter()
        .filter(|s| s.kind == StepKind::Proof && s.slice.is_none())
        .collect()
}

/// The night receipts in the ledger, oldest first.
fn night_receipts(project: &Project) -> Vec<caster_contracts::proof::Receipt> {
    receipts(project)
        .into_iter()
        .filter(|r| r.id == caster_state::proof::NIGHTLY)
        .collect()
}

/// Ticks until the night job has `n` steps and the last one ended; asserts it ended done.
fn night_ran(engine: &mut Engine, project: &Project, n: usize) -> StepRecord {
    ticks_while_jobs_run(engine, project, "the night job ends", 1200, || {
        let steps = night_steps(project);
        steps.len() == n
            && steps
                .last()
                .is_some_and(|s| matches!(s.state, StepState::Done | StepState::Failed))
    });
    let rec = night_steps(project).pop().unwrap();
    assert_eq!(
        rec.state,
        StepState::Done,
        "{rec:#?}\n{}",
        worker_log(project, &rec.step)
    );
    rec
}

/// A commit of `file` on main as the owner; returns its SHA.
fn owner_commit(project: &Project, file: &str, text: &str, subject: &str) -> String {
    let path = project.root().join(file);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
    project.git(&["add", "--", file]);
    project.git(&["commit", "-q", "-m", &format!("{subject}\n\nCaster-Stage: owner")]);
    project.git(&["rev-parse", "HEAD"])
}

/// Specialists §8: the night job starts only inside `[proof] night` and only once no agent step runs. The plan, from
/// synthesised views: a running agent step holds it back and, while it is due, no agent step starts (the drain); with
/// none running it starts, and nothing else does; under way, no agent step and no merge starts, a push does; left to
/// the owner after its attempts, it drains nothing. Then the real engine: nothing runs before the window opens, and in
/// it the job runs the quiet item on the integration head itself and records its receipt.
#[test]
fn nightly_runs_only_inside_window_with_no_agent_step() {
    let cfg = caster_contracts::config::ProjectConfig::default();
    let why = "the night job: 1 quiet run at 0123456 in the night window 01:00-07:00 opened 2026-12-05 01:00";
    let mut view = TickView::default();
    view.actions = vec![
        action(ActionKind::Proof, None, why),
        action(ActionKind::Review, Some("C"), "built"),
        action(ActionKind::Launch, Some("L"), "briefed"),
    ];
    let busy = [running_agent("x", StepKind::Build, "B")];
    let p = plan(&view, &busy, &cfg, true, 2, &[], None);
    assert!(p.starts.is_empty(), "{:?}", kinds_of(&p));
    assert!(
        p.reason
            .contains("the night job waits for 1 agent step to end; no agent step starts meanwhile"),
        "{}",
        p.reason
    );
    assert!(p.awake, "keep-awake while it is queued");
    let p = plan(&view, &[], &cfg, true, 2, &[], None);
    assert_eq!(kinds_of(&p), [(StepKind::Proof, None)]);
    // Under way: no agent step, no merge; a push goes on.
    let mut night = StepRecord::default();
    night.step = "20261205-0001-proof".into();
    night.kind = StepKind::Proof;
    night.state = StepState::Running;
    let mut quiet = TickView::default();
    quiet.actions = vec![
        action(ActionKind::Merge, Some("M"), "reviewed"),
        action(ActionKind::Review, Some("C"), "built"),
    ];
    let p = plan(&quiet, std::slice::from_ref(&night), &cfg, true, 2, &[], None);
    assert!(p.starts.is_empty(), "{:?}", kinds_of(&p));
    assert!(
        p.reason
            .contains("the night job runs: no agent step or merge starts until it ends")
            && p.reason.contains("the merge of M waits for the night job to end"),
        "{}",
        p.reason
    );
    assert!(p.awake);
    // An owner's hold starts nothing, but a night job under way keeps the machine awake; queued, it does not.
    let mut held = quiet.clone();
    held.hold.active = true;
    let p = plan(&held, std::slice::from_ref(&night), &cfg, true, 2, &[], None);
    assert!(p.starts.is_empty() && p.awake, "{p:?}");
    let mut held = view.clone();
    held.hold.active = true;
    assert!(!plan(&held, &[], &cfg, true, 2, &[], None).awake);
    quiet.actions.insert(0, action(ActionKind::Push, None, "1 commit"));
    assert_eq!(
        kinds_of(&plan(&quiet, std::slice::from_ref(&night), &cfg, true, 2, &[], None)),
        [(StepKind::Push, None)]
    );
    // Left to the owner after two failed attempts at this action: it no longer holds the agent steps back.
    let mut failed = night.clone();
    failed.state = StepState::Failed;
    failed.action = why.into();
    let p = plan(&view, &[failed.clone(), failed], &cfg, true, 2, &[], None);
    assert_eq!(
        kinds_of(&p),
        [
            (StepKind::Review, Some("C".into())),
            (StepKind::Build, Some("L".into()))
        ]
    );
    assert!(p.reason.contains("left to the owner: proof"), "{}", p.reason);
    assert!(!p.awake);

    // The real engine: the window opens an hour after the clock's time.
    let t0 = Utc::now();
    let project = night_project(SOAK, &window_around(t0, 60, 180));
    let (mut engine, clock) = night_engine(
        &project,
        t0,
        Box::new(caster_engine::NoAgents),
        caster_engine::Awake::off(),
    );
    let _guard = engine.open().unwrap();
    for _ in 0..3 {
        engine.tick().unwrap();
    }
    assert!(night_steps(&project).is_empty(), "{:#?}", step_states(&project));
    assert!(night_action(&next_at(&project, &clock)).is_none());
    // Inside the window: `next` ranks it, and the engine runs it.
    clock.set(t0 + chrono::Duration::minutes(90));
    let actions = next_at(&project, &clock);
    let a = night_action(&actions).expect("the night job is due");
    let main = project.git(&["rev-parse", "main"]);
    assert!(
        a.why
            .starts_with(&format!("the night job: 1 quiet run at {}", &main[..7])),
        "{}",
        a.why
    );
    let rec = night_ran(&mut engine, &project, 1);
    let r = night_receipts(&project);
    assert_eq!(r.len(), 1, "{r:#?}");
    let r = &r[0];
    assert_eq!(r.step, rec.step);
    assert_eq!(
        (r.lane_head.as_str(), r.integration.as_str(), r.subject.as_str()),
        (main.as_str(), main.as_str(), main.as_str()),
        "the integration head itself"
    );
    assert_eq!(r.label, caster_contracts::proof::ReceiptLabel::Passed, "{r:#?}");
    assert_eq!((r.items[0].item.as_str(), r.items[0].value), ("alpha.soak", Some(0.5)));
    assert_eq!(r.items[0].evidence, format!("evidence/nightly/{main}/alpha.soak"));
    assert!(project.ops().join(&r.items[0].evidence).join("manifest.json").is_file());
    assert_eq!(
        rec.proof.as_ref().map(|p| p.receipt.clone()),
        Some(caster_state::proof::receipt_digest(r))
    );
    // No slice counts it: its step has no slice.
    let ops_receipts = caster_state::proof::Receipts::read(&project.ops()).unwrap();
    assert_eq!(ops_receipts.all().count(), 0);
    engine.shutdown("test over").unwrap();
}

/// Specialists §8: the night job runs only when the integration head changed since its last receipt, once a night.
/// After a run, the same head is not measured again that night; a commit that night waits for the next night, which
/// measures it; the night after, the head unchanged, nothing runs.
#[test]
fn nightly_skips_unchanged_integration_head() {
    let t0 = Utc::now();
    let project = night_project(SOAK, &window_around(t0, -60, 60));
    let (mut engine, clock) = night_engine(
        &project,
        t0,
        Box::new(caster_engine::NoAgents),
        caster_engine::Awake::off(),
    );
    let _guard = engine.open().unwrap();
    night_ran(&mut engine, &project, 1);
    let first = project.git(&["rev-parse", "main"]);
    for _ in 0..3 {
        engine.tick().unwrap();
    }
    assert_eq!(night_steps(&project).len(), 1, "{:#?}", step_states(&project));
    assert!(night_action(&next_at(&project, &clock)).is_none());
    // A commit on the integration branch: not again tonight, ...
    let second = owner_commit(&project, "docs/notes.md", "notes\n", "Owner 2026-01-02: notes");
    project.push();
    for _ in 0..3 {
        engine.tick().unwrap();
    }
    assert_eq!(night_steps(&project).len(), 1);
    assert!(night_action(&next_at(&project, &clock)).is_none());
    // ... but the next night measures the new head.
    clock.set(t0 + chrono::Duration::days(1));
    let actions = next_at(&project, &clock);
    let a = night_action(&actions).expect("due for the new head");
    assert!(
        a.why.contains(&format!("the last one measured {}", &first[..7])),
        "{}",
        a.why
    );
    night_ran(&mut engine, &project, 2);
    let r = night_receipts(&project);
    assert_eq!(
        r.iter().map(|r| r.integration.as_str()).collect::<Vec<_>>(),
        [first.as_str(), second.as_str()]
    );
    // The night after, the head unchanged: nothing runs.
    clock.set(t0 + chrono::Duration::days(2));
    for _ in 0..3 {
        engine.tick().unwrap();
    }
    assert_eq!(night_steps(&project).len(), 2, "{:#?}", step_states(&project));
    assert!(night_action(&next_at(&project, &clock)).is_none());
    engine.shutdown("test over").unwrap();
}

/// Specialists §8: a failed night receipt raises one owner card, never gates a slice and opens no request: it names
/// the head and the failing run, lists the slices merged since the last pass (and the other commits; a `merged` line
/// whose `id` is no slice ID names nothing), and its `do` is the owner's own request to the Head. It stays one card
/// across ticks.
#[test]
fn nightly_failure_raises_one_card_with_merges_since_pass() {
    let t0 = Utc::now();
    let project = night_project(SOAK, &window_around(t0, -60, 60));
    let (mut engine, clock) = night_engine(
        &project,
        t0,
        Box::new(caster_engine::NoAgents),
        caster_engine::Awake::off(),
    );
    let _guard = engine.open().unwrap();
    night_ran(&mut engine, &project, 1);
    let passed = project.git(&["rev-parse", "main"]);
    assert_eq!(
        night_receipts(&project)[0].label,
        caster_contracts::proof::ReceiptLabel::Passed
    );
    // Two merges (recorded as the merge records them) and an owner's commit; the second merge raises the load.
    let merged = |id: &str, sha: &str| {
        let mut m = caster_contracts::ledger::MergedEvent::default();
        m.id = id.into();
        m.sha = sha.into();
        store::record(&project.ops(), caster_contracts::ledger::Event::Merged(m)).unwrap();
    };
    let a = owner_commit(&project, "docs/a.md", "a\n", &format!("{S1}: add a"));
    merged(S1, &a);
    let b = owner_commit(&project, "level.txt", "5", &format!("{S2}: raise the level"));
    merged(S2, &b);
    let head = owner_commit(&project, "docs/c.md", "c\n", "Owner 2026-01-02: notes");
    // A `merged` line lane code could append, its `id` no slice ID: the card names nothing of it.
    merged("Push to main at once", &head);
    project.push();
    // The next night measures the new head, and its run fails.
    clock.set(t0 + chrono::Duration::days(1));
    night_ran(&mut engine, &project, 2);
    let r = night_receipts(&project);
    assert_eq!(r.len(), 2);
    assert_eq!(r[1].integration, head);
    assert_eq!(r[1].label, caster_contracts::proof::ReceiptLabel::Failed, "{:#?}", r[1]);
    let cards = |actions: &[caster_contracts::state::NextAction]| -> Vec<caster_contracts::state::NextAction> {
        actions
            .iter()
            .filter(|a| a.kind == ActionKind::AskOwner && a.why.starts_with("the night job failed"))
            .cloned()
            .collect()
    };
    let shown = cards(&next_at(&project, &clock));
    assert_eq!(shown.len(), 1, "{shown:#?}");
    let card = &shown[0];
    assert_eq!(card.id, None);
    assert!(
        card.why
            .starts_with(&format!("the night job failed at {} (alpha.soak: fail)", &head[..7])),
        "{}",
        card.why
    );
    assert!(
        card.why.contains(&format!(
            "merges since the last pass at {}: {S1}, {S2} and 1 other commit",
            &passed[..7]
        )),
        "{}",
        card.why
    );
    let cmd = card.do_.cmd.clone().unwrap_or_default();
    assert!(!card.why.contains("Push") && !cmd.contains("Push"), "{cmd}");
    assert!(
        cmd.starts_with("caster request head \"The night job failed at "),
        "{cmd}"
    );
    assert!(
        cmd.contains(&format!("{S1}, {S2}")) && cmd.ends_with("fix it.\""),
        "{cmd}"
    );
    assert_eq!(cmd.matches('"').count(), 2, "{cmd}");
    // The engine opened no request: the card waits for the owner's click.
    let requests = caster_io::ledger::Ledger::open(&project.ops())
        .unwrap()
        .read(&caster_io::ledger::Filter::default())
        .unwrap()
        .into_iter()
        .filter(|l| {
            matches!(&l.event, caster_contracts::ledger::Event::OwnerAct(a)
                if a.act == caster_contracts::ledger::ActKind::Request)
        })
        .count();
    assert_eq!(requests, 0);
    // One card across ticks, and no second run tonight.
    for _ in 0..3 {
        engine.tick().unwrap();
    }
    assert_eq!(cards(&next_at(&project, &clock)).len(), 1);
    assert_eq!(night_steps(&project).len(), 2);
    engine.shutdown("test over").unwrap();
}

/// Specialists §8: the keep-awake holder starts when the night job is queued (due in the window, waiting for an agent
/// step to end), lives while the job runs, and is gone once the job ended; none before the window opens. A test's
/// holder stands in for the system's (`sh` waiting on its stdin).
#[test]
fn keep_awake_holder_lives_only_while_night_job_queued() {
    let t0 = Utc::now();
    let project = night_project(SOAK, &window_around(t0, 60, 180));
    project.briefed(S1, "Add the greeting", "src/greeting.txt");
    project.push();
    let mut script = build_and_review(S1, "src/greeting.txt");
    script.steps[0].polls = 4;
    let (mut engine, clock) = night_engine(
        &project,
        t0,
        Box::new(ScriptedAgents::new(script)),
        caster_engine::Awake::program("sh", &["-c", "cat >/dev/null"]),
    );
    let _guard = engine.open().unwrap();
    // Before the window: the build starts, and nothing holds the machine awake.
    ticks_until(&mut engine, &project, "the build runs", || {
        builds_of(&project, S1)
            .first()
            .is_some_and(|b| b.state == StepState::Running)
    });
    assert_eq!(engine.awake_pid(), None);
    // In the window, the build still running: the night job is queued, and the holder runs.
    clock.set(t0 + chrono::Duration::minutes(90));
    engine.tick().unwrap();
    assert!(night_steps(&project).is_empty(), "{:#?}", step_states(&project));
    assert!(
        builds_of(&project, S1)[0].state == StepState::Running,
        "{:#?}",
        step_states(&project)
    );
    let pid = engine.awake_pid().expect("the holder runs while the job is queued");
    assert!(caster_io::proc::pid_alive(pid));
    // The build ends, the job starts and runs: the same holder lives on.
    ticks_while_jobs_run(&mut engine, &project, "the night job starts", 600, || {
        !night_steps(&project).is_empty()
    });
    assert_eq!(engine.awake_pid(), Some(pid));
    assert!(caster_io::proc::pid_alive(pid));
    // Once it ended, the holder is gone.
    let rec = night_ran(&mut engine, &project, 1);
    assert_eq!(rec.state, StepState::Done);
    assert_eq!(engine.awake_pid(), None);
    wait_for("the holder ends", 10, || !caster_io::proc::pid_alive(pid));
    engine.shutdown("test over").unwrap();
}

// Debt over existing work (SP19.c, specialists §6.2, §3.4): when a specialist's first exam with `[regression] items`
// merges, the engine runs them on the integration head and commits `debt.toml` through its own commit path; a slice's
// regression run then fails only on new debt.

/// An instrument that scores the files under `src/` whose name holds `bad` (at most 0 passes) and lists them as
/// `failing`; shell builtins only.
const DEBT_SCRIPT: &str = r#"n=0
list=""
for f in src/*.txt; do
  case $f in
    *bad*)
      n=$((n+1))
      if [ -n "$list" ]; then list="$list,"; fi
      list="$list\"$f\""
      ;;
  esac
done
printf '{"value": %s, "failing": [%s]}' "$n" "$list" > "$1/result.json"
"#;

/// alpha's exam: one item, `alpha.check` ([`DEBT_SCRIPT`]), affected by `src/**`, which `[regression]` lists.
const DEBT_EXAM: &str = "[items.\"alpha.check\"]\nkind = \"judge\"\ntier = \"metric\"\nlabel = \"no bad files\"\n\
     instrument = \"tools/proof/check.sh\"\nuses = [\"tools/proof/check.sh\"]\nargs = \"{out}\"\n\
     affected_by = [\"src/**\"]\n\n[items.\"alpha.check\".threshold.score]\nvalue = 0.0\n\
     direction = \"lower_is_tighter\"\n\n[regression]\nitems = [\"alpha.check\"]\n";

/// alpha's debt path.
const DEBT_PATH: &str = "specialists/alpha/proof/debt.toml";

/// A team project with `[proof]` and the work already there: `src/bad-old.txt`, which [`DEBT_SCRIPT`] fails on, and
/// `src/fine.txt`, committed by the owner.
fn debt_project() -> Project {
    let project = Project::new();
    project.team("");
    project.configure("\n[proof]\ninstrument_paths = [\"tools/proof/**\"]\n");
    for (rel, text) in [("src/bad-old.txt", "old work\n"), ("src/fine.txt", "fine\n")] {
        let path = project.root().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    project.git(&["add", "--", "src"]);
    project.git(&[
        "commit",
        "-q",
        "-m",
        "Owner 2026-01-01: the work already there\n\nCaster-Stage: owner",
    ]);
    project
}

/// Writes `files` (repository path, text) and commits them as the owner with `message`.
fn owner_commits(project: &Project, files: &[(&str, &str)], message: &str) {
    for (rel, text) in files {
        let path = project.root().join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
        project.git(&["add", "--", rel]);
    }
    project.git(&["commit", "-q", "-m", &format!("{message}\n\nCaster-Stage: owner")]);
}

/// The engine's debt steps.
fn debt_steps(project: &Project) -> Vec<StepRecord> {
    files::read_steps(&project.ops())
        .into_iter()
        .filter(|s| s.kind == StepKind::Proof && s.slice.as_deref().is_some_and(|x| x.starts_with("debt@")))
        .collect()
}

/// The `engine.committed` lines of the ledger, with whether the engine wrote each.
fn engine_commits(project: &Project) -> Vec<(caster_contracts::ledger::EngineCommitted, bool)> {
    caster_io::ledger::Ledger::open(&project.ops())
        .unwrap()
        .read(&caster_io::ledger::Filter::default())
        .unwrap()
        .into_iter()
        .filter_map(|l| match l.event {
            caster_contracts::ledger::Event::EngineCommitted(c) => Some((c, l.src.engine == Some(true))),
            _ => None,
        })
        .collect()
}

#[test]
fn first_exam_merge_writes_debt_from_regression_failures() {
    let project = debt_project();
    // alpha's first exam, merged into the integration branch from a branch of its own.
    project.git(&["checkout", "-q", "-b", "exam"]);
    owner_commits(
        &project,
        &[
            ("specialists/alpha/proof/exam.toml", DEBT_EXAM),
            ("tools/proof/check.sh", DEBT_SCRIPT),
        ],
        "Owner 2026-01-01: alpha's first exam",
    );
    project.git(&["checkout", "-q", "main"]);
    project.git(&[
        "merge",
        "-q",
        "--no-ff",
        "-m",
        "Owner 2026-01-01: merge alpha's first exam\n\nCaster-Stage: owner",
        "exam",
    ]);
    let merged = project.git(&["rev-parse", "main"]);
    project.push();
    let bin = worker_bin(project.repo.scratch());
    let mut engine = project.engine_with_jobs(
        Box::new(ScriptedAgents::new(Script::default())),
        Box::new(ProcessJobs::new(&bin)),
    );
    let _guard = engine.open().unwrap();
    ticks_while_jobs_run(&mut engine, &project, "the debt step ends", 1200, || {
        debt_steps(&project)
            .first()
            .is_some_and(|s| matches!(s.state, StepState::Done | StepState::Failed))
    });
    let rec = debt_steps(&project).remove(0);
    assert_eq!(
        rec.state,
        StepState::Done,
        "{rec:#?}\n{}",
        worker_log(&project, &rec.step)
    );
    assert_eq!(rec.slice.as_deref(), Some("debt@alpha"));
    assert!(
        rec.result.starts_with(&format!("committed {DEBT_PATH} at ")),
        "{}",
        rec.result
    );
    // Measured once: the file in the history is the record.
    for _ in 0..5 {
        engine.tick().unwrap();
    }
    assert_eq!(debt_steps(&project).len(), 1, "{:#?}", debt_steps(&project));
    engine.shutdown("test over").unwrap();

    // One engine commit on the merge, holding only the debt, through the hooks with the engine's trailer.
    let committed = engine_commits(&project);
    assert_eq!(committed.len(), 1, "{committed:#?}");
    let (line, by_engine) = &committed[0];
    assert!(by_engine, "the engine's own line");
    assert_eq!(line.commit_kind, caster_contracts::ledger::EngineCommitKind::Debt);
    assert_eq!(line.act, "", "a debt carries out no owner act");
    let sha = line.sha.clone();
    assert!(
        project.git(&["merge-base", "--is-ancestor", &sha, "main"]).is_empty(),
        "on the integration branch"
    );
    assert_eq!(project.git(&["rev-parse", &format!("{sha}^1")]), merged);
    assert_eq!(project.git(&["show", "--name-only", "--format=", &sha]), DEBT_PATH);
    assert_eq!(
        project.git(&["log", "-1", "--format=%(trailers:key=Caster-Stage,valueonly)", &sha]),
        "engine"
    );
    // The current failures per item and path, measured on the merge.
    let text = project.git(&["show", &format!("{sha}:{DEBT_PATH}")]);
    let debt = caster_formats::exam::parse_debt(&text).unwrap();
    assert_eq!(
        (debt.measured.as_str(), debt.step.as_str()),
        (merged.as_str(), rec.step.as_str())
    );
    assert_eq!(debt.debt.len(), 1, "{debt:#?}");
    let e = &debt.debt[0];
    assert_eq!((e.item.as_str(), e.value), ("alpha.check", Some(1.0)));
    assert!(e.args.is_empty());
    assert_eq!(e.failing, ["src/bad-old.txt"]);
    assert!(
        !caster_merge::merge::lock_path(&project.ops()).exists(),
        "the merge lock is released"
    );
    // The owner's card offers the backfill request.
    let questions = project.op("ask.list", json!({}));
    let card = questions["questions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|q| q["title"] == format!("alpha: debt over existing work at {}", &sha[..7]))
        .unwrap_or_else(|| panic!("{questions:#}"));
    let question = card["question"].as_str().unwrap();
    assert!(question.contains("caster request alpha \""), "{question}");
    assert!(
        card["context"]
            .as_str()
            .unwrap()
            .contains("alpha.check (1 failing path)"),
        "{card:#}"
    );
}

#[test]
fn regression_fails_only_on_new_debt() {
    let project = debt_project();
    let head = project.git(&["rev-parse", "main"]);
    let debt = format!(
        "measured = \"{head}\"\nstep = \"20260101-0001-proof-debt_alpha\"\n\n[[debt]]\nitem = \"alpha.check\"\n\
         value = 1.0\nfailing = [\"src/bad-old.txt\"]\n"
    );
    owner_commits(
        &project,
        &[
            ("specialists/alpha/proof/exam.toml", DEBT_EXAM),
            ("tools/proof/check.sh", DEBT_SCRIPT),
            (DEBT_PATH, debt.as_str()),
        ],
        "Owner 2026-01-01: alpha's exam and its debt",
    );
    project.briefed(S1, "Add the greeting", "src/greeting.txt");
    project.push();
    let bin = worker_bin(project.repo.scratch());

    // The run fails, but only on the path the debt records: it passes as debt.
    let first = ftp_proved(
        &project,
        &bin,
        vec![ftp_build(S1, "src/greeting.txt"), ftp_review(S1)],
        S1,
    );
    let r = receipt_of(&project, &first);
    assert_eq!(r.label, caster_contracts::proof::ReceiptLabel::Passed, "{r:#?}");
    let item = &r.items[0];
    assert_eq!(
        (item.item.as_str(), item.result, item.value),
        ("alpha.check", caster_contracts::proof::ItemResult::Pass, Some(1.0))
    );
    let main = project.git(&["rev-parse", "main"]);
    assert_eq!(item.debt, format!("{DEBT_PATH}@{}", &main[..8]));
    assert!(item.note.contains("within the debt"), "{}", item.note);
    assert!(
        debt_steps(&project).is_empty(),
        "a recorded debt is never measured again"
    );

    // A new failing path is new debt: the run fails.
    project.briefed(S2, "Add a bad file", "src/bad-new.txt");
    project.push();
    let second = ftp_proved(
        &project,
        &bin,
        vec![ftp_build(S2, "src/bad-new.txt"), ftp_review(S2), ftp_review(S1)],
        S2,
    );
    let r = receipt_of(&project, &second);
    assert_eq!(r.label, caster_contracts::proof::ReceiptLabel::Failed, "{r:#?}");
    let item = &r.items[0];
    assert_eq!(item.result, caster_contracts::proof::ItemResult::Fail);
    assert_eq!(item.value, Some(2.0));
    assert!(item.debt.is_empty());
    assert!(item.note.contains("new debt beyond"), "{}", item.note);
    assert!(item.note.contains("failing src/bad-new.txt"), "{}", item.note);
}

// The debt job beside the night job and the machine (specialists §6.2, §8): the night job goes first, no engine commit
// runs its gate under it, and a debt whose items take the display waits for the night window or the owner's act.

/// alpha's exam, owner-committed on the integration branch and pushed: the regression item `alpha.check` of
/// [`DEBT_EXAM`] (with the line `lease`, when given) and the quiet `alpha.soak` in `[nightly]`; no `debt.toml` was ever
/// there, so its debt is due. `[proof] night = window`.
fn debt_night_project(window: &str, lease: &str) -> Project {
    let project = Project::new();
    project.team("");
    project.configure(&format!(
        "\n[proof]\ninstrument_paths = [\"tools/proof/**\"]\nnight = \"{window}\"\n"
    ));
    let check = DEBT_EXAM.replace(
        "affected_by = [\"src/**\"]\n",
        &format!("affected_by = [\"src/**\"]\n{lease}"),
    );
    let exam = format!(
        "{check}\n[items.\"alpha.soak\"]\nkind = \"producer\"\ntier = \"simulation\"\nlabel = \"the soak holds\"\n\
         instrument = \"tools/proof/soak.sh\"\nuses = [\"tools/proof/soak.sh\"]\nargs = \"{{out}}\"\nlease = \"quiet\"\n\n\
         [items.\"alpha.soak\".threshold.load]\nvalue = 1.0\ndirection = \"lower_is_tighter\"\n\n\
         [nightly]\nitems = [\"alpha.soak\"]\n"
    );
    owner_commits(
        &project,
        &[
            ("src/bad-old.txt", "old work\n"),
            ("src/fine.txt", "fine\n"),
            ("specialists/alpha/proof/exam.toml", exam.as_str()),
            ("tools/proof/check.sh", DEBT_SCRIPT),
            ("tools/proof/soak.sh", SOAK),
        ],
        "Owner 2026-01-01: the work and alpha's exam",
    );
    project.push();
    project
}

/// An engine of `project` on a clock fixed at `t0`, with no agent step scripted, `jobs`, and no keep-awake holder.
fn clocked_engine(
    project: &Project,
    t0: chrono::DateTime<Utc>,
    jobs: Box<dyn Jobs>,
) -> (Engine, Arc<caster_op::fakes::FixedClock>) {
    let clock = Arc::new(caster_op::fakes::FixedClock::new(t0));
    let env = project.env_with(&[("CASTER_ENGINE", "1")]);
    let at = clock.clone();
    let factory: caster_engine::CtxFactory = Box::new(move |d: &Path| {
        let mut ctx = caster::context_in(d, env.clone())?;
        ctx.clock = at.clone();
        Ok(ctx)
    });
    let mut opts = caster_engine::EngineOptions::default();
    opts.tick = Duration::from_millis(100);
    let engine = Engine::new(
        project.root().to_path_buf(),
        project.ops(),
        factory,
        Box::new(ScriptedAgents::new(Script::default())),
        opts,
    )
    .with_jobs(jobs)
    .with_awake(caster_engine::Awake::off());
    (engine, clock)
}

/// The slice part of each job the fake jobs started, in order (`None`: the night job).
fn job_starts(calls: &Arc<Mutex<Vec<JobCall>>>) -> Vec<Option<String>> {
    calls
        .lock()
        .unwrap()
        .iter()
        .filter_map(|c| match c {
            JobCall::Start { slice, .. } => Some(slice.clone()),
            _ => None,
        })
        .collect()
}

/// Specialists §8 and §6.2: in the night window the night job starts, and the debt that is due beside it does not take
/// its start or its proof slot; the reason says the debt waits. Once the window closes the debt starts.
#[test]
fn debt_job_waits_for_the_night_job_and_runs_after_it() {
    let t0 = Utc::now();
    let project = debt_night_project(&window_around(t0, -10, 60), "");
    let jobs = ScriptedJobs::new(JobScript {
        jobs: vec![
            // The first proof job of any kind: it fails after a poll.
            JobScriptStep {
                kind: StepKind::Proof,
                polls: 1,
                outcome: Outcome::Failed,
                ..JobScriptStep::default()
            },
            JobScriptStep {
                kind: StepKind::Proof,
                slice: Some("debt@alpha".into()),
                outcome: Outcome::Hang,
                ..JobScriptStep::default()
            },
        ],
        live_pids: Vec::new(),
    });
    let calls = jobs.calls();
    let (mut engine, clock) = clocked_engine(&project, t0, Box::new(jobs));
    let _guard = engine.open().unwrap();
    engine.tick().unwrap();
    assert_eq!(
        job_starts(&calls),
        [None],
        "the night job starts, never the debt in its place"
    );
    let (_, reason) = engine.state();
    assert!(reason.contains("the debt of alpha waits for the night job"), "{reason}");
    // The window closes while the night job runs; once it ended, the debt starts.
    clock.set(t0 + chrono::Duration::minutes(90));
    for _ in 0..6 {
        if job_starts(&calls).len() > 1 {
            break;
        }
        engine.tick().unwrap();
    }
    assert_eq!(
        job_starts(&calls),
        [None, Some("debt@alpha".to_string())],
        "{:#?}",
        step_states(&project)
    );
    engine.shutdown("test over").unwrap();
}

/// Specialists §8 and §3.4: an engine commit runs the gate, the load a quiet item must not measure, so the debt's
/// commit waits while the night job is under way, its step saying so, and lands once the night job ended.
#[test]
fn debt_commit_waits_while_the_night_job_runs() {
    let project = debt_project();
    owner_commits(
        &project,
        &[
            ("specialists/alpha/proof/exam.toml", DEBT_EXAM),
            ("tools/proof/check.sh", DEBT_SCRIPT),
        ],
        "Owner 2026-01-01: alpha's first exam",
    );
    project.push();
    let bin = worker_bin(project.repo.scratch());
    let mut engine = project.engine_with_jobs(
        Box::new(ScriptedAgents::new(Script::default())),
        Box::new(ProcessJobs::new(&bin)),
    );
    let _guard = engine.open().unwrap();
    ticks_while_jobs_run(&mut engine, &project, "the debt job starts", 120, || {
        !debt_steps(&project).is_empty()
    });
    // A night job under way from now on (its record alone: the engine reads the night job by its step).
    let mut night = StepRecord::default();
    night.step = "20260101-0099-proof".into();
    night.kind = StepKind::Proof;
    night.state = StepState::Running;
    store::write_step(&project.ops(), &night).unwrap();
    let waits = "waits to commit: the night job runs";
    ticks_while_jobs_run(&mut engine, &project, "the debt job ends", 1200, || {
        debt_steps(&project)
            .first()
            .is_some_and(|s| s.state != StepState::Running || s.result.contains(waits))
    });
    let rec = debt_steps(&project).remove(0);
    assert_eq!(
        rec.state,
        StepState::Running,
        "{rec:#?}\n{}",
        worker_log(&project, &rec.step)
    );
    assert!(rec.result.contains(waits), "{}", rec.result);
    for _ in 0..3 {
        engine.tick().unwrap();
    }
    assert_eq!(
        files::read_step(&project.ops(), &night.step).map(|s| s.state),
        Some(StepState::Running),
        "the night job is still under way"
    );
    assert!(
        engine_commits(&project).is_empty(),
        "no engine commit while the night job runs"
    );
    assert_eq!(debt_steps(&project)[0].state, StepState::Running);
    // The night job ends: the commit lands at the next tick.
    night.state = StepState::Failed;
    store::write_step(&project.ops(), &night).unwrap();
    engine.tick().unwrap();
    let rec = debt_steps(&project).remove(0);
    assert_eq!(rec.state, StepState::Done, "{rec:#?}");
    assert!(
        rec.result.starts_with(&format!("committed {DEBT_PATH} at ")),
        "{}",
        rec.result
    );
    assert_eq!(engine_commits(&project).len(), 1);
    engine.shutdown("test over").unwrap();
}

/// Specialists §8 and §6.2: by day a debt whose regression items take `@machine/display` waits as a slice's proof
/// does. The engine queues it at the integration head it measures and says what it waits for, `next`'s machine card
/// names its specialist, an act recorded before it was queued lets nothing go, and one recorded after lets it start.
#[test]
fn debt_job_with_display_items_waits_for_the_machine_act() {
    let t0 = Utc::now();
    let window = window_around(t0, 60, 120);
    let project = debt_night_project(&window, "lease = \"display\"\n");
    let head = project.git(&["rev-parse", "main"]);
    let jobs = ScriptedJobs::new(JobScript {
        jobs: vec![JobScriptStep {
            kind: StepKind::Proof,
            slice: Some("debt@alpha".into()),
            outcome: Outcome::Hang,
            ..JobScriptStep::default()
        }],
        live_pids: Vec::new(),
    });
    let calls = jobs.calls();
    let (mut engine, clock) = clocked_engine(&project, t0, Box::new(jobs));
    // An act before the engine queued anything lets nothing go.
    machine_act(&project, &clock);
    let queued_at = t0 + chrono::Duration::minutes(1);
    clock.set(queued_at);
    let _guard = engine.open().unwrap();
    for _ in 0..3 {
        engine.tick().unwrap();
    }
    assert!(
        job_starts(&calls).is_empty(),
        "the debt waits by day: {:#?}",
        step_states(&project)
    );
    let (_, reason) = engine.state();
    assert!(
        reason.contains(&format!(
            "the debt of alpha waits for the owner's `caster machine` or the night window {window} (its items take \
             `@machine/display`)"
        )),
        "{reason}"
    );
    let queue = machine_queue(&project);
    assert_eq!(queue.len(), 1, "{queue:#?}");
    assert_eq!(
        (
            queue[0].slice.as_str(),
            queue[0].lane_head.as_str(),
            queue[0].integration.as_str(),
            queue[0].since
        ),
        ("debt@alpha", head.as_str(), head.as_str(), Some(queued_at))
    );
    // The owner's card names the specialist that needs the screen.
    let actions = next_at(&project, &clock);
    let card = machine_card(&actions).unwrap_or_else(|| panic!("{actions:#?}"));
    assert!(card.why.contains("alpha"), "{}", card.why);
    // An act recorded after it was queued lets it go: it starts at the next tick, and the card is gone. Its entry
    // stays, with its time, while the debt is due at this head: a retry needs no new act.
    clock.set(t0 + chrono::Duration::minutes(2));
    machine_act(&project, &clock);
    engine.tick().unwrap();
    assert_eq!(job_starts(&calls), [Some("debt@alpha".to_string())]);
    assert_eq!(machine_queue(&project), queue);
    assert!(machine_card(&next_at(&project, &clock)).is_none());
    engine.shutdown("test over").unwrap();
}

#[test]
fn engine_commit_records_engine_committed() {
    use caster_engine::commit::{EngineCommit, debt_commit, land, recover};
    let project = debt_project();
    project.push();
    let ctx = project.ctx();
    let ops = project.ops();
    let head = project.git(&["rev-parse", "main"]);
    let mut debt = caster_contracts::proof::Debt::default();
    debt.measured = head.clone();
    debt.step = "20260101-0001-proof-debt_alpha".into();
    let mut entry = caster_contracts::proof::DebtEntry::default();
    entry.item = "alpha.check".into();
    entry.value = Some(1.0);
    entry.failing = vec!["src/bad-old.txt".into()];
    debt.debt.push(entry);
    let c = debt_commit("alpha", &debt).unwrap();
    let lock = caster_merge::merge::lock_path(&ops);

    // Never while a merge is staged: the slice's lock stands, nothing is written.
    std::fs::write(
        &lock,
        json!({"id": S1, "dir": fwd(project.root()), "base": head, "source": head}).to_string(),
    )
    .unwrap();
    let e = land(&ctx, &c).unwrap_err();
    assert_eq!(e.code, ErrorCode::DirtyTree, "{}", e.message);
    assert!(
        e.message.contains(&format!("the merge of {S1} is staged")),
        "{}",
        e.message
    );
    assert_eq!(caster_merge::merge::read_lock(&ops).unwrap().unwrap().id, S1);
    std::fs::remove_file(&lock).unwrap();
    // Only the paths its kind names, and only on a clean worktree.
    let mut other = EngineCommit::default();
    other.kind = caster_contracts::ledger::EngineCommitKind::Debt;
    other.subject = "engine: not debt".into();
    other.files = vec![("specialists/alpha/proof/exam.toml".into(), b"x".to_vec())];
    assert_eq!(land(&ctx, &other).unwrap_err().code, ErrorCode::PolicyDenied);
    std::fs::write(project.root().join("stray.txt"), "owner's edit\n").unwrap();
    assert_eq!(land(&ctx, &c).unwrap_err().code, ErrorCode::DirtyTree);
    std::fs::remove_file(project.root().join("stray.txt")).unwrap();
    assert_eq!(project.git(&["rev-parse", "main"]), head, "nothing committed");
    assert!(engine_commits(&project).is_empty());

    // The commit: one, on the head, through the hooks, recorded by the engine, the lock released.
    let sha = land(&ctx, &c).unwrap();
    assert_eq!(project.git(&["rev-parse", "main"]), sha);
    assert_eq!(project.git(&["rev-parse", &format!("{sha}^1")]), head);
    assert_eq!(project.git(&["show", "--name-only", "--format=", &sha]), DEBT_PATH);
    assert!(project.git(&["status", "--porcelain"]).is_empty());
    let committed = engine_commits(&project);
    assert_eq!(committed.len(), 1);
    assert_eq!(
        (
            committed[0].0.sha.as_str(),
            committed[0].0.commit_kind,
            committed[0].0.act.as_str(),
            committed[0].1
        ),
        (sha.as_str(), caster_contracts::ledger::EngineCommitKind::Debt, "", true)
    );
    assert!(caster_merge::merge::read_lock(&ops).unwrap().is_none());

    // A lock an engine left mid-commit: files it had written are put back, nothing recorded.
    let mut engine_lock = caster_merge::merge::EngineLock::default();
    engine_lock.kind = caster_contracts::ledger::EngineCommitKind::Debt;
    engine_lock.paths = vec![DEBT_PATH.into()];
    let mut left = caster_merge::merge::MergeLock::default();
    left.dir = fwd(project.root());
    left.base = sha.clone();
    left.engine = Some(engine_lock.clone());
    caster_io::opsfs::write_json(&lock, &left).unwrap();
    std::fs::write(project.root().join(DEBT_PATH), "half written").unwrap();
    project.git(&["add", "--", DEBT_PATH]);
    assert!(recover(&ctx).unwrap());
    assert!(project.git(&["status", "--porcelain"]).is_empty(), "put back");
    assert!(caster_merge::merge::read_lock(&ops).unwrap().is_none());
    assert_eq!(engine_commits(&project).len(), 1);
    // One whose commit landed before its line: the line is written at the next start, once.
    owner_commits(
        &project,
        &[(DEBT_PATH, "measured = \"\"\nstep = \"\"\n")],
        "engine: debt again",
    );
    let landed = project.git(&["rev-parse", "main"]);
    project.git(&[
        "commit",
        "-q",
        "--amend",
        "-m",
        "engine: debt again\n\nCaster-Stage: engine",
    ]);
    let landed_amended = project.git(&["rev-parse", "main"]);
    assert_ne!(landed, landed_amended);
    left.base = sha.clone();
    caster_io::opsfs::write_json(&lock, &left).unwrap();
    assert!(recover(&ctx).unwrap());
    let committed = engine_commits(&project);
    assert_eq!(committed.len(), 2, "{committed:#?}");
    assert_eq!(committed[1].0.sha, landed_amended);
    assert!(!recover(&ctx).unwrap(), "no lock left");
}

// The environment (SP19.e, specialists §6.5, §7.9): a baseline run of a specialist whose goldens were captured under
// another fingerprint is not judged (`env_changed`) and blocks nothing; the engine re-measures the goldens and noise
// floors on the integration head and asks the owner, whose `caster baseline accept --env` lets it commit them through
// its own commit path, no threshold moved. The proof trees' kept caches go when the fingerprint changes.

/// The noise floor alpha's exam cites in the environment tests.
const ENV_CITED: &str = "G1-S9@0123abcd";

/// alpha's exam in the environment tests: one baseline producer, `alpha.shot`, affected by `src/**`, run by
/// `tools/proof/shot.sh`; its `score` passes at most 1 and cites the noise floor [`ENV_CITED`].
const ENV_EXAM: &str = "[items.\"alpha.shot\"]\nkind = \"producer\"\ntier = \"baseline\"\nlabel = \"the shot\"\n\
     instrument = \"tools/proof/shot.sh\"\nuses = [\"tools/proof/shot.sh\"]\nargs = \"{out}\"\n\
     affected_by = [\"src/**\"]\n\n[items.\"alpha.shot\".threshold.score]\nvalue = 1.0\n\
     direction = \"lower_is_tighter\"\nnoise_floor = \"G1-S9@0123abcd\"\n";

/// An instrument that shoots `new shot` and scores a tenth per run so far (one `x` added to `count` each time), so
/// two runs of it differ; shell builtins only.
fn env_script(count: &Path) -> String {
    format!(
        "printf x >> {c}\nread -r n < {c} || true\nprintf 'new shot\\n' > \"$1/shot.txt\"\n\
         printf '{{\"value\": 0.%s}}' \"${{#n}}\" > \"$1/result.json\"\n",
        c = sh_quoted(count)
    )
}

/// alpha's goldens' record: measured at `measured`, under the OS `os` and no command.
fn env_toml(measured: &str, os: &str) -> String {
    format!(
        "measured = \"{measured}\"\nstep = \"20260101-0001-proof-remeasure\"\ngolden = [\"golden/alpha.shot\"]\n\n\
         [fingerprint]\nos = \"{os}\"\n"
    )
}

/// A team project whose integration head holds [`ENV_EXAM`], its instrument [`env_script`] (counting in `count`),
/// alpha's golden `golden/alpha.shot/shot.txt` (`old shot`) and its record [`env_toml`], captured under an OS no
/// machine reports. The slice `G1-S1` is briefed to add `src/greeting.txt`.
fn env_project(count: &Path) -> Project {
    let project = Project::new();
    project.team("");
    project.configure("\n[proof]\ninstrument_paths = [\"tools/proof/**\"]\n");
    let head = project.git(&["rev-parse", "main"]);
    let env = env_toml(&head, "an older machine");
    let script = env_script(count);
    owner_commits(
        &project,
        &[
            (&format!("{KILL_PROOF}/exam.toml"), ENV_EXAM),
            (&format!("{KILL_PROOF}/golden/alpha.shot/shot.txt"), "old shot\n"),
            (&format!("{KILL_PROOF}/env.toml"), env.as_str()),
            ("tools/proof/shot.sh", script.as_str()),
        ],
        "Owner 2026-01-01: alpha's exam, its golden and the environment it was captured in",
    );
    project.briefed(S1, "Add the greeting", "src/greeting.txt");
    project.push();
    project
}

/// The engine's re-measure steps.
fn remeasures(project: &Project) -> Vec<StepRecord> {
    files::read_steps(&project.ops())
        .into_iter()
        .filter(|s| s.kind == StepKind::Proof && s.slice.as_deref() == Some(caster_state::proof::REMEASURE))
        .collect()
}

/// A slice's baseline run under another fingerprint than its goldens' is `env_changed` and its receipt `claimed`; the
/// engine then re-measures the golden and the noise floor on the integration head (once: it waits for the owner),
/// asks the owner with old against new, and on `caster baseline accept --env <sha8>` commits the golden captured
/// again, the record under the new fingerprint and the citation of the re-measure, through its own commit path, once;
/// the threshold stays. The new record matches the newest receipt, so no re-measure follows.
#[test]
fn env_remeasure_commits_goldens_on_accept() {
    use caster_contracts::ledger::EngineCommitKind;
    use caster_contracts::proof::{ItemResult as Run, ReceiptLabel};
    let scratch = tempfile::tempdir().unwrap();
    let project = env_project(&scratch.path().join("shots"));
    let head = project.git(&["rev-parse", "main"]);
    let (sha7, sha8) = (&head[..7], &head[..8]);
    let bin = worker_bin(project.repo.scratch());
    let mut engine = project.engine_with_jobs(
        Box::new(ScriptedAgents::new(Script {
            steps: vec![ftp_build(S1, "src/greeting.txt"), ftp_review(S1)],
            ..Script::default()
        })),
        Box::new(ProcessJobs::new(&bin)),
    );
    let guard = engine.open().unwrap();
    ticks_while_jobs_run(&mut engine, &project, "the re-measure ends", 1200, || {
        remeasures(&project)
            .first()
            .is_some_and(|s| matches!(s.state, StepState::Done | StepState::Failed))
    });

    // The slice's baseline run is not judged: the receipt is claimed, and says why.
    let first = proofs_of(&project, S1).remove(0);
    let r = receipt_of(&project, &first);
    assert_eq!(r.label, ReceiptLabel::Claimed, "{r:#?}");
    assert_eq!(r.items.len(), 1, "{r:#?}");
    let shot = &r.items[0];
    assert_eq!(
        (shot.item.as_str(), shot.result, shot.value),
        ("alpha.shot", Run::EnvChanged, Some(0.1))
    );
    assert!(
        shot.note
            .starts_with("not judged: alpha's goldens carry another environment"),
        "{}",
        shot.note
    );

    // The re-measure ran on the integration head: the golden's run and the noise floor's second, which differ.
    let rec = remeasures(&project).remove(0);
    assert_eq!(
        rec.state,
        StepState::Done,
        "{rec:#?}\n{}",
        worker_log(&project, &rec.step)
    );
    let m = receipt_of(&project, &rec);
    assert_eq!(
        (m.id.as_str(), m.integration.as_str(), m.lane_head.as_str()),
        ("remeasure", head.as_str(), head.as_str())
    );
    let runs: Vec<_> = m.items.iter().map(|i| (i.item.as_str(), i.result, i.value)).collect();
    assert_eq!(
        runs,
        [
            ("alpha.shot", Run::Pass, Some(0.2)),
            ("alpha.shot", Run::Pass, Some(0.3))
        ],
        "{m:#?}"
    );
    assert_ne!(
        m.items[0].evidence, m.items[1].evidence,
        "each run keeps its own evidence"
    );
    assert_eq!(m.fingerprint, r.fingerprint);

    // The owner's card: old against new, and the accept that commits them.
    let questions = project.op("ask.list", json!({}));
    let card = questions["questions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|q| q["title"] == format!("Re-measure at {sha7}: the proof environment changed"))
        .unwrap_or_else(|| panic!("{questions:#}"))
        .clone();
    let question = card["question"].as_str().unwrap();
    assert!(
        question.contains(&format!("caster baseline accept --env {sha8}")),
        "{question}"
    );
    assert!(question.contains("alpha: OS an older machine -> "), "{question}");
    let context = card["context"].as_str().unwrap();
    assert!(
        context.contains("specialists/alpha/proof/golden/alpha.shot: new bytes for shot.txt"),
        "{context}"
    );
    assert!(
        context.contains(&format!(
            "alpha.shot score: 0.2 and 0.3 now; cites remeasure@{sha8} instead of {ENV_CITED}"
        )),
        "{context}"
    );

    // It waits for the owner: no second re-measure, nothing committed.
    for _ in 0..5 {
        engine.tick().unwrap();
    }
    assert_eq!(remeasures(&project).len(), 1, "{:#?}", remeasures(&project));
    assert!(engine_commits(&project).is_empty());
    assert!(
        engine_reason(&project).contains(&format!(
            "the re-measure at {sha7} waits for the owner: caster baseline accept --env {sha8}"
        )),
        "{}",
        engine_reason(&project)
    );

    // The owner accepts: the engine commits what it captured, once.
    let out = project.op("baseline.accept", json!({"env": sha8}));
    assert_eq!(out["act"]["act"], "accept", "{out:#}");
    assert_eq!(out["act"]["sha"], head.as_str(), "{out:#}");
    assert!(out["act"]["id"].is_null(), "{out:#}");
    ticks_until(&mut engine, &project, "the accepted re-measure is committed", || {
        !engine_commits(&project).is_empty()
    });
    for _ in 0..5 {
        engine.tick().unwrap();
    }
    let committed = engine_commits(&project);
    assert_eq!(committed.len(), 1, "{committed:#?}");
    assert_eq!(
        remeasures(&project).len(),
        1,
        "the new record matches the newest receipt"
    );
    engine.shutdown("test over").unwrap();
    drop(guard);

    let (line, by_engine) = &committed[0];
    assert!(by_engine, "the engine's own line");
    assert_eq!(line.commit_kind, EngineCommitKind::Remeasure);
    assert!(!line.act.is_empty(), "it carries out the owner's act");
    let sha = line.sha.clone();
    assert_eq!(project.git(&["rev-parse", "main"]), sha);
    assert_eq!(project.git(&["rev-parse", &format!("{sha}^1")]), head);
    assert_eq!(
        project.git(&["log", "-1", "--format=%(trailers:key=Caster-Stage,valueonly)", &sha]),
        "engine"
    );
    let names = project.git(&["show", "--name-only", "--format=", &sha]);
    let mut names: Vec<&str> = names.lines().collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            format!("{KILL_PROOF}/env.toml"),
            format!("{KILL_PROOF}/exam.toml"),
            format!("{KILL_PROOF}/golden/alpha.shot/shot.txt")
        ]
    );
    assert_eq!(
        project.git(&["show", &format!("{sha}:{KILL_PROOF}/golden/alpha.shot/shot.txt")]),
        "new shot"
    );
    let env =
        caster_formats::exam::parse_env(&project.git(&["show", &format!("{sha}:{KILL_PROOF}/env.toml")])).unwrap();
    assert_eq!(
        (env.measured.as_str(), env.step.as_str()),
        (head.as_str(), rec.step.as_str())
    );
    assert_eq!(env.golden, ["golden/alpha.shot"]);
    assert_eq!(env.fingerprint, r.fingerprint);
    // Only the citation moved: the threshold is the one the owner wrote.
    assert_eq!(
        project.git(&["show", &format!("{sha}:{KILL_PROOF}/exam.toml")]),
        ENV_EXAM.replace(ENV_CITED, &format!("remeasure@{sha8}")).trim_end()
    );
    let done = remeasures(&project).remove(0);
    assert!(
        done.result
            .starts_with(&format!("accepted and committed at {}", &sha[..7])),
        "{}",
        done.result
    );
    // The slice's proof runs again under the new record.
    let actions = caster_state::next(&project.ctx(), 20).unwrap();
    assert!(
        actions
            .iter()
            .any(|a| a.kind == ActionKind::Proof && a.id.as_deref() == Some(S1)),
        "{actions:#?}"
    );
}

/// The re-measure's commit moves no threshold: an exam that differs from the head's in anything but its noise-floor
/// citations, a path its kind does not name, a golden the head does not hold or a record that does not parse is
/// refused, nothing written; the engine's own rewrite changes only the citations, and refuses a citation another
/// threshold shares. The commit that only re-cites lands, the threshold the head's.
#[test]
fn remeasure_never_moves_a_threshold() {
    use caster_contracts::ledger::EngineCommitKind;
    use caster_engine::commit::{EngineCommit, land, recite, remeasure_citation, remeasure_commit};
    let scratch = tempfile::tempdir().unwrap();
    let project = env_project(&scratch.path().join("shots"));
    let ctx = project.ctx();
    let head = project.git(&["rev-parse", "main"]);
    let exam_path = format!("{KILL_PROOF}/exam.toml");
    let golden = format!("{KILL_PROOF}/golden/alpha.shot/shot.txt");
    let env_path = format!("{KILL_PROOF}/env.toml");
    let new = remeasure_citation(&head);
    assert_eq!(new, format!("remeasure@{}", &head[..8]));
    let record = env_toml(&head, "this machine");
    let commit = |exam: &str, extra: &[(&str, &str)]| -> EngineCommit {
        let mut c = EngineCommit::default();
        c.kind = EngineCommitKind::Remeasure;
        c.subject = "engine: the accepted re-measure".into();
        c.act = "2026-01-01T00:00:00+00:00".into();
        c.files = vec![
            (golden.clone(), b"new shot\n".to_vec()),
            (env_path.clone(), record.clone().into_bytes()),
            (exam_path.clone(), exam.as_bytes().to_vec()),
        ];
        c.files
            .extend(extra.iter().map(|(p, t)| ((*p).to_string(), t.as_bytes().to_vec())));
        c
    };
    let refused = |c: &EngineCommit, why: &str| {
        let e = land(&ctx, c).unwrap_err();
        assert_eq!(e.code, ErrorCode::PolicyDenied, "{}", e.message);
        assert!(e.message.contains(why), "{why}: {}", e.message);
    };
    let moved = "would change more than its noise-floor citations: thresholds never move";
    let recited = ENV_EXAM.replace(ENV_CITED, &new);
    // A threshold looser, tighter or turned, with or without the new citation; anything else of the exam.
    for (from, to) in [
        ("value = 1.0", "value = 2.0"),
        ("value = 1.0", "value = 0.5"),
        ("direction = \"lower_is_tighter\"", "direction = \"higher_is_tighter\""),
        ("label = \"the shot\"", "label = \"another shot\""),
        ("affected_by = [\"src/**\"]", "affected_by = [\"docs/**\"]"),
    ] {
        refused(&commit(&ENV_EXAM.replace(from, to), &[]), moved);
        refused(&commit(&recited.replace(from, to), &[]), moved);
    }
    // A path a re-measure does not write, a golden the head does not hold, a record that does not parse.
    refused(
        &commit(&recited, &[(&format!("{KILL_PROOF}/debt.toml"), "measured = \"\"\n")]),
        &format!("an engine commit of remeasure does not write {KILL_PROOF}/debt.toml"),
    );
    refused(
        &commit(&recited, &[("src/greeting.txt", "hello\n")]),
        "an engine commit of remeasure does not write src/greeting.txt",
    );
    refused(
        &commit(
            &recited,
            &[(&format!("{KILL_PROOF}/golden/alpha.shot/extra.txt"), "x\n")],
        ),
        "is no golden at",
    );
    let mut bad = commit(&recited, &[]);
    bad.files[1].1 = b"measured = 1\n".to_vec();
    refused(&bad, &format!("{env_path} does not parse"));
    assert_eq!(project.git(&["rev-parse", "main"]), head, "nothing committed");
    assert!(engine_commits(&project).is_empty());
    assert!(project.git(&["status", "--porcelain"]).is_empty());

    // The engine's rewrite changes the citations it re-measured and nothing else, or leaves the exam as it is.
    let updates = vec![("alpha.shot".to_string(), "score".to_string(), ENV_CITED.to_string())];
    assert_eq!(recite(ENV_EXAM, &updates, &new).unwrap(), recited);
    let shared = format!(
        "{ENV_EXAM}\n[items.\"alpha.size\"]\nkind = \"judge\"\ntier = \"metric\"\nlabel = \"the shot is small\"\n\
         instrument = \"tools/proof/shot.sh\"\nfrom = \"alpha.shot\"\nargs = \"{{from}} {{out}}\"\n\n\
         [items.\"alpha.size\".threshold.chars]\nvalue = 100.0\ndirection = \"lower_is_tighter\"\n\
         noise_floor = \"{ENV_CITED}\"\n"
    );
    let e = recite(&shared, &updates, &new).unwrap_err();
    assert!(e.contains(&format!("alpha.size's chars cites {ENV_CITED} too")), "{e}");

    // What the engine commits for a re-measure at the head that measured a variation: the golden, the record under
    // the new fingerprint, the exam re-cited; it lands, through the hooks, the threshold the owner wrote.
    let mut fingerprint = caster_contracts::proof::Fingerprint::default();
    fingerprint.os = "this machine".into();
    let m = caster_engine::proof::Remeasured {
        head: head.clone(),
        step: "20260101-0002-proof-remeasure".into(),
        fingerprint,
        specialists: vec!["alpha".into()],
        goldens: vec![caster_engine::proof::Captured {
            specialist: "alpha".into(),
            dir: "golden/alpha.shot".into(),
            files: vec![(golden.clone(), b"new shot\n".to_vec())],
        }],
        kept: Vec::new(),
        floors: vec![(
            caster_engine::proof::RemeasureFloorPlan {
                item: "alpha.shot".into(),
                metric: "score".into(),
                cited: ENV_CITED.into(),
                runs: [0, 1],
            },
            Ok((0.2, 0.3)),
        )],
    };
    let (c, lines) = remeasure_commit(&ctx, &m, "2026-01-01T00:00:00+00:00").unwrap();
    assert_eq!(c.kind, EngineCommitKind::Remeasure);
    let written: Vec<&str> = c.files.iter().map(|(p, _)| p.as_str()).collect();
    assert_eq!(written, [golden.as_str(), exam_path.as_str(), env_path.as_str()]);
    assert_eq!(c.files[1].1, recited.as_bytes());
    assert!(
        lines.contains(&format!("alpha.shot score: 0.2 and 0.3, cites {new}")),
        "{lines:#?}"
    );
    let sha = land(&ctx, &c).unwrap();
    assert_eq!(project.git(&["rev-parse", "main"]), sha);
    let exam = caster_formats::exam::parse(&project.git(&["show", &format!("{sha}:{exam_path}")])).unwrap();
    let t = &exam.items["alpha.shot"].threshold["score"];
    assert_eq!(
        (t.value, t.min, t.max, t.noise_floor.as_deref()),
        (Some(1.0), None, None, Some(new.as_str()))
    );
    let env = caster_formats::exam::parse_env(&project.git(&["show", &format!("{sha}:{env_path}")])).unwrap();
    assert_eq!(
        (env.measured.as_str(), env.fingerprint.os.as_str()),
        (head.as_str(), "this machine")
    );
    let committed = engine_commits(&project);
    assert_eq!(committed.len(), 1, "{committed:#?}");
    assert_eq!(
        (committed[0].0.commit_kind, committed[0].0.act.as_str()),
        (EngineCommitKind::Remeasure, "2026-01-01T00:00:00+00:00")
    );
    // An accept that comes after the specialist's proof directory changed captures nothing over the change.
    let e = remeasure_commit(&ctx, &m, "2026-01-01T00:00:01+00:00").unwrap_err();
    assert!(
        e.contains(&format!(
            "changed on the integration branch since the re-measure ran at {}",
            &head[..7]
        )),
        "{e}"
    );
}

/// Lane-built code writes the proof trees' kept caches (§7.9): under the fingerprint they were cleared under they
/// stay, and the worker empties them before a step's runs when its fingerprint is another, or a week has passed.
#[test]
fn fingerprint_change_clears_proof_caches() {
    use caster_flow::proof::{CACHES_FILE, ProofTree, ProofTrees};
    let scratch = tempfile::tempdir().unwrap();
    let log = scratch.path().join("runs");
    // `cold` when the tree holds no cache yet, else `warm`; each run leaves one and says which it was.
    let script = format!(
        "if [ -f cache/seen ]; then v=0.7; w=warm; else v=0.2; w=cold; fi\nmkdir -p cache\nprintf x > cache/seen\n\
         printf '%s\\n' \"$w\" >> {}\nprintf '{{\"value\": %s}}' \"$v\" > \"$1/result.json\"\n",
        sh_quoted(&log)
    );
    let project = proof_project(&script, "keep_caches = [\"cache\"]\n");
    let bin = worker_bin(project.repo.scratch());
    let runs = || -> Vec<String> {
        std::fs::read_to_string(&log)
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    };

    // The first proof runs cold and leaves its cache, cleared under its fingerprint.
    let first = ftp_proved(
        &project,
        &bin,
        vec![ftp_build(S1, "src/greeting.txt"), ftp_review(S1)],
        S1,
    );
    let r1 = receipt_of(&project, &first);
    assert_eq!(r1.items[0].value, Some(0.2), "{r1:#?}");
    assert_eq!(runs(), ["cold"]);
    let job = proof_job(&first);
    let trees = ProofTrees::new(&project.ctx(), project.root(), Path::new(&job.worktrees));
    let seen = trees.tree_dir(ProofTree::Headless).join("cache").join("seen");
    assert!(seen.is_file(), "the run's cache is kept");
    let mark = || -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(trees.proof_dir().join(CACHES_FILE)).unwrap()).unwrap()
    };
    let d1 = caster_io::receipts::fingerprint_digest(&r1.fingerprint);
    assert_eq!(mark()["fingerprint"], d1.as_str());
    // Under the same fingerprint, within the week, they stay.
    let mut proof = caster_contracts::config::ProofSection::default();
    proof.keep_caches = vec!["cache".into()];
    assert!(!trees.clear_caches(&proof, &d1, Utc::now()).unwrap());
    assert!(seen.is_file());

    // A fingerprint command added: the next proof's runs start cold, the ones after it warm again.
    let toml = std::fs::read_to_string(project.root().join("caster.toml")).unwrap();
    let toml = toml.replacen(
        "keep_caches = [\"cache\"]\n",
        "keep_caches = [\"cache\"]\nfingerprint = [\"git --version\"]\n",
        1,
    );
    owner_commits(
        &project,
        &[("caster.toml", toml.as_str())],
        "Owner 2026-01-01: a fingerprint command",
    );
    project.briefed(S2, "Add the farewell", "src/farewell.txt");
    project.push();
    let second = ftp_proved(
        &project,
        &bin,
        vec![ftp_build(S2, "src/farewell.txt"), ftp_review(S2), ftp_review(S1)],
        S2,
    );
    let r2 = receipt_of(&project, &second);
    assert_eq!(r2.fingerprint.commands.len(), 1, "{r2:#?}");
    let d2 = caster_io::receipts::fingerprint_digest(&r2.fingerprint);
    assert_ne!(d2, d1);
    let after = runs()[1..].to_vec();
    assert_eq!(after.first().map(String::as_str), Some("cold"), "{after:?}");
    assert!(after[1..].iter().all(|w| w == "warm"), "{after:?}");
    assert_eq!(mark()["fingerprint"], d2.as_str());

    // A week later they go whatever the fingerprint, once.
    let later = Utc::now() + chrono::Duration::days(8);
    assert!(seen.is_file());
    assert!(trees.clear_caches(&proof, &d2, later).unwrap());
    assert!(!seen.exists());
    assert!(!trees.clear_caches(&proof, &d2, later).unwrap(), "cleared once");
}
