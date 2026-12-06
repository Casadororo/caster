//! Live updates (docs/design/app.md §3.8) over the golden demo world, with the real file watcher: a change
//! that moves the state marks the project dirty, and nothing the app's own reads write does.

mod common;

use caster_app::reads::{self, READ_OPS};
use caster_app::state::AppCore;
use caster_app::watch::{POLL_EVERY, RESYNC_EVERY, Watch};
use caster_app::worker::Job;
use common::*;
use notify::event::{EventKind, Flag};
use serde_json::json;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Clears every dirty mark.
fn clear(core: &AppCore) {
    let later = Instant::now() + Duration::from_secs(3600);
    for s in core.slots() {
        s.take_if_due(later, false);
    }
}

fn dirty(core: &AppCore) -> Vec<String> {
    core.slots()
        .iter()
        .filter(|s| s.is_dirty())
        .map(|s| s.id.clone())
        .collect()
}

/// Lets the watcher deliver what it saw within `ms`, then says which projects are dirty.
fn settle(w: &mut Watch, core: &AppCore, ms: u64) -> Vec<String> {
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        w.pump(core, Duration::from_millis(50));
    }
    dirty(core)
}

fn ops_dir(core: &AppCore) -> PathBuf {
    core.slot("demo")
        .and_then(|s| s.watch.as_ref().and_then(|t| t.ops_dir.clone()))
        .expect("the demo project watches its ops dir")
}

#[test]
fn app_read_ops_do_not_mark_dirty() {
    let app = App::new();
    let core = Arc::new(app.core);
    let ops = ops_dir(&core);
    std::fs::create_dir_all(&ops).unwrap();
    let mut w = Watch::new(&core);
    assert!(
        w.polled().is_empty(),
        "every project is watched: {:?}",
        w.take_notices()
    );
    settle(&mut w, &core, 300);
    clear(&core);

    // Every read command, every registry read of the allowlist, and the worker's own round.
    for _ in 0..2 {
        reads::app_info(&core);
        reads::projects_list(&core);
        // The launcher's reads (§11): the mode and the list.
        caster_app::launcher::app_mode(&core);
        caster_app::launcher::launcher_view(&core);
        reads::project_status(&core, "demo").unwrap();
        reads::project_refresh(&core, None).unwrap();
        reads::settings_get(&core);
        reads::settings_set(&core, &json!({"theme": "dark"})).unwrap();
        let ctx = (core.slot("demo").unwrap().factory().unwrap())().unwrap();
        for op in READ_OPS {
            // The slice reads need an ID; the rest take their defaults.
            let input = if op.starts_with("slice.") || *op == "review.show" || *op == "proof.show" {
                json!({"id": "G1-S1"})
            } else {
                json!({})
            };
            // `review.show` of a slice without a review is NOT_FOUND; it still reads only.
            let _ = reads::run_read(&core, &ctx, op, input);
        }
        // The read screens' commands (D2), each as the frontend calls it.
        reads::owner_state(&core, "demo").unwrap();
        reads::questions(&core, "demo").unwrap();
        reads::slice_show(&core, "demo", "G1-S1").unwrap();
        reads::slice_explain(&core, "demo", "G1-S1").unwrap();
        let _ = reads::review_show(&core, "demo", "G1-S1");
        reads::budget(&core, "demo").unwrap();
        reads::quota(&core, "demo", caster_app::ipc::types::HistorySpan::Week).unwrap();
        reads::decisions(&core, "demo").unwrap();
        reads::queue_show(&core, "demo", None).unwrap();
        reads::queue_show(&core, "demo", Some("2026-01-02")).unwrap();
        reads::next_actions(&core, "demo").unwrap();
        // The evidence viewer's (SP15.e): G1-S1 has no receipt, so its file read is NOT_FOUND; it still reads only.
        reads::proof_show(&core, "demo", "G1-S1").unwrap();
        let _ = reads::evidence_file(&core, "demo", "G1-S1", 0, &"ab".repeat(20), "golden", 0);
        core.slot("demo").unwrap().round(true).unwrap();
        reads::dump(&core);
    }
    assert_eq!(
        settle(&mut w, &core, 700),
        Vec::<String>::new(),
        "a read marked a project dirty"
    );

    // What caster's reads and running agents write all the time never counts either.
    std::fs::write(ops.join("snapshot.json"), "{}").unwrap();
    std::fs::write(ops.join(".snapshot.json.1-0.tmp"), "{}").unwrap();
    std::fs::write(ops.join("hooks.log"), "x\n").unwrap();
    std::fs::create_dir_all(ops.join("runs/claude")).unwrap();
    std::fs::write(ops.join("runs/claude/G1-S1.jsonl"), "{}\n").unwrap();
    std::fs::create_dir_all(ops.join("txn/1")).unwrap();
    std::fs::write(ops.join("txn/1/journal.json"), "{}").unwrap();
    assert_eq!(
        settle(&mut w, &core, 700),
        Vec::<String>::new(),
        "an excluded file marked a project dirty"
    );

    // The control: a ledger entry, a run's start and a git ref move the state, and each marks the project.
    for change in [ops.join("ledger.jsonl"), ops.join("runs/claude/G1-S1.lock")] {
        clear(&core);
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&change)
            .unwrap();
        std::io::Write::write_all(&mut f, b"{}\n").unwrap();
        drop(f);
        assert_eq!(settle(&mut w, &core, 1500), ["demo"], "{}", change.display());
    }
    clear(&core);
    let git = core.slot("demo").unwrap().repo.join(".git");
    std::fs::write(
        git.join("refs/heads/watched-branch"),
        "0000000000000000000000000000000000000000\n",
    )
    .unwrap();
    assert_eq!(settle(&mut w, &core, 1500), ["demo"], "a ref moved");
}

#[test]
fn app_dirty_project_gets_one_debounced_round() {
    let app = App::new();
    let core = Arc::new(app.core);
    let ops = ops_dir(&core);
    std::fs::create_dir_all(&ops).unwrap();
    let (tx, rx) = std::sync::mpsc::channel();
    core.set_jobs(tx);
    let mut w = Watch::new(&core);
    let mut polls = std::collections::BTreeMap::new();
    let end = Instant::now() + Duration::from_millis(300);
    while Instant::now() < end {
        w.step(&core, Duration::from_millis(50), &mut polls);
    }
    clear(&core);
    while rx.try_recv().is_ok() {}

    // A burst of writes to the ledger: the focused project gets one round, after 300 ms of quiet.
    let started = Instant::now();
    for _ in 0..5 {
        std::fs::write(ops.join("ledger.jsonl"), "{}\n").unwrap();
        std::thread::sleep(Duration::from_millis(40));
    }
    let mut jobs = Vec::new();
    while Instant::now() < started + Duration::from_millis(1500) {
        w.step(&core, Duration::from_millis(50), &mut polls);
        jobs.extend(rx.try_iter());
    }
    assert_eq!(
        jobs,
        [caster_app::worker::Job::Round {
            project: "demo".into(),
            force: false
        }]
    );
    assert!(!core.slot("demo").unwrap().is_dirty());
}

/// Steps the watch thread for `ms` and returns the rounds it queued.
fn step_for(w: &mut Watch, core: &AppCore, rx: &std::sync::mpsc::Receiver<Job>, ms: u64) -> Vec<Job> {
    let mut polls = BTreeMap::new();
    let mut jobs = Vec::new();
    let end = Instant::now() + Duration::from_millis(ms);
    while Instant::now() < end {
        w.step(core, Duration::from_millis(50), &mut polls);
        jobs.extend(rx.try_iter());
    }
    jobs
}

fn round(project: &str) -> Job {
    Job::Round {
        project: project.into(),
        force: false,
    }
}

#[test]
fn app_watch_registers_folders_that_appear_after_start() {
    let app = App::new();
    let core = Arc::new(app.core);
    let ops = ops_dir(&core);
    let git = core.slot("demo").unwrap().repo.join(".git");
    // No gate run yet, and caster has not written the ops dir yet.
    let _ = std::fs::remove_dir_all(git.join("caster"));
    let _ = std::fs::remove_dir_all(&ops);
    let (tx, rx) = std::sync::mpsc::channel();
    core.set_jobs(tx);
    let mut w = Watch::new(&core);
    assert!(w.polled().is_empty(), "{:?}", w.take_notices());
    let before = w.registered("demo");
    assert!(before.contains(&git), "{before:?}");
    assert!(!before.contains(&git.join("caster")) && !before.contains(&ops));
    step_for(&mut w, &core, &rx, 300);
    clear(&core);

    // The first gate run creates caster/gate.log: the folder is registered and the project gets its round.
    std::fs::create_dir_all(git.join("caster")).unwrap();
    std::fs::write(git.join("caster/gate.log"), "ok\n").unwrap();
    assert_eq!(
        step_for(&mut w, &core, &rx, 1500),
        [round("demo")],
        "the first gate run"
    );
    assert!(w.registered("demo").contains(&git.join("caster")));
    // A later gate run is seen through the new registration.
    std::fs::write(git.join("caster/gate.log"), "ok\nok\n").unwrap();
    assert_eq!(step_for(&mut w, &core, &rx, 1500), [round("demo")], "a later gate run");

    // caster's first write creates the ops dir, which has no watched parent: the periodic resync finds it.
    std::fs::create_dir_all(&ops).unwrap();
    std::fs::write(ops.join("ledger.jsonl"), "{}\n").unwrap();
    let ms = u64::try_from((RESYNC_EVERY + Duration::from_millis(1500)).as_millis()).unwrap();
    assert_eq!(
        step_for(&mut w, &core, &rx, ms),
        [round("demo")],
        "the ops dir appeared"
    );
    assert!(w.registered("demo").contains(&ops));
    std::fs::write(ops.join("questions.md"), "# Q\n").unwrap();
    assert_eq!(
        step_for(&mut w, &core, &rx, 1500),
        [round("demo")],
        "a change in the new ops dir"
    );
}

#[test]
fn app_watch_rescan_marks_every_project() {
    let app = App::new();
    let core = Arc::new(app.core);
    let mut w = Watch::new(&core);
    clear(&core);
    let lost = notify::Event::new(EventKind::Other).set_flag(Flag::Rescan);
    assert_eq!(w.apply(&core, Ok(lost)), core.slots().len());
    assert_eq!(dirty(&core), ["demo"]);
    assert!(w.polled().is_empty());
}

#[test]
fn app_watch_failure_falls_back_to_polling_once() {
    let app = App::new();
    let core = Arc::new(app.core);
    let (tx, rx) = std::sync::mpsc::channel();
    core.set_jobs(tx);
    let mut w = Watch::new(&core);
    assert!(w.polled().is_empty());
    assert!(w.take_notices().is_empty());

    // A failure without paths concerns every project: each is polled and reported once.
    assert_eq!(w.apply(&core, Err(notify::Error::generic("too many handles"))), 0);
    assert_eq!(w.apply(&core, Err(notify::Error::generic("again"))), 0);
    assert_eq!(w.polled().iter().collect::<Vec<_>>(), ["demo"]);
    let notices = w.take_notices();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].contains("polling every 5 s"), "{notices:?}");

    // A polled project gets a round once its period passed, and not again before the next one.
    clear(&core);
    while rx.try_recv().is_ok() {}
    let mut polls = BTreeMap::new();
    polls.insert("demo".to_string(), Instant::now().checked_sub(POLL_EVERY).unwrap());
    w.step(&core, Duration::from_millis(10), &mut polls);
    w.step(&core, Duration::from_millis(10), &mut polls);
    assert_eq!(rx.try_iter().collect::<Vec<_>>(), [round("demo")]);
}
