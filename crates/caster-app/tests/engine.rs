//! The engine's screens, Rust side (brief E4, docs/design/engine.md §8, §9): `engine_status` and `step_feed` over a
//! world whose ops dir holds an engine's records, snapshotted for the front-end tests; the engine acts (Start,
//! Resume, Stop) and Send answers through the owner check and the native confirm; and step arguments that are listed
//! step IDs, never paths.

mod common;

use caster_app::acts;
use caster_app::confirm::{Choice, FakeConfirm};
use caster_app::owner::OwnerFacts;
use caster_app::state::AppCore;
use caster_app::{feed, reads};
use caster_contracts::ErrorCode;
use caster_contracts::ledger::{ActKind, Event, Provenance};
use caster_contracts::session::FeedKind;
use caster_testkit::worlds::StatusDemo;
use chrono::{Duration, Utc};
use common::*;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The steps of the seeded engine, oldest first.
const PLAN: &str = "20261121-0001-plan";
const BRIEF: &str = "20261121-0002-brief-G1-S2";
const MERGE: &str = "20261121-0003-merge-G1-S1";
const BUILD: &str = "20261121-0004-build-G1-S2";

/// What the seeded engine is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Seed {
    /// A live engine (its lock taken on another host, so no process is checked) whose build step runs.
    Running,
    /// A live engine whose build step waits on Q1.
    Waiting,
    /// An engine that ended without a stop while its build step ran: no lock, its state still `running`.
    Interrupted,
    /// An engine the owner stopped.
    Stopped,
}

fn write(path: &Path, v: &Value) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, serde_json::to_string_pretty(v).unwrap()).unwrap();
}

/// One step record as the engine writes it.
fn step(id: &str, kind: &str, slice: Option<&str>, state: &str, agent: Option<(&str, &str)>, usd: f64) -> Value {
    let started = Utc::now() - Duration::minutes(12);
    let mut v = json!({
        "v": 1, "step": id, "kind": kind, "slice": slice, "attempt": 1, "state": state,
        "started_at": started, "ended_at": null, "action": format!("{kind} {}", slice.unwrap_or("the plan")),
        "questions": [], "result": "", "error": null, "recoveries": 0, "resumable": false,
    });
    if state == "done" {
        v["ended_at"] = json!(started + Duration::minutes(3));
        v["result"] = json!("done");
    }
    if let Some((role, model)) = agent {
        v["agent"] = json!({
            "role": role, "model": model, "session_id": format!("{id}-session"), "pid": null,
            "pid_started": null, "cwd": "",
        });
        v["cost"] = json!({"usd_estimate": usd, "input": 12000, "output": 800, "cache_read": 40000});
    }
    v
}

/// The stream of the build step: what its `claude -p` printed, as `stream-json` lines.
fn build_stream() -> String {
    let lines = [
        json!({"type": "system", "subtype": "init", "session_id": "s", "cwd": "."}),
        json!({"type": "assistant", "message": {"role": "assistant", "content": [
            {"type": "text", "text": "Reading the brief of **G1-S2**."}]}}),
        json!({"type": "assistant", "message": {"role": "assistant", "content": [
            {"type": "tool_use", "id": "toolu_01", "name": "Bash",
             "input": {"command": "cargo test -p greeting", "description": "Run the slice's tests"}}]}}),
        json!({"type": "user", "message": {"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": "toolu_01", "content": "test result: ok. 3 passed"}]}}),
        json!({"type": "assistant", "message": {"role": "assistant", "content": [
            {"type": "text", "text": "The greeting is in; running the gate."}]}}),
    ];
    lines.iter().map(|l| l.to_string() + "\n").collect()
}

/// Seeds the world's ops dir with an engine's records: the lock, the state, four steps and the build's stream.
fn seed(world: &StatusDemo, seed: Seed) -> PathBuf {
    let ops = ops_dir(world);
    let engine = caster_state::engine::dir(&ops);
    let started = Utc::now() - Duration::minutes(15);
    if matches!(seed, Seed::Running | Seed::Waiting) {
        write(
            &caster_state::engine::lock_path(&ops),
            &json!({"pid": 4242, "started_at": started, "host": "engine-host-elsewhere", "version": "0.1.0"}),
        );
    } else {
        let _ = std::fs::remove_file(caster_state::engine::lock_path(&ops));
    }
    let (word, reason) = match seed {
        Seed::Running | Seed::Interrupted => ("running", ""),
        Seed::Waiting => ("waiting", "every step left waits on your answers"),
        Seed::Stopped => ("stopped", "stopped by the owner"),
    };
    write(
        &caster_state::engine::state_path(&ops),
        &json!({
            "v": 1, "state": word, "reason": reason, "pid": 4242, "started_at": started,
            "running": if seed == Seed::Running { json!([BUILD]) } else { json!([]) },
            "last_tick": Utc::now(),
        }),
    );
    write(
        &caster_state::engine::step_path(&ops, PLAN),
        &step(PLAN, "plan", None, "done", Some(("planner", "claude-opus-5-5")), 0.42),
    );
    write(
        &caster_state::engine::step_path(&ops, BRIEF),
        &step(
            BRIEF,
            "brief",
            Some("G1-S2"),
            "done",
            Some(("brief_writer", "claude-sonnet-5")),
            0.18,
        ),
    );
    write(
        &caster_state::engine::step_path(&ops, MERGE),
        &step(MERGE, "merge", Some("G1-S1"), "done", None, 0.0),
    );
    let mut build = match seed {
        Seed::Waiting => step(
            BUILD,
            "build",
            Some("G1-S2"),
            "waiting_owner",
            Some(("lane", "claude-sonnet-5")),
            0.31,
        ),
        Seed::Stopped => step(
            BUILD,
            "build",
            Some("G1-S2"),
            "cancelled",
            Some(("lane", "claude-sonnet-5")),
            0.31,
        ),
        _ => step(
            BUILD,
            "build",
            Some("G1-S2"),
            "running",
            Some(("lane", "claude-sonnet-5")),
            0.31,
        ),
    };
    if seed == Seed::Waiting {
        build["questions"] = json!(["Q1"]);
        build["waiting_since"] = json!(Utc::now() - Duration::minutes(2));
        build["result"] = json!("waiting on the owner: Q1");
    }
    if seed == Seed::Stopped {
        build["resumable"] = json!(true);
    }
    write(&caster_state::engine::step_path(&ops, BUILD), &build);
    std::fs::write(caster_state::engine::stream_path(&ops, BUILD), build_stream()).unwrap();
    assert!(engine.is_dir());
    ops
}

/// The acts' world with its engine seeded, the app over it with a scripted confirm, and Q1 open.
struct Engine {
    world: StatusDemo,
    core: Arc<AppCore>,
    confirm: Arc<FakeConfirm>,
    ops: PathBuf,
}

impl Engine {
    fn new(s: Seed, choice: Choice) -> Self {
        Self::with(s, choice, &owner_facts())
    }

    fn with(s: Seed, choice: Choice, facts: &OwnerFacts) -> Self {
        let world = acts_world();
        let ops = seed(&world, s);
        let core = Arc::new(act_core(&world, facts));
        let confirm = Arc::new(FakeConfirm::new(choice));
        core.set_confirm(confirm.clone());
        Self {
            world,
            core,
            confirm,
            ops,
        }
    }

    fn reseed(&self, s: Seed) {
        seed(&self.world, s);
    }

    /// The `owner.act` lines of kind `release` in the ledger.
    fn releases(&self) -> usize {
        owner_acts(&self.world)
            .iter()
            .filter(|l| matches!(&l.event, Event::OwnerAct(a) if a.act == ActKind::Release))
            .count()
    }

    /// Nothing asked, nothing written: no dialog, no stop request, no start token, no release.
    fn untouched(&self) {
        assert!(self.confirm.shown().is_empty(), "no dialog opened");
        assert!(!caster_state::engine::stop_path(&self.ops).exists(), "no stop request");
        assert!(
            !caster_state::engine::start_token_path(&self.ops).exists(),
            "no start token"
        );
        assert_eq!(self.releases(), 0, "no release recorded");
    }
}

/// The time every redacted timestamp of these snapshots reads, so the front-end tests can count an elapsed time
/// from a clock they set.
const PINNED: &str = "2026-11-21T09:48:00Z";

/// [`redact`], then every `[time]` as [`PINNED`].
fn pinned(v: &Value) -> Value {
    match v {
        Value::String(s) if s == "[time]" => Value::String(PINNED.into()),
        Value::Array(a) => Value::Array(a.iter().map(pinned).collect()),
        Value::Object(m) => Value::Object(m.iter().map(|(k, x)| (k.clone(), pinned(x))).collect()),
        other => other.clone(),
    }
}

fn snap(name: &str, v: &Value, scratch: &Path) {
    insta::assert_json_snapshot!(name, pinned(&redact(v, scratch)));
}

/// The reads of the Engine panel and of Agents, snapshotted: the front-end tests answer `engine_status`,
/// `step_feed` and the engine's `project_status` from these (docs/design/app.md §6.3).
#[test]
fn engine_reads_answer_the_engine_panel_and_agents() {
    // A project that never ran an engine: stopped, no step, and no engine in its card.
    let fresh = acts_world();
    let core = act_core(&fresh, &owner_facts());
    let none = reads::engine_status(&core, "demo").unwrap();
    assert_eq!(
        (&none["state"], &none["live"], &none["steps"]),
        (&json!("stopped"), &json!(false), &json!([]))
    );
    assert!(reads::project_status(&core, "demo").unwrap().card.engine.is_none());
    snap("status_none", &none, fresh.scratch());

    let t = Engine::new(Seed::Running, Choice::Cancel);
    let scratch = t.world.scratch().to_path_buf();
    let core = &t.core;

    let running = reads::engine_status(core, "demo").unwrap();
    assert_eq!((&running["state"], &running["live"]), (&json!("running"), &json!(true)));
    let order: Vec<&str> = running["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["step"].as_str().unwrap())
        .collect();
    assert_eq!(order, [BUILD, MERGE, BRIEF, PLAN], "newest first");
    snap("status_running", &running, &scratch);

    let status = reads::project_status(core, "demo").unwrap();
    let engine = status.card.engine.clone().expect("the card carries the engine");
    assert!(engine.live && engine.running.len() == 1 && engine.running[0].step == BUILD);
    let mut card = json(&status);
    card["card"]["engine"]["running"][0]["age_min"] = json!(12);
    snap("project_status", &card, &scratch);

    let page = feed::step_page(core, "demo", BUILD, None).unwrap();
    let said: Vec<&str> = page.items.iter().map(|i| i.text.as_str()).collect();
    assert!(
        said.iter().any(|s| s.contains("running the gate")),
        "the step's stream is its feed: {said:?}"
    );
    assert!(
        page.items.iter().any(|i| i.kind == FeedKind::Tool),
        "with its tool calls"
    );
    assert_eq!((page.session.name.as_str(), page.session.live), (BUILD, true));
    snap("step_feed", &json(&page), &scratch);
    let none = feed::step_page(core, "demo", MERGE, None).unwrap();
    assert!(none.items.is_empty(), "a mechanical step has no stream");

    t.reseed(Seed::Waiting);
    let waiting = reads::engine_status(core, "demo").unwrap();
    assert_eq!(waiting["state"], "waiting");
    assert_eq!(waiting["waiting"][0]["step"], BUILD);
    assert_eq!(waiting["waiting"][0]["questions"], json!(["Q1"]));
    snap("status_waiting", &waiting, &scratch);

    t.reseed(Seed::Interrupted);
    let interrupted = reads::engine_status(core, "demo").unwrap();
    assert_eq!(
        (&interrupted["state"], &interrupted["interrupted"], &interrupted["live"]),
        (&json!("stopped"), &json!(true), &json!(false))
    );
    snap("status_interrupted", &interrupted, &scratch);

    // `--dump-ipc` answers them too, for the fixture build.
    t.reseed(Seed::Running);
    let d = reads::dump(core);
    assert_eq!(d["engine_status"]["demo"]["state"], "running");
    assert!(
        d["step_feed"]["demo"][BUILD]["items"]
            .as_array()
            .is_some_and(|a| !a.is_empty())
    );
}

/// The bar of brief E4: no app command starts or stops the engine or releases waiting steps without the owner
/// check and the native confirm. Refused before any dialog when owner acts are off; refused before the dialog when
/// there is nothing to do (Start while running, Stop while stopped, Send answers with no step waiting); Cancel
/// writes nothing; the one button runs the op, once, with the app's provenance.
#[test]
fn engine_acts_and_send_answers_need_the_owner_check_and_the_confirm() {
    // Owner acts off (an agent marker): each is refused with OWNER_ONLY and nothing is shown or written.
    let mut facts = owner_facts();
    facts.agent_markers = vec!["CLAUDECODE".into()];
    for s in [Seed::Running, Seed::Waiting, Seed::Interrupted] {
        let t = Engine::with(s, Choice::Act, &facts);
        for r in [
            acts::act_engine_start(&t.core, "demo").map(drop),
            acts::act_engine_stop(&t.core, "demo").map(drop),
            acts::act_release(&t.core, "demo").map(drop),
        ] {
            let e = r.expect_err("refused");
            assert_eq!(e.code, ErrorCode::OwnerOnly, "{e:?}");
            assert!(
                e.message.starts_with("owner acts are off in this app: "),
                "{}",
                e.message
            );
        }
        t.untouched();
    }

    // Nothing to do: refused before the dialog.
    let t = Engine::new(Seed::Running, Choice::Act);
    assert_eq!(
        acts::act_engine_start(&t.core, "demo").unwrap_err().code,
        ErrorCode::RunActive
    );
    assert_eq!(acts::act_release(&t.core, "demo").unwrap_err().code, ErrorCode::Usage);
    t.reseed(Seed::Stopped);
    assert_eq!(
        acts::act_engine_stop(&t.core, "demo").unwrap_err().code,
        ErrorCode::Usage
    );
    t.untouched();

    // Cancel writes nothing: no stop request, no start token, no release.
    let t = Engine::new(Seed::Running, Choice::Cancel);
    assert!(acts::act_engine_stop(&t.core, "demo").unwrap().cancelled);
    t.reseed(Seed::Waiting);
    assert!(acts::act_release(&t.core, "demo").unwrap().cancelled);
    t.reseed(Seed::Interrupted);
    assert!(acts::act_engine_start(&t.core, "demo").unwrap().cancelled);
    let shown = t.confirm.shown();
    assert_eq!(shown.len(), 3, "each act asked once");
    let stop = &shown[0];
    assert_eq!(stop.title, "Stop the engine · demo");
    assert_eq!(stop.buttons.ok.0, "Stop");
    assert!(
        stop.message.contains(&format!("{BUILD} (build G1-S2)")),
        "{}",
        stop.message
    );
    let release = &shown[1];
    assert_eq!(
        (release.title.as_str(), release.buttons.ok.0.as_str()),
        ("Send answers · demo", "Send answers")
    );
    assert!(
        release.message.contains(&format!("{BUILD} (build G1-S2) on Q1")),
        "{}",
        release.message
    );
    assert!(release.message.contains("takes its default"), "{}", release.message);
    assert!(!caster_state::engine::stop_path(&t.ops).exists());
    assert!(!caster_state::engine::start_token_path(&t.ops).exists());
    assert_eq!(t.releases(), 0);

    // Send answers: one `owner.act release` with the app's provenance, naming the waiting step.
    let t = Engine::new(Seed::Waiting, Choice::Act);
    let out = acts::act_release(&t.core, "demo").unwrap();
    let rec = out.recorded.expect("recorded");
    assert!(rec.recorded && rec.steps == [BUILD], "{rec:?}");
    assert_eq!(t.releases(), 1);
    let line = owner_acts(&t.world).pop().unwrap();
    let Event::OwnerAct(act) = &line.event else {
        panic!("not an owner act: {line:?}")
    };
    assert!(matches!(act.provenance, Some(Provenance::App(_))), "{line:?}");
    assert_eq!(t.confirm.shown().len(), 1);

    // Stop: the stop request is written, and the op returns once the engine let its lock go.
    let t = Engine::new(Seed::Running, Choice::Act);
    let ops = t.ops.clone();
    let engine = std::thread::spawn(move || {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while !caster_state::engine::stop_path(&ops).exists() {
            assert!(std::time::Instant::now() < until, "no stop request");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        std::fs::remove_file(caster_state::engine::lock_path(&ops)).unwrap();
    });
    let out = acts::act_engine_stop(&t.core, "demo").unwrap();
    engine.join().unwrap();
    let rec = out.recorded.expect("recorded");
    assert!(rec.was_running && rec.stopped && rec.pid == Some(4242), "{rec:?}");
    assert_eq!(t.confirm.shown().len(), 1);
}

/// Resume engine… is Start's op on an interrupted engine: its dialog says Resume, and names why.
#[test]
fn the_start_dialog_says_resume_only_when_interrupted() {
    let t = Engine::new(Seed::Interrupted, Choice::Cancel);
    assert!(acts::act_engine_start(&t.core, "demo").unwrap().cancelled);
    t.reseed(Seed::Stopped);
    assert!(acts::act_engine_start(&t.core, "demo").unwrap().cancelled);
    let shown = t.confirm.shown();
    assert_eq!(
        (shown[0].title.as_str(), shown[0].buttons.ok.0.as_str()),
        ("Resume the engine · demo", "Resume")
    );
    assert!(
        shown[0].message.contains("ended without a stop"),
        "{}",
        shown[0].message
    );
    assert_eq!(
        (shown[1].title.as_str(), shown[1].buttons.ok.0.as_str()),
        ("Start the engine · demo", "Start")
    );
}

/// A step argument is a listed step ID (docs/design/app.md §3.4 input rules): a path, a traversal, a name with a
/// separator, an over-long or empty ID, or a well-formed ID the project's engine never ran is `USAGE`, and nothing
/// outside `@ops/engine/steps/` is read.
#[test]
fn step_arguments_are_listed_step_ids() {
    let t = Engine::new(Seed::Running, Choice::Cancel);
    let outside = t.world.scratch().join("outside.jsonl");
    std::fs::write(&outside, build_stream()).unwrap();
    let outside_text = outside.to_string_lossy().into_owned();
    let bad = [
        "".to_string(),
        "../ledger".to_string(),
        "..\\ledger".to_string(),
        "steps/".to_string() + BUILD,
        ".hidden".to_string(),
        outside_text.clone(),
        outside_text.replace('\\', "/"),
        "C:".to_string(),
        "x".repeat(97),
        format!("{BUILD}.jsonl"),
        "20261121-0099-build-G9-S9".to_string(),
        "CON".to_string(),
        "NUL".to_string(),
        "con.x".to_string(),
        "com1".to_string(),
        "a:b".to_string(),
    ];
    for b in &bad {
        let e = feed::step_page(&t.core, "demo", b, None).unwrap_err();
        assert_eq!(e.code, ErrorCode::Usage, "{b:?}: {e:?}");
        assert!(e.message.chars().count() < 140, "the echo is clipped: {}", e.message);
    }
    // A Windows device name is refused by its shape, before any record is looked up.
    for b in ["CON", "NUL", "con.x", "com1", "a:b"] {
        let e = feed::step_page(&t.core, "demo", b, None).unwrap_err();
        assert!(e.message.ends_with("is not a step ID"), "{b:?}: {}", e.message);
    }
    assert_eq!(
        feed::step_page(&t.core, "nope", BUILD, None).unwrap_err().code,
        ErrorCode::Usage,
        "the project is a slot"
    );
    assert!(feed::step_page(&t.core, "demo", BUILD, None).is_ok());

    // The manifest types it as a step ID, capped, with no path-shaped name (the `app_ipc_takes_no_paths` bar).
    let m = caster_app::ipc::manifest::manifest();
    let cmd = m["commands"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "step_feed")
        .unwrap()
        .clone();
    let arg = cmd["args"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["name"] == "step")
        .unwrap()
        .clone();
    assert_eq!(arg["schema"]["x-input"], "step_id", "{arg:#}");
    assert_eq!(arg["schema"]["maxLength"], 96, "{arg:#}");
}
