//! The engine's behaviours (brief E1b): the lock, the tick's scheduling, the mechanical steps, the lane worktree,
//! stop and recovery, with the scripted fake `Agents` and real ops in a real repository.

mod common;

use caster_contracts::ErrorCode;
use caster_contracts::economy::Verdict;
use caster_contracts::engine::{EngineLock, EngineWord, StepAgent, StepKind, StepRecord, StepState};
use caster_contracts::ledger::Role;
use caster_contracts::state::ActionKind;
use caster_engine::scripted::{Call, Outcome, Script, ScriptStep, ScriptedAgents};
use caster_engine::{Engine, mech, plan, store};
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
    a.role = kind.role().unwrap_or(Role::Lane);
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
    let p = plan(&view, &[], &cfg, true, 2, &[]);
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
        kinds_of(&plan(&view, &busy, &cfg, true, 2, &[])),
        [(StepKind::Review, Some("D".into()))]
    );
    let mut wide = cfg.clone();
    wide.engine.max_agents = 4;
    assert_eq!(plan(&view, &[], &wide, true, 2, &[]).starts.len(), 4);

    // An owner hold starts nothing, mechanical steps included.
    let mut held = view.clone();
    held.actions.insert(0, action(ActionKind::Push, None, "1 commit"));
    held.hold.active = true;
    held.hold.reason = Some("lunch".into());
    let p = plan(&held, &[], &cfg, true, 2, &[]);
    assert!(p.starts.is_empty());
    assert_eq!(p.state, EngineWord::Held);
    assert!(p.reason.contains("lunch"), "{}", p.reason);

    // A budget hold starts no agent step; the mechanical push still runs, and ends the plan.
    let mut budget = view.clone();
    budget.verdict = Verdict::Hold;
    assert!(plan(&budget, &[], &cfg, true, 2, &[]).starts.is_empty());
    budget.actions.push(action(ActionKind::Push, None, "1 commit"));
    let p = plan(&budget, &[], &cfg, true, 2, &[]);
    assert_eq!(kinds_of(&p), [(StepKind::Push, None)]);
    assert_eq!(p.state, EngineWord::Held);
    // Without agents too, the reason stays the budget hold's.
    let p = plan(&budget, &[], &cfg, false, 2, &[]);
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
        kinds_of(&plan(&slow, &[], &cfg, true, 2, &[])),
        [(StepKind::Review, Some("C".into()))]
    );
    slow.verdict = Verdict::Go;
    let p = plan(&slow, &[], &cfg, true, 2, &[]);
    assert_eq!(
        kinds_of(&p),
        [(StepKind::Build, Some("A".into()))],
        "a launch ends the plan"
    );
    assert!(p.starts[0].launch);

    // Without agents, only mechanical steps; an action two steps already served is left to the owner.
    assert!(plan(&view, &[], &cfg, false, 2, &[]).starts.is_empty());
    let mut failed = running_agent("y", StepKind::Review, "C");
    failed.state = StepState::Failed;
    failed.action = "built".into();
    let twice = [failed.clone(), failed];
    assert_eq!(
        kinds_of(&plan(&view, &twice, &cfg, true, 2, &[])),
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

    let p = plan(&view, &steps, &cfg, true, 2, &[]);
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
    let p = plan(&view, &steps, &cfg, true, 2, &[]);
    assert_eq!(kinds_of(&p), [(StepKind::Build, Some(S3.into()))]);
    assert_eq!(p.state, EngineWord::Running);

    // Answered, the question blocks nothing (the step resumes at the tick's start).
    q.answer = Some("hello".into());
    view.questions = vec![q];
    view.actions.truncate(1);
    let p = plan(&view, &steps, &cfg, true, 2, &[]);
    assert_eq!(kinds_of(&p), [(StepKind::Build, Some(S2.into()))]);

    // The waiting step's own slice gets no second step.
    view.actions = vec![action(ActionKind::Review, Some(S1), "built")];
    assert!(plan(&view, &steps, &cfg, true, 2, &[]).starts.is_empty());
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
    let deadline = Instant::now() + Duration::from_secs(120);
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
    wait_for("the build to run", 120, || running().is_some());
    let build = running().unwrap().step;

    // The owner's stop: the engine cancels the build, records it, releases its lock.
    files::request_stop(&ops, Utc::now()).unwrap();
    let result = rx.recv_timeout(Duration::from_secs(60)).expect("the engine stops");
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
