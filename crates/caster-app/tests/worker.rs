//! The worker and the events of docs/design/app.md §3.8 over the cockpit's golden world: a round that a command
//! computes is announced like the worker's, a forced round (F5) always is, and a job that panics leaves the worker
//! running.

mod common;

use caster_app::ipc::types::{Notice, ReadMarks, StatusChanged};
use caster_app::reads;
use caster_app::state::AppCore;
use caster_app::worker::{self, Emit, Job};
use common::*;
use serde_json::json;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

/// Records every event as a word, and panics in the first `projects:changed` when asked to.
#[derive(Default)]
struct Record {
    events: Mutex<Vec<String>>,
    panic_once: AtomicBool,
    tx: Mutex<Option<mpsc::Sender<String>>>,
    /// The read marks of every `status:changed`.
    marks: Mutex<Vec<ReadMarks>>,
}

impl Record {
    fn push(&self, e: String) {
        if let Some(tx) = self.tx.lock().unwrap().as_ref() {
            let _ = tx.send(e.clone());
        }
        self.events.lock().unwrap().push(e);
    }

    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.events.lock().unwrap())
    }
}

impl Emit for Record {
    fn projects_changed(&self, core: &AppCore) {
        let cards = core
            .projects_view()
            .projects
            .iter()
            .filter(|p| p.card.is_some())
            .count();
        self.push(format!("projects:{cards}"));
        if self.panic_once.swap(false, Ordering::SeqCst) {
            panic!("a test emitter that fails once");
        }
    }

    fn status_changed(&self, ev: &StatusChanged) {
        self.push(format!("status:{}", ev.project));
        self.marks.lock().unwrap().push(ev.marks.clone());
    }

    fn notice(&self, n: &Notice) {
        self.push(format!("notice:{}", n.text));
    }
}

#[test]
fn app_rounds_from_commands_and_forced_rounds_are_announced() {
    let app = App::new();
    let core = Arc::new(app.core);
    let rec = Arc::new(Record::default());
    core.set_emit(rec.clone());

    // The page asks for the status before the worker's first round: the round computed here is announced, with the
    // card in the list, because the worker's own round then finds nothing new.
    reads::project_status(&core, "demo").expect("a status");
    assert_eq!(rec.take(), vec!["projects:1", "status:demo"]);
    worker::round(&core, rec.as_ref(), "demo", false);
    assert!(rec.take().is_empty(), "an unchanged round is silent");
    reads::project_status(&core, "demo").expect("the last snapshot");
    assert!(rec.take().is_empty(), "the last snapshot is no round");

    // F5: a forced round is announced even when nothing changed.
    worker::round(&core, rec.as_ref(), "demo", true);
    assert_eq!(rec.take(), vec!["projects:1", "status:demo"]);
}

/// A registry write as the orchestrator's terminal makes it: `decision add` and `queue note` change no snapshot field.
fn write_op(app: &App, op: &str, input: serde_json::Value) {
    let vars = app
        .world
        .vars()
        .into_iter()
        .map(|(k, v)| (k, v.to_string_lossy().into_owned()))
        .collect();
    let mut opts = caster_op::GlobalOpts::default();
    opts.json = true;
    opts.project = Some(app.world.root().to_path_buf());
    let ctx = caster::app_context(&opts, caster_op::EnvFacts::from_vars(vars, true, true)).expect("a CLI context");
    caster::registry().run_json(&ctx, op, input).expect(op);
}

#[test]
fn app_decisions_and_queue_notes_are_announced_by_their_marks() {
    let app = App::new();
    let rec = Arc::new(Record::default());
    app.core.set_emit(rec.clone());
    reads::project_status(&app.core, "demo").expect("a status");
    rec.take();
    let first = rec
        .marks
        .lock()
        .unwrap()
        .last()
        .cloned()
        .expect("the first status carries marks");
    worker::round(&app.core, rec.as_ref(), "demo", false);
    assert!(rec.take().is_empty(), "an unchanged round is silent");

    // A queue note: the snapshot is the same, the queue's mark moved, so the round is announced.
    write_op(&app, "queue.note", json!({"text": "rerun the bench"}));
    worker::round(&app.core, rec.as_ref(), "demo", false);
    assert_eq!(rec.take(), vec!["projects:1", "status:demo"]);
    let after_note = rec.marks.lock().unwrap().last().cloned().unwrap();
    assert_ne!(after_note.queue, first.queue, "the queue's mark moved");
    assert_eq!(after_note.decisions, first.decisions, "the decisions' mark did not");

    // A decision moves the decisions' mark alone.
    write_op(&app, "decision.add", json!({"text": "Logs are JSON lines."}));
    worker::round(&app.core, rec.as_ref(), "demo", false);
    assert_eq!(rec.take(), vec!["projects:1", "status:demo"]);
    let after_decision = rec.marks.lock().unwrap().last().cloned().unwrap();
    assert_ne!(after_decision.decisions, after_note.decisions);
    assert_eq!(after_decision.queue, after_note.queue);
    worker::round(&app.core, rec.as_ref(), "demo", false);
    assert!(rec.take().is_empty(), "nothing new: silent again");
}

#[test]
fn app_worker_survives_a_panicking_job() {
    let app = App::new();
    let data = app.data_dir();
    let core = Arc::new(app.core);
    let rec = Arc::new(Record::default());
    rec.panic_once.store(true, Ordering::SeqCst);
    let (tx, rx) = mpsc::channel();
    *rec.tx.lock().unwrap() = Some(tx);

    // The worker thread runs every slot's first round at once; its emitter panics in that round.
    let jobs = worker::start(core.clone(), rec.clone());
    core.set_jobs(jobs);
    let wait = |want: &str| loop {
        let e = rx
            .recv_timeout(Duration::from_secs(120))
            .unwrap_or_else(|_| panic!("no {want} event"));
        if e.starts_with(want) {
            return e;
        }
    };
    wait("projects:");
    let notice = wait("notice:");
    assert!(notice.contains("the round of demo failed unexpectedly"), "{notice}");
    let log = std::fs::read_to_string(data.join("app.log")).expect("the failure is logged");
    assert!(log.contains(" worker INTERNAL: the round of demo"), "{log}");

    // The worker goes on: F5 runs a forced round, which is announced.
    reads::project_refresh(&core, Some("demo")).unwrap();
    assert_eq!(wait("projects:"), "projects:1");

    // The same on the calling thread, for a quota read and a round.
    worker::run_job(&core, rec.as_ref(), Job::Quota);
    rec.panic_once.store(true, Ordering::SeqCst);
    worker::run_job(
        &core,
        rec.as_ref(),
        Job::Round {
            project: "demo".into(),
            force: true,
        },
    );
    assert!(
        rec.take().iter().any(|e| e.starts_with("notice:the round of demo")),
        "the panic became a notice"
    );
}
