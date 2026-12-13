//! The owner acts of docs/design/app.md §4.1 to §4.3 and §6.1 (D5a), as brief E2 left them (docs/design/engine.md
//! §7): with a scripted confirm and a recording terminal, Cancel writes nothing, the one button records one act with
//! provenance `app`, and no act tells a session; every act is refused under agent markers, an agent ancestor, a
//! version skew, an invalid config or without a launch proof; and a secret is refused before the dialog opens.

mod common;

use caster_app::acts;
use caster_app::confirm::{Buttons, Choice, FakeConfirm};
use caster_app::ipc::types::OwnerCheck;
use caster_app::launch::{self, LaunchProof, ParentFacts};
use caster_app::owner::OwnerFacts;
use caster_app::send::RecordingDeliver;
use caster_app::state::AppCore;
use caster_app::worker::Emit;
use caster_contracts::ledger::{ActKind, Event, LedgerLine, MergeRefused, Provenance, Source};
use caster_contracts::{CasterError, ErrorCode};
use caster_testkit::worlds::StatusDemo;
use common::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use tauri::ipc::{CallbackFn, InvokeBody};
use tauri::test::{INVOKE_KEY, get_ipc_response, mock_builder};
use tauri::webview::InvokeRequest;

/// A world, the app over it with a scripted confirm, a recording terminal and a live orchestrator session, and one
/// open question (Q1, options a and b, default a).
struct Acts {
    world: StatusDemo,
    core: Arc<AppCore>,
    confirm: Arc<FakeConfirm>,
    deliver: Arc<RecordingDeliver>,
}

impl Acts {
    fn new(choice: Choice) -> Self {
        Self::with(choice, &owner_facts(), true)
    }

    /// With the owner check's facts and whether an orchestrator session is live.
    fn with(choice: Choice, facts: &OwnerFacts, session: bool) -> Self {
        let world = acts_world();
        ask(&world);
        let core = Arc::new(act_core(&world, facts));
        let list = if session {
            vec![orchestrator(world.root())]
        } else {
            Vec::new()
        };
        core.sessions.set_source(Arc::new(FixedSessions(list)));
        let confirm = Arc::new(FakeConfirm::new(choice));
        let deliver = Arc::new(RecordingDeliver::default());
        core.set_confirm(confirm.clone());
        core.set_deliver(deliver.clone());
        Self {
            world,
            core,
            confirm,
            deliver,
        }
    }

    fn acts(&self) -> Vec<LedgerLine> {
        owner_acts(&self.world)
    }

    /// Nothing was asked, written or opened.
    fn untouched(&self) {
        assert!(self.confirm.shown().is_empty(), "no dialog opened");
        assert!(self.acts().is_empty(), "no act recorded");
        assert!(self.deliver.copies().is_empty(), "nothing copied");
    }
}

/// Adds Q1 to the world's questions, as the orchestrator would.
fn ask(world: &StatusDemo) {
    let mut opts = caster_op::GlobalOpts::default();
    opts.json = true;
    opts.project = Some(world.root().to_path_buf());
    let ctx = caster::app_context(&opts, world.env_facts()).expect("a CLI context");
    caster::registry()
        .run_json(
            &ctx,
            "ask.add",
            json!({
                "title": "Retry policy",
                "question": "How should the client retry failed calls?",
                "options": ["a=Fixed delay, 3 tries", "b=Exponential backoff, 5 tries"],
                "default": "a",
            }),
        )
        .expect("the question is added");
}

/// A merge refusal for protected paths, as `merge stage` appends it.
fn refuse_merge(world: &StatusDemo, id: &str, paths: &[&str]) {
    refuse_merge_at(world, id, paths, "");
}

/// The same refusal naming the commit it refused, as the 0.3 merge stage records it.
fn refuse_merge_at(world: &StatusDemo, id: &str, paths: &[&str], sha: &str) {
    let mut r = MergeRefused::default();
    r.id = id.into();
    r.sha = sha.into();
    r.code = "PROTECTED_PATH_TOUCHED".into();
    r.paths = paths.iter().map(|p| (*p).to_string()).collect();
    caster_io::ledger::Ledger::open(&ops_dir(world))
        .unwrap()
        .append(Event::MergeRefused(r), Source::default())
        .unwrap();
}

/// The act of a ledger line, with its provenance and source checked: `{app:{}}` and `{app: true}`.
fn app_act(line: &LedgerLine) -> &caster_contracts::ledger::OwnerAct {
    let Event::OwnerAct(a) = &line.event else {
        panic!("not an owner act: {line:?}")
    };
    assert!(
        matches!(a.provenance, Some(Provenance::App(_))),
        "provenance app: {line:?}"
    );
    assert_eq!(line.src.app, Some(true), "source app: {line:?}");
    a
}

fn code(r: Result<impl std::fmt::Debug, CasterError>) -> ErrorCode {
    r.expect_err("refused").code
}

#[test]
fn app_act_cancel_writes_nothing() {
    let t = Acts::new(Choice::Cancel);
    let questions = std::fs::read_to_string(t.world.root().join("docs/process/questions.md")).ok();
    let out = acts::act_answer(&t.core, "demo", 1, "b (Exponential backoff, 5 tries)").unwrap();
    assert!(out.cancelled && out.recorded.is_none(), "{out:?}");
    assert!(acts::act_hold(&t.core, "demo", Some("ci red")).unwrap().cancelled);
    assert!(acts::act_signoff(&t.core, "demo", "first", None).unwrap().cancelled);
    assert!(acts::queue_note(&t.core, "demo", "rerun the bench").unwrap().cancelled);
    assert_eq!(t.confirm.shown().len(), 4, "each act asked once");
    assert!(t.acts().is_empty(), "Cancel records nothing");
    assert!(t.deliver.copies().is_empty(), "and copies nothing");
    assert_eq!(
        std::fs::read_to_string(t.world.root().join("docs/process/questions.md")).ok(),
        questions,
        "the questions file is unchanged"
    );
    let queue = ops_dir(&t.world).join("queue");
    assert!(
        std::fs::read_dir(&queue).map(|d| d.count() == 0).unwrap_or(true),
        "no queue note"
    );
    let open = acts::act_answer(&t.core, "demo", 1, "a").unwrap();
    assert!(open.cancelled, "Q1 is still open");
}

/// Engine §7 (brief E2): an answer only records. The confirm offers one button and Cancel and says what is written,
/// never a session or a line to paste; the button records one `owner.act` with provenance app, and though an
/// orchestrator session is live, no terminal opens and the outcome carries no hand-off. Every other act is the same.
#[test]
fn answer_records_only_and_tells_nobody() {
    let t = Acts::new(Choice::Act);
    let out = acts::act_answer(&t.core, "demo", 1, "b (Exponential backoff, 5 tries)").unwrap();
    assert!(!out.cancelled, "{out:?}");
    let rec = out.recorded.clone().expect("the answer is recorded");
    assert!(rec.recorded && rec.n == 1);
    let value = json(&out);
    let keys: Vec<&String> = value.as_object().unwrap().keys().collect();
    assert_eq!(keys, ["cancelled", "recorded"], "no hand-off in the outcome: {value}");
    let lines = t.acts();
    assert_eq!(lines.len(), 1, "one act");
    let a = app_act(&lines[0]);
    assert_eq!(
        (a.act, a.question, a.answer.as_deref()),
        (ActKind::Answer, Some(1), Some("b (Exponential backoff, 5 tries)"))
    );
    assert!(t.deliver.copies().is_empty(), "nothing copied");

    // The dialog says what is written, with one button and Cancel.
    let shown = t.confirm.shown();
    assert_eq!(shown.len(), 1);
    let req = &shown[0];
    assert_eq!(req.title, "Answer question 1 · demo");
    assert!(
        req.message
            .contains("Q1 Retry policy\nAnswer: b (Exponential backoff, 5 tries)"),
        "{}",
        req.message
    );
    assert!(req.message.contains("(provenance: app)"), "{}", req.message);
    for word in ["tell", "paste", "a3f9c2", "[app]"] {
        assert!(!req.message.contains(word), "{word}: {}", req.message);
    }
    assert_eq!(
        req.buttons,
        Buttons {
            ok: ("Answer".into(), Choice::Act),
            cancel: "Cancel".into()
        }
    );

    // The question is answered now: a second answer is refused before any dialog.
    assert_eq!(code(acts::act_answer(&t.core, "demo", 1, "a")), ErrorCode::Usage);
    assert_eq!(t.confirm.shown().len(), 1);

    // The other acts: one button each, and nobody told.
    acts::act_hold(&t.core, "demo", Some("ci red")).unwrap();
    acts::act_go(&t.core, "demo", None).unwrap();
    let labels: Vec<String> = t.confirm.shown().iter().map(|r| r.buttons.ok.0.clone()).collect();
    assert_eq!(labels, ["Answer", "Hold", "Go"]);
    assert!(t.confirm.shown().iter().all(|r| r.choices() == [Choice::Act]));
    assert_eq!(t.acts().len(), 3);
    assert!(t.deliver.copies().is_empty());
}

#[test]
fn app_act_records_app_provenance() {
    let t = Acts::new(Choice::Act);
    refuse_merge(&t.world, "G1-S2", &["caster.toml", "docs/process/plan.toml"]);
    acts::act_hold(&t.core, "demo", Some("waiting for CI")).unwrap();
    let state = caster_app::reads::owner_state(&t.core, "demo").unwrap();
    assert_eq!(state["hold"]["active"], json!(true), "an app hold holds: {state}");
    acts::act_go(&t.core, "demo", None).unwrap();
    acts::act_signoff(&t.core, "demo", "first", Some("looks right")).unwrap();
    acts::act_answer(&t.core, "demo", 1, "a (Fixed delay, 3 tries)").unwrap();
    let allowed = acts::act_allow_protected(&t.core, "demo", "G1-S2", "").unwrap();
    assert_eq!(
        allowed.recorded.unwrap().act.paths,
        ["caster.toml", "docs/process/plan.toml"],
        "exactly the refused paths"
    );
    let lines = t.acts();
    let kinds: Vec<ActKind> = lines.iter().map(|l| app_act(l).act).collect();
    assert_eq!(
        kinds,
        [
            ActKind::Hold,
            ActKind::Go,
            ActKind::Signoff,
            ActKind::Answer,
            ActKind::AllowProtected
        ],
        "one act each, every one with provenance app"
    );
    let state = caster_app::reads::owner_state(&t.core, "demo").unwrap();
    assert_eq!(state["hold"]["active"], json!(false));
    assert!(state.get("protected").is_none(), "the request is answered: {state}");
    let first = state["gates"]
        .as_array()
        .unwrap()
        .iter()
        .find(|g| g["name"] == "first")
        .unwrap();
    assert_eq!(first["signed_off"], json!(true));

    // The queue note (Add, Cancel) writes today's queue and no ledger act.
    t.core.set_confirm(Arc::new(FakeConfirm::new(Choice::Add)));
    let note = acts::queue_note(&t.core, "demo", "rerun the bench")
        .unwrap()
        .recorded
        .unwrap();
    assert!(note.line.ends_with("rerun the bench"), "{note:?}");
    assert_eq!(t.acts().len(), 5);
    assert!(t.deliver.copies().is_empty(), "nothing copied");
}

#[test]
fn app_act_inputs_are_checked_before_the_dialog() {
    let t = Acts::new(Choice::Act);
    assert_eq!(code(acts::act_answer(&t.core, "nope", 1, "a")), ErrorCode::Usage);
    assert_eq!(
        code(acts::act_answer(&t.core, "demo", 7, "a")),
        ErrorCode::Usage,
        "no Q7"
    );
    assert_eq!(code(acts::act_answer(&t.core, "demo", 0, "a")), ErrorCode::Usage);
    assert_eq!(code(acts::act_answer(&t.core, "demo", 1, "  ")), ErrorCode::Usage);
    assert_eq!(
        code(acts::act_answer(&t.core, "demo", 1, &"x".repeat(2001))),
        ErrorCode::Usage
    );
    assert_eq!(
        code(acts::act_hold(&t.core, "demo", Some(&"x".repeat(201)))),
        ErrorCode::Usage
    );
    assert_eq!(
        code(acts::queue_note(&t.core, "demo", &"x".repeat(501))),
        ErrorCode::Usage
    );
    assert_eq!(
        code(acts::act_signoff(&t.core, "demo", "release-1", None)),
        ErrorCode::Usage,
        "waits on G1-S2, G1-S3"
    );
    assert_eq!(code(acts::act_signoff(&t.core, "demo", "nope", None)), ErrorCode::Usage);
    assert_eq!(
        code(acts::act_allow_protected(&t.core, "demo", "G1-S2", "")),
        ErrorCode::Usage,
        "no request"
    );
    assert_eq!(
        code(acts::act_allow_protected(&t.core, "demo", "../G1-S2", "")),
        ErrorCode::Usage
    );
    t.untouched();
}

const SHA_A: &str = "0123456789abcdef0123456789abcdef01234567";
const SHA_B: &str = "89abcdef0123456789abcdef0123456789abcdef";

#[test]
fn act_allow_protected_binds_rendered_sha() {
    let t = Acts::new(Choice::Act);
    refuse_merge_at(&t.world, "G1-S2", &["caster.toml", "docs/process/plan.toml"], SHA_A);
    // The card reads the refusal's full sha from owner state.
    let state = caster_app::reads::owner_state(&t.core, "demo").unwrap();
    assert_eq!(state["protected"][0]["sha"], json!(SHA_A), "{state}");

    let out = acts::act_allow_protected(&t.core, "demo", "G1-S2", SHA_A).unwrap();
    let act = out.recorded.expect("recorded").act;
    assert_eq!(act.sha.as_deref(), Some(SHA_A), "the full sha of the refusal");
    assert_eq!(act.paths, ["caster.toml", "docs/process/plan.toml"]);
    let lines = t.acts();
    assert_eq!(lines.len(), 1);
    assert_eq!(app_act(&lines[0]).act, ActKind::AllowProtected, "provenance app");

    // The dialog names the commit by its sha8 and the paths it covers.
    let shown = t.confirm.shown();
    assert_eq!(shown.len(), 1);
    assert!(
        shown[0].message.contains("Commit refused: 01234567"),
        "{}",
        shown[0].message
    );
    assert!(!shown[0].message.contains(SHA_A), "sha8 only: {}", shown[0].message);
    assert!(
        shown[0].message.contains("caster.toml, docs/process/plan.toml"),
        "{}",
        shown[0].message
    );
    assert!(shown[0].message.contains("commit 01234567"), "{}", shown[0].message);

    // Upper case from the frontend still resolves to the recorded (lower case) sha; the act never sends its own.
    let t = Acts::new(Choice::Act);
    refuse_merge_at(&t.world, "G1-S2", &["caster.toml"], SHA_A);
    let out = acts::act_allow_protected(&t.core, "demo", "G1-S2", &SHA_A.to_ascii_uppercase()).unwrap();
    assert_eq!(out.recorded.unwrap().act.sha.as_deref(), Some(SHA_A));
}

#[test]
fn act_allow_protected_refuses_when_refusal_moved() {
    let t = Acts::new(Choice::Act);
    refuse_merge_at(&t.world, "G1-S2", &["caster.toml"], SHA_A);
    // The lane moved and was refused again after the card was drawn with SHA_A.
    refuse_merge_at(&t.world, "G1-S2", &["caster.toml"], SHA_B);
    let e = acts::act_allow_protected(&t.core, "demo", "G1-S2", SHA_A).unwrap_err();
    assert_eq!(e.code, ErrorCode::Usage);
    assert!(e.message.contains("changed since the card was drawn"), "{}", e.message);
    // A card without a sha cannot allow a refusal that has one, and a typed prefix is no sha of the card.
    assert_eq!(
        code(acts::act_allow_protected(&t.core, "demo", "G1-S2", "")),
        ErrorCode::Usage
    );
    assert_eq!(
        code(acts::act_allow_protected(&t.core, "demo", "G1-S2", &SHA_B[..8])),
        ErrorCode::Usage
    );
    t.untouched();
    // The current sha allows.
    acts::act_allow_protected(&t.core, "demo", "G1-S2", SHA_B).unwrap();
    assert_eq!(t.acts().len(), 1);
}

#[test]
fn act_allow_protected_without_recorded_sha_keeps_the_0_2_act() {
    let t = Acts::new(Choice::Act);
    refuse_merge(&t.world, "G1-S2", &["caster.toml"]);
    let out = acts::act_allow_protected(&t.core, "demo", "G1-S2", "").unwrap();
    let act = out.recorded.unwrap().act;
    assert_eq!(act.sha, None, "no commit to bind");
    assert_eq!(act.paths, ["caster.toml"]);
    let shown = t.confirm.shown();
    assert!(!shown[0].message.contains("Commit refused"), "{}", shown[0].message);
    // A sha the refusal never recorded does not slip in.
    let t = Acts::new(Choice::Act);
    refuse_merge(&t.world, "G1-S2", &["caster.toml"]);
    assert_eq!(
        code(acts::act_allow_protected(&t.core, "demo", "G1-S2", SHA_A)),
        ErrorCode::Usage
    );
    t.untouched();
}

/// A proof job running in the project's ops dir: its worker this test process, by its pid and its start time moved
/// by `shift` seconds (a stale record when it is not 0), its one item a 5-minute one that started now.
fn run_proof_job(ops: &std::path::Path, shift: u64) {
    use caster_contracts::engine::{StepJob, StepKind, StepRecord, StepState};
    let step = "20261101-7-proof-G1-S3";
    let me = std::process::id();
    let started = caster_io::proc::process_started(me).expect("this process runs");
    let mut job = StepJob::default();
    job.pid = Some(me);
    job.pid_started = Some(started + shift);
    job.items = 1;
    let mut r = StepRecord::default();
    r.step = step.into();
    r.kind = StepKind::Proof;
    r.slice = Some("G1-S3".into());
    r.state = StepState::Running;
    r.started_at = Some(chrono::Utc::now());
    r.job = Some(job);
    caster_io::opsfs::write_json(&caster_io::opsfs::steps_dir(ops).join(format!("{step}.json")), &r).unwrap();
    let spec = json!({
        "v": 1,
        "step": step,
        "items": [{"name": "alpha.shot", "program": "", "cwd": "", "timeout_secs": 300}],
        "keep_going": true,
        "proof": {},
    });
    caster_io::opsfs::write_json(&caster_io::proofjob::jobs_dir(ops).join(step).join("job.json"), &spec).unwrap();
}

/// The owner's confirm while lane-built code starts a proof job: the job starts as the dialog shows, and the owner
/// (or a synthesized click) presses the act's button.
struct JobStartsAtTheDialog {
    ops: std::path::PathBuf,
    inner: FakeConfirm,
}

impl caster_app::confirm::Confirm for JobStartsAtTheDialog {
    fn ask(&self, req: &caster_app::confirm::ConfirmRequest) -> Choice {
        run_proof_job(&self.ops, 0);
        self.inner.ask(req)
    }

    fn choose_folder(&self, start: Option<&std::path::Path>) -> Option<std::path::PathBuf> {
        self.inner.choose_folder(start)
    }
}

/// An Allow from the app while a proof job runs is refused before its dialog, with the wait in the owner's words, and
/// by the op when the job starts while the dialog is open (specialists §7.9); a record whose worker is gone holds
/// nothing up.
#[test]
fn app_allow_refused_while_proof_job_runs() {
    let t = Acts::new(Choice::Act);
    refuse_merge_at(&t.world, "G1-S2", &["caster.toml"], SHA_A);
    let ops = ops_dir(&t.world);
    run_proof_job(&ops, 0);
    let e = acts::act_allow_protected(&t.core, "demo", "G1-S2", SHA_A).unwrap_err();
    assert_eq!(e.code, ErrorCode::RunActive, "{}", e.message);
    assert!(
        e.message
            .starts_with("a proof job is running, and lane-built code can type into your windows"),
        "{}",
        e.message
    );
    // Its one item's 5-minute timeout, less what the clock moved since the job started.
    assert!(
        [
            ": wait for the proof to finish, ~5 min (",
            ": wait for the proof to finish, ~4 min ("
        ]
        .iter()
        .any(|w| e.message.contains(w)),
        "{}",
        e.message
    );
    assert!(
        e.message
            .ends_with("`caster allow-protected` in a terminal does not wait"),
        "{}",
        e.message
    );
    assert!(!e.message.contains("G1-S3"), "no record's text: {}", e.message);
    t.untouched();

    // The job starts while the dialog is open: the op refuses the act right before it records.
    let t2 = Acts::new(Choice::Act);
    refuse_merge_at(&t2.world, "G1-S2", &["caster.toml"], SHA_A);
    t2.core.set_confirm(Arc::new(JobStartsAtTheDialog {
        ops: ops_dir(&t2.world),
        inner: FakeConfirm::new(Choice::Act),
    }));
    assert_eq!(
        code(acts::act_allow_protected(&t2.core, "demo", "G1-S2", SHA_A)),
        ErrorCode::RunActive
    );
    assert!(t2.acts().is_empty(), "nothing recorded");

    // The record still says running, but its pid started at another time: the Allow records.
    run_proof_job(&ops, 3600);
    let out = acts::act_allow_protected(&t.core, "demo", "G1-S2", SHA_A).unwrap();
    assert_eq!(out.recorded.expect("recorded").act.sha.as_deref(), Some(SHA_A));
    assert_eq!(t.acts().len(), 1);
}

/// The machine act's world (specialists §8): `alpha`, shown as `Ana`, owns `src/**`; its exam at the integration
/// head has one item that takes the display; `G1-S2` and `G1-S3` are built (a lane commit each, with a gate pass), so
/// their proofs are due and, with no `[proof] night`, wait for the owner's `machine` act all day.
fn machine_world() -> StatusDemo {
    let config = "schema = 2\n\n[project]\nid = \"demo\"\nname = \"Demo\"\n\n[gate]\nverify = \"echo verify\"\n\n\
                  [proof]\ninstrument_paths = [\"tools/proof/**\"]\n\n\
                  [specialists.head]\nslices = [\"CORE*\"]\ncharter = \"CORE0\"\n\n\
                  [specialists.alpha]\nname = \"Ana\"\nslices = [\"DOC*\"]\ncharter = \"DOC0\"\nowns = [\"src/**\"]\n";
    let repo = caster_testkit::FixtureRepo::new("main")
        .config(config)
        .plan("G1", &["G1-S1", "G1-S2", "G1-S3"])
        .brief("G1-S2")
        .brief("G1-S3")
        .lane("G1-S2", &[("src/b.txt", "b\n")])
        .lane("G1-S3", &[("src/c.txt", "c\n")]);
    repo.write(
        "specialists/alpha/proof/exam.toml",
        "[items.\"alpha.check\"]\nkind = \"judge\"\ntier = \"static\"\ninstrument = \"tools/proof/check.sh\"\n\
         args = \"{out}\"\naffected_by = [\"src/**\"]\nlease = \"display\"\n\n\
         [items.\"alpha.check\".threshold.score]\nvalue = 1.0\ndirection = \"lower_is_tighter\"\n",
    );
    repo.git(&["add", "--", "specialists"]);
    repo.git(&[
        "commit",
        "-q",
        "-m",
        "Owner 2026-01-01: alpha's exam\n\nCaster-Stage: owner",
    ]);
    for id in ["G1-S2", "G1-S3"] {
        let head = repo.lane_head(id).expect("a lane").to_string();
        let mut r = caster_contracts::flow::GateRecord::default();
        r.result = caster_contracts::flow::GateResult::Pass;
        r.tree = repo.git(&["rev-parse", &format!("{head}^{{tree}}")]);
        r.mode = caster_contracts::flow::GateMode::Full;
        r.seconds = 1;
        r.ts = chrono::Utc::now();
        r.verify_sha8 = caster_io::gatelog::verify_digest("echo verify");
        caster_io::gatelog::append(&repo.root().join(".git"), &r).unwrap();
    }
    world_of(repo)
}

/// The engine's machine queue (`state.json`'s `machine`), as the engine writes it: each of `slices` queued at its
/// lane head and the integration head, `ago` minutes before now, or when the queue already had it.
fn queue_for_machine(world: &StatusDemo, slices: &[(&str, i64)]) {
    let integration = world.repo.git(&["rev-parse", "main"]);
    let path = caster_state::engine::state_path(&ops_dir(world));
    let old = caster_state::engine::read_state(&ops_dir(world))
        .map(|s| s.machine)
        .unwrap_or_default();
    let mut state = caster_contracts::engine::EngineState::default();
    state.machine = slices
        .iter()
        .map(|(id, ago)| {
            let mut w = caster_contracts::engine::MachineWait::default();
            w.slice = (*id).into();
            w.lane_head = world.repo.lane_head(id).expect("a lane").to_string();
            w.integration = integration.clone();
            w.since = old
                .iter()
                .find(|o| o.slice == *id)
                .and_then(|o| o.since)
                .or_else(|| Some(chrono::Utc::now() - chrono::Duration::minutes(*ago)));
            w
        })
        .collect();
    caster_io::opsfs::write_json(&path, &state).unwrap();
}

/// The machine card of the project's state computed now, and its jobs as the webview sends them back: each
/// `<slice>@<since>`, `since` exactly as the snapshot serialised it.
fn machine_card_now(t: &Acts) -> (Option<caster_contracts::state::MachineCard>, String) {
    let slot = t.core.slot("demo").expect("the slot");
    let snap = slot.round(true).expect("a round").snap;
    let jobs = snap
        .machine
        .iter()
        .flat_map(|c| c.jobs.iter())
        .map(|j| format!("{}@{}", j.slice, json(&j.since).as_str().unwrap()))
        .collect::<Vec<_>>()
        .join(" ");
    (snap.machine, jobs)
}

/// The owner's confirm while the engine queues another proof job for the machine: `queue` runs as the dialog shows.
struct QueuedAtTheDialog {
    queue: Box<dyn Fn() + Send + Sync>,
    inner: FakeConfirm,
}

impl caster_app::confirm::Confirm for QueuedAtTheDialog {
    fn ask(&self, req: &caster_app::confirm::ConfirmRequest) -> Choice {
        (self.queue)();
        self.inner.ask(req)
    }

    fn choose_folder(&self, start: Option<&std::path::Path>) -> Option<std::path::PathBuf> {
        self.inner.choose_folder(start)
    }
}

/// Specialists §8 (SP18.f): Release… of the machine card goes through the owner check and the native dialog, which
/// names the jobs and the specialists by display name, and records the `machine` act with the app's provenance. It is
/// bound to the jobs the card showed: refused before the dialog when no job waits or when one waits that the card
/// did not show, and after the confirm, nothing written, when one was queued while the dialog was open. A running
/// proof job does not refuse it: it approves nothing.
#[test]
fn app_machine_act_goes_through_owner_dialog() {
    let world = machine_world();
    let core = Arc::new(act_core(&world, &owner_facts()));
    let confirm = Arc::new(FakeConfirm::new(Choice::Cancel));
    core.set_confirm(confirm.clone());
    let deliver = Arc::new(RecordingDeliver::default());
    core.set_deliver(deliver.clone());
    let t = Acts {
        world,
        core,
        confirm,
        deliver,
    };
    let at = |ago: i64| {
        json(&(chrono::Utc::now() - chrono::Duration::minutes(ago)))
            .as_str()
            .unwrap()
            .to_string()
    };

    // Malformed lists are refused before anything else; with nothing queued, no job waits for the act.
    for bad in ["", "G1-S2", "G1-S2@yesterday", "@2026-01-01T10:00:00Z"] {
        assert_eq!(code(acts::act_machine(&t.core, "demo", bad)), ErrorCode::Usage, "{bad}");
    }
    assert_eq!(
        code(acts::act_machine(
            &t.core,
            "demo",
            &"x".repeat(acts::MACHINE_JOBS_MAX + 1)
        )),
        ErrorCode::Usage
    );
    let (card, _) = machine_card_now(&t);
    assert_eq!(card, None, "the engine queued nothing yet");
    let e = acts::act_machine(&t.core, "demo", &format!("G1-S2@{}", at(5))).unwrap_err();
    assert_eq!(e.code, ErrorCode::Usage);
    assert!(
        e.message.contains("no proof job waits for the machine"),
        "{}",
        e.message
    );
    t.untouched();

    // The engine queued G1-S2's proof: the card shows it, with alpha's run.
    queue_for_machine(&t.world, &[("G1-S2", 5)]);
    let (card, jobs) = machine_card_now(&t);
    let card = card.expect("the machine card");
    assert_eq!(card.jobs.len(), 1);
    assert_eq!(
        (card.jobs[0].slice.as_str(), card.jobs[0].specialists.clone()),
        ("G1-S2", vec!["alpha".to_string()])
    );
    // A card drawn before another job was queued names the jobs it showed: the act is refused, no dialog.
    queue_for_machine(&t.world, &[("G1-S2", 5), ("G1-S3", 1)]);
    let e = acts::act_machine(&t.core, "demo", &jobs).unwrap_err();
    assert_eq!(e.code, ErrorCode::Usage);
    assert!(
        e.message
            .contains("the engine queued G1-S3 for the machine since the card was drawn"),
        "{}",
        e.message
    );
    t.untouched();

    // The card as drawn now: the dialog names both jobs and Ana; Cancel writes nothing.
    let (_, jobs) = machine_card_now(&t);
    assert!(acts::act_machine(&t.core, "demo", &jobs).unwrap().cancelled);
    let shown = t.confirm.shown();
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].title, "Release the machine · demo");
    assert_eq!(shown[0].buttons.ok, ("Release".into(), Choice::Act));
    for says in [
        "G1-S2: Ana (alpha) (queued at ",
        "G1-S3: Ana (alpha) (queued at ",
        "They need the screen for about 60 min.",
        "`[proof] night` sets no window",
        "(provenance: app)",
        "It approves nothing.",
    ] {
        assert!(shown[0].message.contains(says), "{says}: {}", shown[0].message);
    }
    assert!(t.acts().is_empty(), "Cancel records nothing");

    // A job queued while the dialog is open: refused after the confirm, nothing written. The card and the dialog
    // showed G1-S2's job alone; G1-S3's is queued as the dialog shows.
    queue_for_machine(&t.world, &[("G1-S2", 5)]);
    let (_, one) = machine_card_now(&t);
    let ops = ops_dir(&t.world);
    let state_path = caster_state::engine::state_path(&ops);
    let mut both = caster_state::engine::read_state(&ops).expect("the queue");
    let mut later = both.machine[0].clone();
    later.slice = "G1-S3".into();
    later.lane_head = t.world.repo.lane_head("G1-S3").unwrap().to_string();
    later.since = Some(chrono::Utc::now());
    both.machine.push(later);
    t.core.set_confirm(Arc::new(QueuedAtTheDialog {
        queue: Box::new(move || caster_io::opsfs::write_json(&state_path, &both).unwrap()),
        inner: FakeConfirm::new(Choice::Act),
    }));
    let e = acts::act_machine(&t.core, "demo", &one).unwrap_err();
    assert_eq!(e.code, ErrorCode::Usage);
    assert!(
        e.message
            .contains("the engine queued G1-S3 for the machine while the dialog was open"),
        "{}",
        e.message
    );
    assert!(t.acts().is_empty(), "nothing recorded");

    // A `state.json` that does not read when the act is about to record never passes for an empty queue: refused,
    // nothing written.
    queue_for_machine(&t.world, &[("G1-S2", 5)]);
    let (_, one) = machine_card_now(&t);
    let path = caster_state::engine::state_path(&ops);
    let kept = std::fs::read(&path).unwrap();
    let broken = path.clone();
    t.core.set_confirm(Arc::new(QueuedAtTheDialog {
        queue: Box::new(move || std::fs::write(&broken, b"{ not json").unwrap()),
        inner: FakeConfirm::new(Choice::Act),
    }));
    assert!(acts::act_machine(&t.core, "demo", &one).is_err());
    assert!(t.acts().is_empty(), "nothing recorded");
    std::fs::write(&path, kept).unwrap();

    // A proof job under way (G1-S3's) does not refuse it: the act records with the app's provenance, and lets go
    // G1-S2's job, the one the card shows; the card is gone.
    run_proof_job(&ops, 0);
    t.core.set_confirm(Arc::new(FakeConfirm::new(Choice::Act)));
    let (card, jobs) = machine_card_now(&t);
    let slices: Vec<String> = card
        .iter()
        .flat_map(|c| c.jobs.iter())
        .map(|j| j.slice.clone())
        .collect();
    assert_eq!(slices, ["G1-S2"], "G1-S3's proof is under way");
    let out = acts::act_machine(&t.core, "demo", &jobs).unwrap();
    assert_eq!(out.recorded.expect("recorded").act.act, ActKind::Machine);
    let lines = t.acts();
    assert_eq!(lines.len(), 1);
    assert_eq!(app_act(&lines[0]).act, ActKind::Machine);
    let (card, _) = machine_card_now(&t);
    assert_eq!(card, None, "the act let G1-S2's job go");
    assert!(t.deliver.copies().is_empty(), "nothing copied");
}

/// The proof step whose receipt keeps G1-S2's candidate goldens in [`rebaselining`].
const REBASELINE_STEP: &str = "20261101-8-proof-G1-S2";

/// G1-S2 rebaselines `alpha.shot` (specialists §6.5): a lane commit and its plan entry's `rebaseline`, then
/// [`refused_after_proof`] with the proof step `step`. The lane head and the integration head.
fn rebaselining(world: &StatusDemo, step: &str) -> (String, String) {
    let repo = &world.repo;
    repo.git(&["switch", "-q", "-c", &caster_testkit::lane_branch("G1-S2")]);
    repo.write("src/b.txt", "b\n");
    repo.git(&["add", "--", "src/b.txt"]);
    repo.git(&[
        "commit",
        "-q",
        "-m",
        "G1-S2: lane work\n\nCaster-Slice: G1-S2\nCaster-Stage: lane",
    ]);
    let lane = repo.git(&["rev-parse", "HEAD"]).trim().to_string();
    repo.git(&["switch", "-q", "main"]);
    // Built and reviewed at its lane head, as a slice the merge refuses `REBASELINE_PENDING` is.
    let mut gate = caster_contracts::flow::GateRecord::default();
    gate.result = caster_contracts::flow::GateResult::Pass;
    gate.tree = repo.git(&["rev-parse", &format!("{lane}^{{tree}}")]).trim().to_string();
    gate.mode = caster_contracts::flow::GateMode::Full;
    gate.ts = chrono::Utc::now();
    gate.verify_sha8 = caster_io::gatelog::verify_digest("echo verify");
    caster_io::gatelog::append(&world.root().join(".git"), &gate).unwrap();
    let review = serde_json::json!({"id": "G1-S2", "sha": lane, "reviewer": "sonnet",
        "lenses": [{"name": "correctness", "score": 8}], "verdict": "merge",
        "confirmed": "the change matches the brief", "findings": [], "also": []});
    let reviews = ops_dir(world).join("reviews");
    std::fs::create_dir_all(&reviews).unwrap();
    std::fs::write(reviews.join("g1-s2.json"), review.to_string()).unwrap();
    // The plan file holds the last track planned (G2); G1-S2's entry joins it with the item it rebaselines.
    let plan = world.root().join("docs/process/plan.toml");
    let text = std::fs::read_to_string(&plan).expect("the plan");
    std::fs::write(
        &plan,
        format!("{text}[[slice]]\nid = \"G1-S2\"\ntitle = \"Fixture slice G1-S2\"\nrebaseline = [\"alpha.shot\"]\n"),
    )
    .unwrap();
    let integration = repo.head();
    refused_after_proof(&ops_dir(world), &lane, &integration, step);
    (lane, integration)
}

/// A receipt of G1-S2 at `lane` that counts, whose run of `alpha.shot` ran in report mode (its proof step `step`), then
/// `merge stage`'s `REBASELINE_PENDING` refusal at the lane head, as the engine and the merge record them.
fn refused_after_proof(ops: &std::path::Path, lane: &str, integration: &str, step: &str) {
    use caster_contracts::engine::{StepKind, StepProof, StepRecord, StepState};
    use caster_contracts::proof::{ItemResult, Receipt, ReceiptItem, ReceiptLabel};
    let mut r = Receipt::default();
    r.id = "G1-S2".into();
    r.step = step.into();
    r.lane_head = lane.into();
    r.integration = integration.into();
    r.subject = SHA_B.into();
    r.label = ReceiptLabel::Claimed;
    let mut run = ReceiptItem::default();
    run.item = "alpha.shot".into();
    run.result = ItemResult::Pass;
    run.report = true;
    r.items.push(run);
    let mut pair = StepProof::default();
    pair.lane_head = lane.into();
    pair.integration = integration.into();
    pair.receipt = caster_state::proof::receipt_digest(&r);
    let mut rec = StepRecord::default();
    rec.step = step.into();
    rec.kind = StepKind::Proof;
    rec.slice = Some("G1-S2".into());
    rec.state = StepState::Done;
    rec.proof = Some(pair);
    caster_io::opsfs::write_json(&caster_state::engine::step_path(ops, step), &rec).unwrap();
    let ledger = caster_io::ledger::Ledger::open(ops).unwrap();
    ledger.append(Event::ProofRan(r), Source::default()).unwrap();
    let mut refused = MergeRefused::default();
    refused.id = "G1-S2".into();
    refused.code = "REBASELINE_PENDING".into();
    refused.sha = lane.into();
    ledger.append(Event::MergeRefused(refused), Source::default()).unwrap();
}

/// The owner's confirm while a proof job runs again for the same lane head and the merge refuses its new candidates:
/// both land as the dialog shows, then the owner presses the act's button.
struct ReprovedAtTheDialog {
    ops: std::path::PathBuf,
    lane: String,
    integration: String,
    inner: Arc<FakeConfirm>,
}

impl caster_app::confirm::Confirm for ReprovedAtTheDialog {
    fn ask(&self, req: &caster_app::confirm::ConfirmRequest) -> Choice {
        refused_after_proof(&self.ops, &self.lane, &self.integration, "20261101-9-proof-G1-S2");
        self.inner.ask(req)
    }

    fn choose_folder(&self, start: Option<&std::path::Path>) -> Option<std::path::PathBuf> {
        self.inner.choose_folder(start)
    }
}

/// SP19.f (specialists §6.5): the accept card is drawn from `owner state`'s `rebaseline` row, and the app's accept binds
/// the commit and the proof step that card rendered. Another proof or a typed prefix is refused before the dialog,
/// Cancel writes nothing, a proof refused anew while the dialog is open is refused after the confirm, nothing written,
/// and a running proof job refuses it (an approval act). The act records the full commit with provenance app; the
/// dialog names the items and the sha8.
#[test]
fn app_accept_act_binds_the_rendered_sha() {
    let t = Acts::new(Choice::Act);
    let (lane, _) = rebaselining(&t.world, REBASELINE_STEP);
    // The card's row: the refused commit in full and the proof whose candidates it shows.
    let state = caster_app::reads::owner_state(&t.core, "demo").unwrap();
    let row = &state["rebaseline"][0];
    assert_eq!(row["id"], "G1-S2", "{state}");
    assert_eq!(row["sha"], json!(lane), "{state}");
    assert_eq!(row["step"], REBASELINE_STEP, "{state}");
    assert_eq!(row["items"], json!(["alpha.shot"]), "{state}");
    assert_eq!(row["subject"], SHA_B, "{state}");

    // Another proof than the card's, a typed prefix, or no proof: refused before the dialog, nothing written.
    for (sha, step) in [
        (lane.as_str(), "20261101-1-proof-G1-S2"),
        (&lane[..8], REBASELINE_STEP),
        (lane.as_str(), ""),
        ("", REBASELINE_STEP),
    ] {
        assert_eq!(
            code(acts::act_baseline_accept(&t.core, "demo", "G1-S2", sha, step)),
            ErrorCode::Usage,
            "{sha} {step}"
        );
    }
    let e = acts::act_baseline_accept(&t.core, "demo", "G1-S2", &lane, "20261101-1-proof-G1-S2").unwrap_err();
    assert!(e.message.contains("changed since the card was drawn"), "{}", e.message);
    assert_eq!(
        code(acts::act_baseline_accept(
            &t.core,
            "demo",
            "G1-S3",
            &lane,
            REBASELINE_STEP
        )),
        ErrorCode::Usage
    );
    t.untouched();

    // Cancel writes nothing.
    t.core.set_confirm(Arc::new(FakeConfirm::new(Choice::Cancel)));
    let out = acts::act_baseline_accept(&t.core, "demo", "G1-S2", &lane, REBASELINE_STEP).unwrap();
    assert!(out.recorded.is_none());
    assert!(t.acts().is_empty());

    // A running proof job refuses it before the dialog (an approval act).
    let ops = ops_dir(&t.world);
    run_proof_job(&ops, 0);
    t.core.set_confirm(t.confirm.clone());
    assert_eq!(
        code(acts::act_baseline_accept(
            &t.core,
            "demo",
            "G1-S2",
            &lane,
            REBASELINE_STEP
        )),
        ErrorCode::RunActive
    );
    assert!(t.acts().is_empty());
    run_proof_job(&ops, 3600);

    // The card's commit and proof: recorded with the full commit, provenance app; the dialog names the sha8.
    let shown_before = t.confirm.shown().len();
    let out = acts::act_baseline_accept(&t.core, "demo", "G1-S2", &lane.to_ascii_uppercase(), REBASELINE_STEP).unwrap();
    let act = out.recorded.expect("recorded").act;
    assert_eq!(act.act, ActKind::Accept);
    assert_eq!(act.id.as_deref(), Some("G1-S2"));
    assert_eq!(
        act.sha.as_deref(),
        Some(lane.as_str()),
        "the full commit of the refusal"
    );
    let lines = t.acts();
    assert_eq!(lines.len(), 1);
    assert_eq!(app_act(&lines[0]).act, ActKind::Accept, "provenance app");
    let shown = t.confirm.shown();
    assert_eq!(shown.len(), shown_before + 1);
    let message = &shown.last().unwrap().message;
    assert!(
        message.contains(&format!("Commit refused: {}", &lane[..8])),
        "{message}"
    );
    assert!(message.contains("G1-S2 rebaselines alpha.shot"), "{message}");
    assert!(message.contains(REBASELINE_STEP), "{message}");
    assert!(!message.contains(&lane), "sha8 only: {message}");
    // Accepted: the row is gone, and the card's act is refused.
    let state = caster_app::reads::owner_state(&t.core, "demo").unwrap();
    assert!(state.get("rebaseline").is_none(), "{state}");
    let e = acts::act_baseline_accept(&t.core, "demo", "G1-S2", &lane, REBASELINE_STEP).unwrap_err();
    assert_eq!(e.code, ErrorCode::Usage);
    assert!(e.message.contains("no rebaseline waiting"), "{}", e.message);
    assert_eq!(t.acts().len(), 1);

    // A proof that runs again and is refused anew while the dialog is open: refused after the confirm, nothing written.
    let t2 = Acts::new(Choice::Act);
    let (lane2, integration) = rebaselining(&t2.world, REBASELINE_STEP);
    let inner = Arc::new(FakeConfirm::new(Choice::Act));
    t2.core.set_confirm(Arc::new(ReprovedAtTheDialog {
        ops: ops_dir(&t2.world),
        lane: lane2.clone(),
        integration,
        inner: inner.clone(),
    }));
    let e = acts::act_baseline_accept(&t2.core, "demo", "G1-S2", &lane2, REBASELINE_STEP).unwrap_err();
    assert_eq!(e.code, ErrorCode::Usage, "{e:?}");
    assert!(e.message.contains("changed since the card was drawn"), "{}", e.message);
    assert_eq!(inner.shown().len(), 1, "refused after the dialog, not before");
    assert!(t2.acts().is_empty(), "nothing recorded");
}

/// The proof step of the engine's re-measure in [`remeasuring`].
const REMEASURE_STEP: &str = "20261101-8-proof-remeasure";

/// alpha (shown as `Ana`) has a baseline item whose golden was captured under the OS `testos 0` (its `env.toml` at the
/// integration head), and the engine's re-measure ran on that head under `testos 1` with its proof step `step` (the
/// receipt and its done step, as the engine records them). The world and the re-measured head.
fn remeasuring(step: &str) -> (StatusDemo, String) {
    let config = "schema = 2\n\n[project]\nid = \"demo\"\nname = \"Demo\"\n\n[gate]\nverify = \"echo verify\"\n\n\
                  [specialists.head]\nslices = [\"CORE*\"]\ncharter = \"CORE0\"\n\n\
                  [specialists.alpha]\nname = \"Ana\"\nslices = [\"DOC*\"]\ncharter = \"DOC0\"\nowns = [\"src/**\"]\n";
    let repo = caster_testkit::FixtureRepo::new("main")
        .config(config)
        .plan("G1", &["G1-S1"]);
    repo.write(
        "specialists/alpha/proof/exam.toml",
        "[items.\"alpha.shot\"]\nkind = \"producer\"\ntier = \"baseline\"\ninstrument = \"tools/proof/shot.sh\"\n\
         args = \"{out}\"\n",
    );
    repo.write("specialists/alpha/proof/golden/alpha.shot/frame.txt", "old frame\n");
    repo.write(
        "specialists/alpha/proof/env.toml",
        &format!(
            "measured = \"{}\"\nstep = \"20260101-0009-proof-remeasure\"\ngolden = [\"golden/alpha.shot\"]\n\n\
             [fingerprint]\nos = \"testos 0\"\n",
            "a".repeat(40)
        ),
    );
    repo.git(&["add", "--", "specialists"]);
    repo.git(&[
        "commit",
        "-q",
        "-m",
        "Owner 2026-01-01: alpha's exam, golden and record\n\nCaster-Stage: owner",
    ]);
    let head = repo.head();
    let world = world_of(repo);
    remeasured(&ops_dir(&world), &head, step);
    (world, head)
}

/// What the engine records for a re-measure on `head` under `testos 1` by proof step `step`: alpha.shot's evidence,
/// its done step record and the `proof.ran` line, alpha.shot passed.
fn remeasured(ops: &std::path::Path, head: &str, step: &str) {
    use caster_contracts::engine::{StepKind, StepProof, StepRecord, StepState};
    use caster_contracts::proof::{ItemResult, Receipt, ReceiptItem, ReceiptLabel};
    let mut r = Receipt::default();
    r.id = "remeasure".into();
    r.step = step.into();
    r.lane_head = head.into();
    r.integration = head.into();
    r.subject = head.into();
    r.label = ReceiptLabel::Passed;
    r.fingerprint.os = "testos 1".into();
    let mut run = ReceiptItem::default();
    run.item = "alpha.shot".into();
    run.result = ItemResult::Pass;
    run.evidence = format!("evidence/remeasure/{head}/alpha.shot");
    r.items.push(run);
    // The run's evidence: the file the golden holds, under the manifest the engine writes.
    let dir = ops.join(&r.items[0].evidence);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("frame.txt"), b"new frame\n").unwrap();
    let mut m = caster_contracts::proof::EvidenceManifest::default();
    m.id = r.id.clone();
    m.step = r.step.clone();
    m.subject = r.subject.clone();
    m.item = "alpha.shot".into();
    let mut f = caster_contracts::proof::EvidenceFile::default();
    f.path = "frame.txt".into();
    f.sha256 = caster_io::fsx::sha256_hex(b"new frame\n");
    f.bytes = 10;
    m.bytes = f.bytes;
    m.files.push(f);
    std::fs::write(dir.join("manifest.json"), serde_json::to_vec_pretty(&m).unwrap()).unwrap();
    let mut pair = StepProof::default();
    pair.lane_head = head.into();
    pair.integration = head.into();
    pair.receipt = caster_state::proof::receipt_digest(&r);
    let mut rec = StepRecord::default();
    rec.step = step.into();
    rec.kind = StepKind::Proof;
    rec.slice = Some("remeasure".into());
    rec.state = StepState::Done;
    rec.proof = Some(pair);
    caster_io::opsfs::write_json(&caster_state::engine::step_path(ops, step), &rec).unwrap();
    let ledger = caster_io::ledger::Ledger::open(ops).unwrap();
    ledger.append(Event::ProofRan(r), Source::default()).unwrap();
}

/// The owner's confirm while the engine's re-measure runs again under the same fingerprint: its receipt lands as the
/// dialog shows, then the owner presses the act's button.
struct RemeasuredAtTheDialog {
    ops: std::path::PathBuf,
    head: String,
    inner: Arc<FakeConfirm>,
}

impl caster_app::confirm::Confirm for RemeasuredAtTheDialog {
    fn ask(&self, req: &caster_app::confirm::ConfirmRequest) -> Choice {
        remeasured(&self.ops, &self.head, "20261101-9-proof-remeasure");
        self.inner.ask(req)
    }

    fn choose_folder(&self, start: Option<&std::path::Path>) -> Option<std::path::PathBuf> {
        self.inner.choose_folder(start)
    }
}

/// Specialists §6.5 (batch-10): the re-measure card is drawn from `owner state`'s `remeasure` row, and the app's accept
/// binds the re-measured head and the proof step that card rendered: another proof, a prefix or nothing is refused
/// before the dialog, Cancel writes nothing, a running proof job refuses it (an approval act), and a re-measure that
/// runs again while the dialog is open is refused after the confirm, nothing written. The act records `baseline accept
/// --env` (an accept with no slice and the head in full) with provenance app; the dialog names the sha8, the change
/// and the directories it captures.
#[test]
fn app_remeasure_accept_binds_the_rendered_sha() {
    let (world, head) = remeasuring(REMEASURE_STEP);
    let core = Arc::new(act_core(&world, &owner_facts()));
    let confirm = Arc::new(FakeConfirm::new(Choice::Act));
    core.set_confirm(confirm.clone());
    let deliver = Arc::new(RecordingDeliver::default());
    core.set_deliver(deliver.clone());
    let t = Acts {
        world,
        core,
        confirm,
        deliver,
    };
    // The card's row: the re-measured head in full, its proof, and what it captures again.
    let state = caster_app::reads::owner_state(&t.core, "demo").unwrap();
    let row = &state["remeasure"][0];
    assert_eq!(row["sha"], json!(head), "{state}");
    assert_eq!(row["step"], REMEASURE_STEP, "{state}");
    assert_eq!(row["specialists"], json!(["alpha"]), "{state}");
    assert_eq!(row["changes"], json!(["alpha: OS testos 0 -> testos 1"]), "{state}");
    assert_eq!(
        row["goldens"],
        json!([{"dir": "specialists/alpha/proof/golden/alpha.shot", "item": "alpha.shot"}]),
        "{state}"
    );
    // The card reads its receipt as `remeasure`'s, which is no slice.
    let shown = caster_app::reads::proof_show(&t.core, "demo", "remeasure").unwrap();
    assert_eq!(shown["receipts"][0]["step"], REMEASURE_STEP, "{shown}");
    assert_eq!(
        shown["receipts"][0]["goldens"][0]["path"], "specialists/alpha/proof/golden/alpha.shot/frame.txt",
        "{shown}"
    );

    // Another proof than the card's, a prefix, or nothing: refused before the dialog, nothing written.
    for (sha, step) in [
        (head.as_str(), "20261101-1-proof-remeasure"),
        (&head[..8], REMEASURE_STEP),
        (head.as_str(), ""),
        ("", REMEASURE_STEP),
    ] {
        assert_eq!(
            code(acts::act_remeasure_accept(&t.core, "demo", sha, step)),
            ErrorCode::Usage,
            "{sha} {step}"
        );
    }
    let e = acts::act_remeasure_accept(&t.core, "demo", &head, "20261101-1-proof-remeasure").unwrap_err();
    assert!(e.message.contains("changed since the card was drawn"), "{}", e.message);
    t.untouched();

    // Cancel writes nothing.
    t.core.set_confirm(Arc::new(FakeConfirm::new(Choice::Cancel)));
    let out = acts::act_remeasure_accept(&t.core, "demo", &head, REMEASURE_STEP).unwrap();
    assert!(out.recorded.is_none());
    assert!(t.acts().is_empty());

    // A running proof job refuses it before the dialog (an approval act).
    let ops = ops_dir(&t.world);
    run_proof_job(&ops, 0);
    t.core.set_confirm(t.confirm.clone());
    assert_eq!(
        code(acts::act_remeasure_accept(&t.core, "demo", &head, REMEASURE_STEP)),
        ErrorCode::RunActive
    );
    assert!(t.acts().is_empty());
    run_proof_job(&ops, 3600);

    // The card's head and proof: `baseline accept --env` recorded with the head in full, provenance app.
    let out = acts::act_remeasure_accept(&t.core, "demo", &head.to_ascii_uppercase(), REMEASURE_STEP).unwrap();
    let act = out.recorded.expect("recorded").act;
    assert_eq!(
        (act.act, act.id.as_deref(), act.sha.as_deref()),
        (ActKind::Accept, None, Some(head.as_str()))
    );
    let lines = t.acts();
    assert_eq!(lines.len(), 1);
    assert_eq!(app_act(&lines[0]).act, ActKind::Accept, "provenance app");
    let shown = t.confirm.shown();
    let message = &shown.last().unwrap().message;
    for want in [
        &format!("integration head {}", &head[..8]),
        "alpha: OS testos 0 -> testos 1",
        "specialists/alpha/proof/golden/alpha.shot",
        REMEASURE_STEP,
    ] {
        assert!(message.contains(want), "{want}: {message}");
    }
    assert!(!message.contains(&head), "sha8 only: {message}");
    // Accepted: the row is gone, and the card's act is refused.
    let state = caster_app::reads::owner_state(&t.core, "demo").unwrap();
    assert!(state.get("remeasure").is_none(), "{state}");
    let e = acts::act_remeasure_accept(&t.core, "demo", &head, REMEASURE_STEP).unwrap_err();
    assert!(e.message.contains("no re-measure waits"), "{}", e.message);
    assert_eq!(t.acts().len(), 1);

    // A re-measure that runs again while the dialog is open: refused after the confirm, nothing written.
    let (world, head) = remeasuring(REMEASURE_STEP);
    let core = Arc::new(act_core(&world, &owner_facts()));
    let inner = Arc::new(FakeConfirm::new(Choice::Act));
    core.set_confirm(Arc::new(RemeasuredAtTheDialog {
        ops: ops_dir(&world),
        head: head.clone(),
        inner: inner.clone(),
    }));
    let e = acts::act_remeasure_accept(&core, "demo", &head, REMEASURE_STEP).unwrap_err();
    assert_eq!(e.code, ErrorCode::Usage, "{e:?}");
    assert!(e.message.contains("changed since the card was drawn"), "{}", e.message);
    assert_eq!(inner.shown().len(), 1, "refused after the dialog, not before");
    assert!(owner_acts(&world).is_empty(), "nothing recorded");
}

#[test]
fn act_request_dialog_shows_text_and_records_app_provenance() {
    let t = Acts::new(Choice::Cancel);
    let out = acts::act_request(&t.core, "demo", "Head", "add a retry test").unwrap();
    assert!(out.cancelled && out.recorded.is_none(), "{out:?}");
    assert!(t.acts().is_empty(), "Cancel records nothing");

    t.core.set_confirm(Arc::new(FakeConfirm::new(Choice::Act)));
    let out = acts::act_request(
        &t.core,
        "demo",
        "head",
        "  add a retry test
with a backoff  ",
    )
    .unwrap();
    let rec = out.recorded.expect("the request is recorded");
    assert_eq!(rec.act.request.as_deref(), Some("R1"));
    let lines = t.acts();
    assert_eq!(lines.len(), 1, "one act");
    let a = app_act(&lines[0]);
    assert_eq!(a.act, ActKind::Request);
    assert_eq!(a.to, ["head"]);
    assert_eq!(
        a.text.as_deref(),
        Some(
            "add a retry test
with a backoff"
        )
    );
    assert_eq!(a.request.as_deref(), Some("R1"));
    assert!(t.deliver.copies().is_empty(), "nothing copied");

    // The dialog states what is written.
    let confirm = Arc::new(FakeConfirm::new(Choice::Cancel));
    t.core.set_confirm(confirm.clone());
    acts::act_request(&t.core, "demo", "head", "add a retry test").unwrap();
    let shown = confirm.shown();
    assert_eq!(shown[0].title, "Ask head · demo");
    assert!(
        shown[0].message.contains(
            "Ask head:
add a retry test"
        ),
        "{}",
        shown[0].message
    );
    assert!(shown[0].message.contains("(provenance: app)"), "{}", shown[0].message);
    assert_eq!(shown[0].buttons.ok, ("Ask".into(), Choice::Act));

    // Refused before any dialog: no name, no text, a text over the cap, a name nobody answers to.
    assert_eq!(code(acts::act_request(&t.core, "demo", " ", "x")), ErrorCode::Usage);
    assert_eq!(code(acts::act_request(&t.core, "demo", "head", "  ")), ErrorCode::Usage);
    assert_eq!(
        code(acts::act_request(&t.core, "demo", "head", &"x".repeat(1001))),
        ErrorCode::Usage
    );
    assert_eq!(
        code(acts::act_request(&t.core, "demo", "nobody", "x")),
        ErrorCode::NotFound
    );
    assert_eq!(confirm.shown().len(), 1, "no dialog for a refused request");
    assert_eq!(t.acts().len(), 1);
}

#[test]
fn act_request_refuses_secret_text() {
    let t = Acts::new(Choice::Act);
    let secret = format!("{}{}", "gsk_", "abcdefghijklmnopqrstuvwxyz012345");
    let e = acts::act_request(&t.core, "demo", "head", &format!("use key {secret}")).unwrap_err();
    assert_eq!(e.code, ErrorCode::SecretDetected);
    assert!(!e.message.contains(&secret), "{}", e.message);
    let e = acts::act_request(&t.core, "demo", &secret, "x").unwrap_err();
    assert_eq!(e.code, ErrorCode::SecretDetected);
    assert!(!e.message.contains(&secret), "{}", e.message);
    // Past the op's ledger line in bytes, though under the character cap: refused before the dialog.
    assert_eq!(
        code(acts::act_request(&t.core, "demo", "head", &"\u{1F600}".repeat(900))),
        ErrorCode::Usage
    );
    t.untouched();
}

#[test]
fn act_cancel_records_cancel() {
    let t = Acts::new(Choice::Act);
    // Nothing to cancel yet: the op refuses after the dialog, and records nothing.
    assert!(acts::act_cancel(&t.core, "demo", "R1").is_err());
    assert!(t.acts().is_empty());
    assert_eq!(code(acts::act_cancel(&t.core, "demo", "fix it")), ErrorCode::Usage);
    assert_eq!(code(acts::act_cancel(&t.core, "demo", "R0")), ErrorCode::Usage);

    acts::act_request(&t.core, "demo", "head", "add a retry test").unwrap();
    let confirm = Arc::new(FakeConfirm::new(Choice::Cancel));
    t.core.set_confirm(confirm.clone());
    assert!(acts::act_cancel(&t.core, "demo", "r001").unwrap().cancelled);
    assert_eq!(t.acts().len(), 1, "Cancel of the dialog records nothing");
    assert_eq!(confirm.shown()[0].title, "Cancel request R1 · demo");
    assert_eq!(confirm.shown()[0].buttons.ok, ("Withdraw".into(), Choice::Act));

    t.core.set_confirm(Arc::new(FakeConfirm::new(Choice::Act)));
    let out = acts::act_cancel(&t.core, "demo", "r001").unwrap();
    assert_eq!(out.recorded.expect("recorded").act.request.as_deref(), Some("R1"));
    let lines = t.acts();
    assert_eq!(lines.len(), 2);
    let a = app_act(&lines[1]);
    assert_eq!((a.act, a.request.as_deref()), (ActKind::Cancel, Some("R1")));
    // A second cancel names a request that is not open any more.
    assert!(acts::act_cancel(&t.core, "demo", "R1").is_err());
    assert_eq!(t.acts().len(), 2);
}

/// `owner state` as the app reads it, typed.
fn owner_state_of(t: &Acts) -> caster_contracts::state::OwnerState {
    serde_json::from_value(caster_app::reads::owner_state(&t.core, "demo").unwrap()).unwrap()
}

/// A quote of `request` held for the owner's go in the world's ops dir, as intake leaves it: its `request.planned`
/// line of `step` for 16 slices (one over the default `quote_hold_over`, 15) and the plan waiting for them.
fn hold_quote(world: &StatusDemo, request: &str, step: &str) {
    let ops = ops_dir(world);
    let ids: Vec<String> = (1..=16).map(|i| format!("G9-S{i}")).collect();
    let mut planned = caster_contracts::ledger::RequestPlanned::default();
    planned.request = request.into();
    planned.step = step.into();
    planned.slices = ids.clone();
    caster_io::ledger::Ledger::open(&ops)
        .unwrap()
        .append(Event::RequestPlanned(planned), Source::engine())
        .unwrap();
    let mut plan = caster_contracts::engine::EnginePlan::default();
    plan.v = 1;
    plan.step = step.into();
    plan.slices = ids
        .into_iter()
        .map(|id| {
            let mut e = caster_contracts::engine::PlanEntry::new(id, "a slice", Vec::new());
            e.request = request.into();
            e
        })
        .collect();
    caster_io::opsfs::write_json(&caster_state::engine::plan_path(&ops), &plan).unwrap();
}

/// Specialists §5.1 (GAP.b): Go… and Cancel… on a request whose quote waits for the owner's go. Each is refused
/// before the dialog unless `owner state` lists the quote; the dialog shows the request's words and its quote, and
/// Cancel of the dialog writes nothing. Go records a go that names the request (provenance app), after which the
/// quote is no longer listed; Cancel of another held quote records the cancel and drops its plan.
#[test]
fn act_go_request_and_cancel_act_on_a_held_quote() {
    let t = Acts::new(Choice::Act);
    acts::act_request(&t.core, "demo", "head", "the hook, then the guide").unwrap();
    acts::act_request(&t.core, "demo", "head", "a retry test").unwrap();
    let confirm = Arc::new(FakeConfirm::new(Choice::Cancel));
    t.core.set_confirm(confirm.clone());
    assert_eq!(code(acts::act_go_request(&t.core, "demo", "R1")), ErrorCode::Usage);
    assert_eq!(code(acts::act_go_request(&t.core, "demo", "go")), ErrorCode::Usage);
    assert!(confirm.shown().is_empty(), "no quote waits yet: no dialog");

    hold_quote(&t.world, "R1", "20260101-0001-plan");
    let state = owner_state_of(&t);
    let rows: Vec<(&str, Option<u32>)> = state
        .requests
        .iter()
        .map(|r| (r.id.as_str(), r.quote.as_ref().map(|q| q.tasks)))
        .collect();
    assert_eq!(rows, [("R1", Some(16)), ("R2", None)]);
    assert!(acts::act_go_request(&t.core, "demo", "r001").unwrap().cancelled);
    let shown = confirm.shown();
    assert_eq!(shown[0].title, "Go for request R1 · demo");
    for says in [
        "R1, asked of head:\nthe hook, then the guide",
        "Its quote: 16 tasks, no estimate yet, over quote_hold_over (15).",
        "The hold on all work stays as it is.",
        "(provenance: app)",
    ] {
        assert!(shown[0].message.contains(says), "{says}: {}", shown[0].message);
    }
    assert_eq!(shown[0].buttons.ok, ("Go".into(), Choice::Act));
    // An open request has no quote to let on.
    assert_eq!(code(acts::act_go_request(&t.core, "demo", "R2")), ErrorCode::Usage);
    assert!(acts::act_cancel(&t.core, "demo", "R1").unwrap().cancelled);
    let shown = confirm.shown();
    assert_eq!(shown.len(), 2);
    for says in ["Its slices are dropped from the waiting plan", "@ops/engine/plan.json"] {
        assert!(shown[1].message.contains(says), "{says}: {}", shown[1].message);
    }
    assert_eq!(t.acts().len(), 2, "the two requests only");

    t.core.set_confirm(Arc::new(FakeConfirm::new(Choice::Act)));
    let out = acts::act_go_request(&t.core, "demo", "R1").unwrap();
    assert_eq!(out.recorded.expect("recorded").act.request.as_deref(), Some("R1"));
    let lines = t.acts();
    let a = app_act(lines.last().unwrap());
    assert_eq!((a.act, a.request.as_deref()), (ActKind::Go, Some("R1")));
    let state = owner_state_of(&t);
    assert!(!state.hold.active, "a request's go is no go of all work, and no hold");
    assert_eq!(state.requests.len(), 1, "R1's quote is let on: {:?}", state.requests);
    assert_eq!(code(acts::act_go_request(&t.core, "demo", "R1")), ErrorCode::Usage);
    assert_eq!(code(acts::act_cancel(&t.core, "demo", "R1")), ErrorCode::Usage);

    // R2 taken in with a held quote (R1's slices added meanwhile), then cancelled: its plan goes.
    let plan = caster_state::engine::plan_path(&ops_dir(&t.world));
    std::fs::remove_file(&plan).unwrap();
    hold_quote(&t.world, "R2", "20260101-0002-plan");
    let out = acts::act_cancel(&t.core, "demo", "R2").unwrap();
    assert_eq!(out.recorded.expect("recorded").act.request.as_deref(), Some("R2"));
    let lines = t.acts();
    let a = app_act(lines.last().unwrap());
    assert_eq!((a.act, a.request.as_deref()), (ActKind::Cancel, Some("R2")));
    assert!(!plan.exists(), "the held plan is dropped");
    assert!(owner_state_of(&t).requests.is_empty());
    assert!(t.deliver.copies().is_empty(), "nothing copied");
}

#[test]
fn act_ops_list_matches_owner_ops() {
    let t = Acts::new(Choice::Act);
    for op in acts::ACT_OPS {
        let e = t
            .core
            .registry
            .get(op)
            .unwrap_or_else(|| panic!("{op} is a registry op"));
        assert!(
            matches!(e.effect, caster_op::Effect::Owner | caster_op::Effect::Ops),
            "{op}: {:?}",
            e.effect
        );
    }
    for op in ["request", "cancel", "machine"] {
        assert!(acts::ACT_OPS.contains(&op), "{op}");
    }
}

#[test]
fn app_act_refuses_secrets() {
    let t = Acts::new(Choice::Act);
    // Assembled at run time, so this file holds no value the lint would refuse.
    let secret = format!("{}{}", "gsk_", "abcdefghijklmnopqrstuvwxyz012345");
    assert_eq!(
        code(acts::act_answer(&t.core, "demo", 1, &format!("b, key {secret}"))),
        ErrorCode::SecretDetected
    );
    assert_eq!(
        code(acts::act_hold(&t.core, "demo", Some(&secret))),
        ErrorCode::SecretDetected
    );
    assert_eq!(
        code(acts::act_go(&t.core, "demo", Some(&secret))),
        ErrorCode::SecretDetected
    );
    assert_eq!(
        code(acts::act_signoff(&t.core, "demo", "first", Some(&secret))),
        ErrorCode::SecretDetected
    );
    assert_eq!(
        code(acts::queue_note(&t.core, "demo", &secret)),
        ErrorCode::SecretDetected
    );
    let e = acts::queue_note(&t.core, "demo", &secret).unwrap_err();
    assert!(
        !e.message.contains(&secret),
        "the error names the pattern class only: {}",
        e.message
    );
    t.untouched();
}

/// Every act, each expected to be refused with `OWNER_ONLY` before any dialog.
fn all_refused(t: &Acts) {
    refuse_merge(&t.world, "G1-S2", &["caster.toml"]);
    let refused: Vec<Result<(), CasterError>> = vec![
        acts::act_hold(&t.core, "demo", None).map(drop),
        acts::act_go(&t.core, "demo", None).map(drop),
        acts::act_signoff(&t.core, "demo", "first", None).map(drop),
        acts::act_answer(&t.core, "demo", 1, "a").map(drop),
        acts::act_allow_protected(&t.core, "demo", "G1-S2", "").map(drop),
        acts::act_baseline_accept(&t.core, "demo", "G1-S2", SHA_A, REBASELINE_STEP).map(drop),
        acts::act_remeasure_accept(&t.core, "demo", SHA_A, REMEASURE_STEP).map(drop),
        acts::queue_note(&t.core, "demo", "x").map(drop),
        acts::act_engine_start(&t.core, "demo").map(drop),
        acts::act_engine_stop(&t.core, "demo").map(drop),
        acts::act_release(&t.core, "demo").map(drop),
        acts::act_request(&t.core, "demo", "head", "x").map(drop),
        acts::act_cancel(&t.core, "demo", "R1").map(drop),
        acts::act_go_request(&t.core, "demo", "R1").map(drop),
        acts::act_machine(&t.core, "demo", "G1-S2@2026-01-01T10:00:00Z").map(drop),
    ];
    for r in refused {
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

#[test]
fn app_owner_acts_refused_under_agent_markers() {
    let world = acts_world();
    let mut vars: BTreeMap<String, String> = world.env_facts().vars;
    vars.insert("CLAUDECODE".into(), "1".into());
    let env = caster_op::EnvFacts::from_vars(vars, false, false).with_ancestry(None);
    let user = caster_contracts::config::UserConfig::default();
    let facts = OwnerFacts::gather(&env, world.root(), &user, None, LaunchProof::Caster { owner: true });
    assert_eq!(facts.agent_markers, ["CLAUDECODE"]);
    let t = Acts::with(Choice::Act, &facts, true);
    all_refused(&t);
    assert!(t.core.owner().reasons[0].contains("CLAUDECODE"));

    // The context's own check refuses too: an app whose start check passed, on an environment with a marker.
    ensure_listed(&world);
    let paths = caster_app::paths::AppPaths::at(world.scratch().join("app-data"));
    let core = AppCore::new(launch_c(&world), env, paths, &owner_facts()).unwrap();
    core.set_confirm(Arc::new(FakeConfirm::new(Choice::Act)));
    let e = acts::act_go(&core, "demo", None).unwrap_err();
    assert_eq!(e.code, ErrorCode::OwnerOnly);
    assert!(e.message.contains("CLAUDECODE"), "{}", e.message);
    assert!(owner_acts(&world).is_empty());
}

#[test]
fn app_owner_acts_refused_with_an_agent_ancestor() {
    let mut facts = owner_facts();
    facts.agent_ancestor = Some("claude".into());
    all_refused(&Acts::with(Choice::Act, &facts, true));
}

#[test]
fn app_owner_acts_refused_on_version_skew() {
    let mut facts = owner_facts();
    facts.cli_version = Some("9.9.0".into());
    all_refused(&Acts::with(Choice::Act, &facts, true));

    // A CLI updated while the app runs: read again before the act, refused, and the change announced.
    let t = Acts::new(Choice::Act);
    let seen = Arc::new(Recorder::default());
    t.core.set_emit(seen.clone());
    assert!(t.core.owner().acts);
    t.core.set_cli_probe(Box::new(|| Some("9.9.0".into())));
    let e = acts::act_go(&t.core, "demo", None).unwrap_err();
    assert_eq!(e.code, ErrorCode::OwnerOnly);
    assert!(e.message.contains("9.9.0"), "{}", e.message);
    let changed = seen.owner.lock().unwrap().clone();
    assert_eq!(changed.len(), 1, "owner:changed once");
    assert!(!changed[0].acts && !t.core.owner().acts);
    t.untouched();
}

#[test]
fn app_owner_acts_refused_on_an_invalid_config() {
    let world = acts_world();
    let bad = world.scratch().join("bad");
    std::fs::create_dir_all(&bad).unwrap();
    std::fs::write(bad.join("caster.toml"), "[[[ not toml").unwrap();
    let text = std::fs::read_to_string(&world.user_file).unwrap();
    let fwd = bad.to_string_lossy().replace('\\', "/");
    std::fs::write(&world.user_file, format!("{text}\n[projects.bad]\nrepo = '{fwd}'\n")).unwrap();
    let mut launch = launch_c(&world);
    launch.project_dir = Some(bad);
    let paths = caster_app::paths::AppPaths::at(world.scratch().join("app-data"));
    let core = AppCore::new(launch, world.env_facts().with_ancestry(None), paths, &owner_facts()).unwrap();
    core.set_confirm(Arc::new(FakeConfirm::new(Choice::Act)));
    // A project whose config does not load never opens (docs/design/app.md §11.4): no slot, so no act can name it.
    assert!(core.slots().is_empty(), "a config error never opens");
    let mode = caster_app::launcher::app_mode(&core);
    assert!(mode.note.contains("caster.toml"), "{}", mode.note);
    let e = acts::act_hold(&core, "bad", None).unwrap_err();
    assert_eq!(e.code, ErrorCode::Usage, "{e:?}");
    assert!(owner_acts(&world).is_empty());
}

#[test]
fn app_refuses_acts_without_launch_proof() {
    let tmp = tempfile::tempdir().unwrap();
    let caster = tmp.path().join("caster.exe");
    let shell = tmp.path().join("powershell.exe");
    std::fs::write(&caster, b"").unwrap();
    std::fs::write(&shell, b"").unwrap();
    let parent = |exe: &std::path::Path, name: &str| ParentFacts {
        pid: Some(42),
        alive: true,
        exe: Some(exe.to_path_buf()),
        name: name.into(),
    };
    let line = launch::parse_line(r#"{"launch":"caster","owner":true,"nonce":"n1"}"#).unwrap();
    let mut refused_line = line.clone();
    refused_line.owner = false;
    // Fake process facts: a shell with no line, a line from a parent that is not `caster`, and `caster app` whose own
    // owner check failed.
    for proof in [
        launch::decide(None, &parent(&shell, "powershell.exe"), std::slice::from_ref(&caster)),
        launch::decide(
            Some(&line),
            &parent(&shell, "powershell.exe"),
            std::slice::from_ref(&caster),
        ),
        launch::decide(
            Some(&refused_line),
            &parent(&caster, "caster.exe"),
            std::slice::from_ref(&caster),
        ),
    ] {
        assert!(!proof.holds(), "{proof:?}");
        let mut facts = owner_facts();
        facts.launch = proof;
        all_refused(&Acts::with(Choice::Act, &facts, true));
    }
    // The proofs that hold: `caster app` with the owner check passed, and Explorer.
    for proof in [
        launch::decide(
            Some(&line),
            &parent(&caster, "caster.exe"),
            std::slice::from_ref(&caster),
        ),
        launch::decide(None, &parent(&shell, "explorer.exe"), std::slice::from_ref(&caster)),
    ] {
        let mut facts = owner_facts();
        facts.launch = proof;
        let t = Acts::with(Choice::Act, &facts, true);
        acts::act_hold(&t.core, "demo", None).expect("an act with a launch proof");
        assert_eq!(t.acts().len(), 1);
    }
}

#[test]
fn app_act_asks_one_dialog_at_a_time() {
    let t = Acts::new(Choice::Act);
    let held = t.core.confirm_slot().take().unwrap();
    let e = acts::act_go(&t.core, "demo", None).unwrap_err();
    assert_eq!(e.message, "another confirmation is open");
    drop(held);
    acts::act_go(&t.core, "demo", None).unwrap();
    assert_eq!(t.acts().len(), 1);
}

fn request(cmd: &str, body: Value) -> InvokeRequest {
    InvokeRequest {
        cmd: cmd.into(),
        callback: CallbackFn(0),
        error: CallbackFn(1),
        url: "http://tauri.localhost".parse().unwrap(),
        body: InvokeBody::Json(body),
        headers: Default::default(),
        invoke_key: INVOKE_KEY.to_string(),
    }
}

#[test]
fn app_act_answer_through_the_ipc_records_once_or_not_at_all() {
    let t = Acts::new(Choice::Cancel);
    let app = caster_app::builder(t.core.clone(), mock_builder())
        .build(tauri::generate_context!())
        .expect("the mock app builds with the real context");
    let webview = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .expect("the main window");
    let call = |cmd: &str, body: Value| -> Result<Value, Value> {
        get_ipc_response(&webview, request(cmd, body)).map(|b| b.deserialize::<Value>().unwrap())
    };
    let answer = json!({"project": "demo", "n": 1, "answer": "b (Exponential backoff, 5 tries)"});

    // Cancel: nothing recorded.
    let out = call("act_answer", answer.clone()).expect("act_answer answers");
    assert_eq!(out["cancelled"], json!(true), "{out}");
    assert!(t.acts().is_empty());

    // The act: one ledger act with provenance app, and no hand-off.
    t.core.set_confirm(Arc::new(FakeConfirm::new(Choice::Act)));
    let out = call("act_answer", answer.clone()).expect("act_answer answers");
    assert_eq!(
        (out["cancelled"].clone(), out["recorded"]["recorded"].clone()),
        (json!(false), json!(true)),
        "{out}"
    );
    assert!(out.get("told").is_none(), "{out}");
    let lines = t.acts();
    assert_eq!(lines.len(), 1, "one act");
    app_act(&lines[0]);
    let raw = std::fs::read_to_string(ops_dir(&t.world).join("ledger.jsonl")).unwrap();
    assert!(raw.contains(r#""provenance":{"app":{}}"#), "{raw}");

    // Arguments are checked: a question number is a number, the texts are capped.
    for body in [
        json!({"project": "demo", "n": "1", "answer": "a"}),
        json!({"project": "demo", "n": -1, "answer": "a"}),
        json!({"project": "demo", "answer": "a"}),
        json!({"project": "demo", "n": 1, "answer": "x".repeat(2001)}),
    ] {
        assert!(call("act_answer", body.clone()).is_err(), "{body}");
    }
    assert_eq!(t.acts().len(), 1);

    // The other acts answer through the IPC too.
    let out = call("act_go", json!({"project": "demo"})).expect("act_go");
    assert_eq!(out["recorded"]["act"]["act"], json!("go"), "{out}");
    t.core.set_confirm(Arc::new(FakeConfirm::new(Choice::Add)));
    let out = call("queue_note", json!({"project": "demo", "text": "rerun the bench"})).expect("queue_note");
    t.core.set_confirm(Arc::new(FakeConfirm::new(Choice::Act)));
    assert!(
        out["recorded"]["line"].as_str().unwrap().ends_with("rerun the bench"),
        "{out}"
    );
    for (cmd, body) in [
        ("act_hold", json!({"project": "demo", "reason": "ci red"})),
        ("act_signoff", json!({"project": "demo", "gate": "first"})),
    ] {
        call(cmd, body).unwrap_or_else(|e| panic!("{cmd}: {e}"));
    }
    let e = call(
        "act_allow_protected",
        json!({"project": "demo", "id": "G1-S2", "sha": ""}),
    )
    .unwrap_err();
    assert_eq!(e["code"], "USAGE", "no open request: {e}");
    assert_eq!(t.acts().len(), 4);
}

/// Records the owner check changes.
#[derive(Default)]
struct Recorder {
    owner: Mutex<Vec<OwnerCheck>>,
}

impl Emit for Recorder {
    fn projects_changed(&self, _: &AppCore) {}
    fn status_changed(&self, _: &caster_app::ipc::types::StatusChanged) {}
    fn notice(&self, _: &caster_app::ipc::types::Notice) {}
    fn owner_changed(&self, c: &OwnerCheck) {
        self.owner.lock().unwrap().push(c.clone());
    }
}

#[test]
fn app_act_outcomes_snapshot() {
    // The acts' world as the frontend tests see it (§6.3): a ready gate, an open question, a protected request.
    let t = Acts::new(Choice::Act);
    refuse_merge(&t.world, "G1-S2", &["caster.toml", "docs/process/plan.toml"]);
    let scratch = t.world.scratch().to_path_buf();
    let snap = |name: &str, v: &Value| insta::assert_json_snapshot!(name, redact(v, &scratch));
    snap("owner_state", &caster_app::reads::owner_state(&t.core, "demo").unwrap());
    snap("questions", &caster_app::reads::questions(&t.core, "demo").unwrap());

    let answered = acts::act_answer(&t.core, "demo", 1, "b (Exponential backoff, 5 tries)").unwrap();
    snap("act_answer", &json(&answered));
    t.core.set_confirm(Arc::new(FakeConfirm::new(Choice::Cancel)));
    snap("act_cancelled", &json(&acts::act_go(&t.core, "demo", None).unwrap()));
    t.core.set_confirm(Arc::new(FakeConfirm::new(Choice::Add)));
    let mut note = json(&acts::queue_note(&t.core, "demo", "rerun the bench").unwrap());
    // The owner's local date and time of the note.
    note["recorded"]["date"] = json!("[date]");
    note["recorded"]["line"] = json!("- [time] rerun the bench");
    let path = note["recorded"]["path"].as_str().unwrap().to_string();
    note["recorded"]["path"] = json!(
        path.rsplit_once('/')
            .map(|(d, _)| format!("{d}/[date].md"))
            .unwrap_or(path)
    );
    snap("queue_note", &note);
}
