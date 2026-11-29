//! The engine's behaviours (brief E1b): the lock, the tick's scheduling, the mechanical steps, the lane worktree,
//! stop and recovery, with the scripted fake `Agents` and real ops in a real repository.

mod common;

use caster_contracts::ErrorCode;
use caster_contracts::economy::Verdict;
use caster_contracts::engine::{EchoCheck, EngineLock, EngineWord, StepAgent, StepKind, StepRecord, StepState};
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
    project.team("");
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

/// Specialists §9.2 (SP2.c): the echo is asked only of a specialist's first step after the Claude Code version its
/// contract was confirmed on changes; on the same version it is not. An unknown version is asked every time and is
/// never recorded as confirmed; the other specialist's first step follows its own record, and a step of no
/// specialist is never asked.
#[test]
fn nonce_not_demanded_when_claude_version_unchanged() {
    let project = Project::new();
    project.team("");
    // Lanes that never report stay open: room for all of them.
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
