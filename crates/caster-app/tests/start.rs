//! D8b orchestrator starts use recording consoles and scripted confirms; no process or native window opens.

mod common;

use caster_app::confirm::{Choice, FakeConfirm};
use caster_app::console::{self, ConsoleCommand, RecordingConsole};
use caster_app::ipc::types::StartWord;
use caster_app::state::AppCore;
use caster_contracts::ErrorCode;
use caster_testkit::worlds::{StatusDemo, status_demo};
use common::*;
use serde::Serialize;
use serde_json::Value;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// A session list that shows the orchestrator from read number `from` on (0: always), until `end` reads in all.
struct Appears {
    reads: AtomicUsize,
    from: usize,
    end: AtomicUsize,
    session: caster_contracts::session::SessionInfo,
}

impl Appears {
    fn new(from: usize, session: caster_contracts::session::SessionInfo) -> Self {
        Self {
            reads: AtomicUsize::new(0),
            from,
            end: AtomicUsize::new(usize::MAX),
            session,
        }
    }

    /// The orchestrator is gone from the next read on.
    fn end(&self) {
        self.end.store(self.reads.load(Ordering::SeqCst), Ordering::SeqCst);
    }
}

impl caster_op::SessionSource for Appears {
    fn sessions(
        &self,
        _all: bool,
    ) -> Result<Vec<caster_contracts::session::SessionInfo>, caster_contracts::CasterError> {
        let n = self.reads.fetch_add(1, Ordering::SeqCst);
        Ok(if n >= self.from && n < self.end.load(Ordering::SeqCst) {
            vec![self.session.clone()]
        } else {
            Vec::new()
        })
    }

    fn subagents(
        &self,
        _: &str,
    ) -> Result<Vec<caster_contracts::session::SubagentInfo>, caster_contracts::CasterError> {
        Ok(Vec::new())
    }
}

struct Fixture {
    world: StatusDemo,
    core: AppCore,
    console: Arc<RecordingConsole>,
    confirm: Arc<FakeConfirm>,
    caster: std::path::PathBuf,
}

fn fixture(choice: Choice, live: bool) -> Fixture {
    let world = status_demo();
    let core = act_core(&world, &owner_facts());
    let sessions = if live {
        vec![orchestrator(world.root())]
    } else {
        Vec::new()
    };
    core.sessions.set_source(Arc::new(FixedSessions(sessions)));
    let bin = world.scratch().join("start-bin");
    std::fs::create_dir_all(&bin).unwrap();
    let caster = bin.join(caster_app::version::caster_file());
    std::fs::write(&caster, b"fake").unwrap();
    let mut core = core;
    core.app_exe = Some(bin.join("caster-app.exe"));
    let console = Arc::new(RecordingConsole::default());
    let confirm = Arc::new(FakeConfirm::new(choice));
    core.set_console(console.clone());
    core.set_confirm(confirm.clone());
    Fixture {
        world,
        core,
        console,
        confirm,
        caster,
    }
}

fn snap(name: &str, value: &impl Serialize, scratch: &Path) {
    insta::with_settings!({ prepend_module_to_snapshot => false }, {
        insta::assert_json_snapshot!(format!("start__{name}"), redact(&json(value), scratch));
    });
}

#[test]
fn console_commands_are_fixed() {
    let f = fixture(Choice::Run, false);
    assert_eq!(
        ConsoleCommand::Up.argv(&f.core.env, f.core.app_exe.as_deref()).unwrap(),
        [f.caster.to_string_lossy().into_owned(), "up".into()]
    );
}

#[test]
fn app_start_opens_one_console_per_project() {
    let f = fixture(Choice::Run, false);
    let state = console::session_start(&f.core, "demo").unwrap();
    assert_eq!(state.state, StartWord::Starting);
    let calls = f.console.calls();
    assert_eq!(calls.len(), 1);
    // The app runs on the world's user config (`CASTER_CONFIG`): `caster up` reads the same one (§11.5).
    let config = f.core.cli_config().expect("the world names its user config");
    assert_eq!(
        calls[0].argv,
        [
            f.caster.to_string_lossy().into_owned(),
            "up".into(),
            "--config".into(),
            caster_app::paths::plain(&config).to_string_lossy().into_owned(),
        ]
    );
    assert_eq!(calls[0].cwd, f.core.slot("demo").unwrap().repo);
    assert!(f.confirm.shown()[0].message.contains("The app types nothing"));
    assert!(owner_acts(&f.world).is_empty(), "a start records no app owner act");
    let e = console::session_start(&f.core, "demo").unwrap_err();
    assert_eq!(e.code, ErrorCode::RunActive);
    assert_eq!(f.console.calls().len(), 1);
    assert_eq!(
        f.confirm.shown().len(),
        1,
        "the second start is refused before its dialog"
    );
    snap("starting", &state, f.world.scratch());
}

#[test]
fn app_start_cancel_opens_nothing() {
    let f = fixture(Choice::Cancel, false);
    let state = console::session_start(&f.core, "demo").unwrap();
    assert_eq!(state.state, StartWord::None);
    assert!(f.console.calls().is_empty());
    assert_eq!(f.confirm.shown().len(), 1);
}

#[test]
fn app_start_refused_without_owner_check() {
    let world = status_demo();
    let mut facts = owner_facts();
    facts.agent_markers = vec!["CASTER_AGENT_SHELL".into()];
    let core = act_core(&world, &facts);
    core.sessions.set_source(Arc::new(FixedSessions(Vec::new())));
    let console = Arc::new(RecordingConsole::default());
    let confirm = Arc::new(FakeConfirm::new(Choice::Run));
    core.set_console(console.clone());
    core.set_confirm(confirm.clone());
    assert_eq!(
        console::session_start(&core, "demo").unwrap_err().code,
        ErrorCode::OwnerOnly
    );
    assert!(console.calls().is_empty());
    assert!(confirm.shown().is_empty());

    // The second check, after the click: the CLI changed while the dialog was open.
    let f = fixture(Choice::Run, false);
    let checks = Arc::new(AtomicUsize::new(0));
    let probe = checks.clone();
    f.core.set_cli_probe(Box::new(move || {
        Some(if probe.fetch_add(1, Ordering::SeqCst) == 0 {
            caster_app::version::APP_VERSION.into()
        } else {
            "different".into()
        })
    }));
    assert_eq!(
        console::session_start(&f.core, "demo").unwrap_err().code,
        ErrorCode::OwnerOnly
    );
    assert_eq!(f.confirm.shown().len(), 1, "refused after the dialog");
    assert!(f.console.calls().is_empty());
}

#[test]
fn app_start_refused_while_an_orchestrator_runs() {
    let f = fixture(Choice::Run, true);
    let e = console::session_start(&f.core, "demo").unwrap_err();
    assert_eq!(e.code, ErrorCode::RunActive);
    assert!(e.message.contains("main (a3f9c2)"));
    assert!(f.console.calls().is_empty());
    assert!(f.confirm.shown().is_empty());
    assert_eq!(
        console::session_start_state(&f.core, "demo").unwrap().state,
        StartWord::Running
    );
}

#[test]
fn app_start_refused_when_an_orchestrator_appears_during_the_confirm() {
    let f = fixture(Choice::Run, false);
    // The first read (before the dialog) finds none; the read after the click finds one.
    f.core
        .sessions
        .set_source(Arc::new(Appears::new(1, orchestrator(f.world.root()))));
    let e = console::session_start(&f.core, "demo").unwrap_err();
    assert_eq!(e.code, ErrorCode::RunActive);
    assert!(e.message.contains("main (a3f9c2)"), "{}", e.message);
    assert_eq!(f.confirm.shown().len(), 1);
    assert!(f.console.calls().is_empty());
}

#[test]
fn app_start_follows_the_session_until_it_registers_and_ends() {
    let f = fixture(Choice::Run, false);
    let sessions = Arc::new(Appears::new(2, orchestrator(f.world.root())));
    f.core.sessions.set_source(sessions.clone());
    console::session_start(&f.core, "demo").unwrap();
    // The worker's follow, after the session registered.
    f.core.sessions.invalidate();
    console::follow(&f.core);
    assert_eq!(
        console::session_start_state(&f.core, "demo").unwrap().state,
        StartWord::Running
    );
    // The session ended: the start is over and Start is offered again.
    sessions.end();
    f.core.sessions.invalidate();
    console::follow(&f.core);
    let words: Vec<StartWord> = f.console.events().iter().map(|e| e.state.state).collect();
    assert_eq!(words, [StartWord::Starting, StartWord::Running, StartWord::None]);
    assert!(f.console.events().iter().all(|e| e.project == "demo"));
    console::session_start(&f.core, "demo").unwrap();
    assert_eq!(f.console.calls().len(), 2);
}

#[test]
fn app_start_reports_the_exit_code() {
    let f = fixture(Choice::Run, false);
    console::session_start(&f.core, "demo").unwrap();
    f.console.exit(0, 6);
    let state = console::session_start_state(&f.core, "demo").unwrap();
    assert_eq!(state.state, StartWord::Failed);
    assert_eq!(state.exit, Some(6));
    assert!(state.note.contains("owner check refused"));
    snap("failed", &state, f.world.scratch());
}

#[test]
fn app_start_commands_answer_through_the_ipc() {
    let f = fixture(Choice::Cancel, false);
    let core = Arc::new(f.core);
    let app = caster_app::builder(core, tauri::test::mock_builder())
        .build(tauri::generate_context!())
        .unwrap();
    let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    let call = |cmd: &str| {
        let request = tauri::webview::InvokeRequest {
            cmd: cmd.into(),
            callback: tauri::ipc::CallbackFn(0),
            error: tauri::ipc::CallbackFn(1),
            url: "http://tauri.localhost".parse().unwrap(),
            body: tauri::ipc::InvokeBody::Json(serde_json::json!({"project": "demo"})),
            headers: Default::default(),
            invoke_key: tauri::test::INVOKE_KEY.to_string(),
        };
        tauri::test::get_ipc_response(&window, request).map(|b| b.deserialize::<Value>().unwrap())
    };
    assert_eq!(call("session_start_state").unwrap()["state"], "none");
    assert_eq!(call("session_start").unwrap()["state"], "none");
    assert!(f.console.calls().is_empty());
}

/// A confirm that holds its dialog open until the test answers it.
struct HeldConfirm {
    entered: std::sync::mpsc::Sender<()>,
    answer: std::sync::Mutex<std::sync::mpsc::Receiver<Choice>>,
}

impl caster_app::confirm::Confirm for HeldConfirm {
    fn ask(&self, _req: &caster_app::confirm::ConfirmRequest) -> Choice {
        let _ = self.entered.send(());
        self.answer.lock().unwrap().recv().unwrap_or(Choice::Cancel)
    }

    fn choose_folder(&self, _start: Option<&std::path::Path>) -> Option<std::path::PathBuf> {
        None
    }
}

#[test]
fn app_start_refused_while_its_confirm_is_open() {
    let f = fixture(Choice::Run, false);
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (answer_tx, answer_rx) = std::sync::mpsc::channel();
    f.core.set_confirm(Arc::new(HeldConfirm {
        entered: entered_tx,
        answer: std::sync::Mutex::new(answer_rx),
    }));
    let console = f.console.clone();
    let core = Arc::new(f.core);
    let first = {
        let core = core.clone();
        std::thread::spawn(move || console::session_start(&core, "demo"))
    };
    entered_rx.recv().unwrap();
    // The first start's dialog is open: a second start of the same project is refused before anything else.
    let e = console::session_start(&core, "demo").unwrap_err();
    assert_eq!(e.code, ErrorCode::LockTimeout);
    assert!(
        e.message.contains("start of this project is being confirmed"),
        "{}",
        e.message
    );
    assert!(console.calls().is_empty(), "no console while the dialog is open");
    answer_tx.send(Choice::Run).unwrap();
    assert_eq!(first.join().unwrap().unwrap().state, StartWord::Starting);
    assert_eq!(
        console.calls().len(),
        1,
        "one console: the first start's, and no second"
    );
    assert_eq!(
        console::session_start(&core, "demo").unwrap_err().code,
        ErrorCode::RunActive,
        "and once it opened, the start in flight refuses another"
    );
    assert_eq!(console.calls().len(), 1);
}
