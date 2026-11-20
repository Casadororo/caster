//! D8a adoption through `FakeCli` and `FakeConfirm`: no test starts a process or opens a native dialog.

mod common;

use caster_app::adopt::{self, CliCall, CliOutput, FakeCli, TransactionId};
use caster_app::confirm::{Choice, FakeConfirm};
use caster_app::ipc::types::{AdoptStepKind, OwnerLanguage, StepState};
use caster_contracts::adopt::{
    CheckResult, CheckStatus, DoctorReport, InitOutput, RollbackOutput, SetupOutput, TxnAction, TxnPlan, TxnResult,
    TxnStep,
};
use caster_contracts::{CasterError, ErrorCode};
use caster_testkit::worlds::status_demo;
use common::*;
use serde::Serialize;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn output<T: Serialize>(value: T) -> Result<CliOutput, CasterError> {
    Ok(CliOutput::data(serde_json::to_value(value).unwrap()))
}

fn plan(diff: &str) -> TxnPlan {
    let mut step = TxnStep::default();
    step.path = "caster.toml".into();
    step.action = TxnAction::Create;
    step.diff = diff.into();
    let mut plan = TxnPlan::default();
    plan.label = "init".into();
    plan.steps = vec![step];
    plan
}

fn init(diff: &str) -> Result<CliOutput, CasterError> {
    let mut out = InitOutput::default();
    out.preset = "rust".into();
    out.plan = plan(diff);
    output(out)
}

fn init_applied(id: &str, diff: &str) -> Result<CliOutput, CasterError> {
    let mut result = TxnResult::default();
    result.id = id.into();
    result.applied = vec!["caster.toml".into()];
    let mut out = InitOutput::default();
    out.preset = "rust".into();
    out.plan = plan(diff);
    out.result = Some(result);
    output(out)
}

fn setup_plan() -> Result<CliOutput, CasterError> {
    let mut out = SetupOutput::default();
    out.plan = plan("--- a/user/config.toml\n+++ b/user/config.toml\n+projects = true\n");
    output(out)
}

fn doctor() -> Result<CliOutput, CasterError> {
    let mut out = DoctorReport::default();
    out.ok = true;
    output(out)
}

fn no_repo() -> Result<CliOutput, CasterError> {
    Ok(CliOutput::error(
        CasterError::new(ErrorCode::NotFound, "not inside a git repository").with_run("git init"),
    ))
}

fn fixture(
    choice: Choice,
    answers: impl IntoIterator<Item = Result<CliOutput, CasterError>>,
) -> (App, Arc<FakeCli>, Arc<FakeConfirm>, PathBuf) {
    let mut app = App::new();
    app.core.env = app.core.env.clone().with_ancestry(None);
    let folder = app.world.scratch().join("adopt-me");
    std::fs::create_dir_all(&folder).unwrap();
    let folder = std::fs::canonicalize(folder).unwrap();
    let cli = Arc::new(FakeCli::new(answers));
    let confirm = Arc::new(FakeConfirm::with_folder(choice, folder.clone()));
    app.core.set_cli(cli.clone());
    app.core.set_confirm(confirm.clone());
    (app, cli, confirm, folder)
}

fn snap(name: &str, value: &impl Serialize, scratch: &Path) {
    insta::with_settings!({ prepend_module_to_snapshot => false }, {
        insta::assert_json_snapshot!(format!("adopt__{name}"), redact(&json(value), scratch));
    });
}

#[test]
fn adopt_argv_is_fixed() {
    let txn = TransactionId::new("20261119-abcdef").unwrap();
    let cases = [
        (CliCall::GitInit, vec!["init"]),
        (
            CliCall::InitPlan(OwnerLanguage::En),
            vec!["init", "--plan", "--json", "--lang", "en"],
        ),
        (
            CliCall::InitPlan(OwnerLanguage::PtBr),
            vec!["init", "--plan", "--json", "--lang", "pt-BR"],
        ),
        (
            CliCall::InitApply(OwnerLanguage::En),
            vec!["init", "--yes", "--json", "--lang", "en"],
        ),
        (CliCall::SetupPlan, vec!["setup", "--plan", "--json"]),
        (CliCall::SetupApply, vec!["setup", "--yes", "--json"]),
        (
            CliCall::Rollback(txn),
            vec!["rollback", "20261119-abcdef", "--yes", "--json"],
        ),
        (CliCall::Doctor, vec!["doctor", "--json"]),
        (CliCall::GateInstallPlan, vec!["gate", "install", "--plan", "--json"]),
        (CliCall::GateInstall, vec!["gate", "install", "--json"]),
    ];
    for (call, want) in cases {
        assert_eq!(call.argv(), want, "{call:?}");
    }
    for bad in ["", "../other", "txn --all", "a/b"] {
        assert!(TransactionId::new(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn adopt_pick_and_apply_init_use_the_fakes() {
    let diff = "--- a/caster.toml\n+++ b/caster.toml\n+[project]\n";
    let (app, cli, confirm, folder) = fixture(
        Choice::Run,
        [init(diff), init(diff), init_applied("20261119-abcdef", diff), doctor()],
    );
    let picked = adopt::adopt_pick(&app.core).unwrap();
    assert_eq!(picked.folder.as_ref().unwrap().shown, folder.to_string_lossy());
    assert_eq!(confirm.pick_count(), 1);
    assert_eq!(
        cli.calls().iter().map(|c| c.call.clone()).collect::<Vec<_>>(),
        [CliCall::InitPlan(OwnerLanguage::En)]
    );
    snap("pick", &picked, app.world.scratch());

    let applied = adopt::adopt_apply(&app.core, AdoptStepKind::Init, Some(OwnerLanguage::En)).unwrap();
    assert_eq!(applied.steps[1].state, StepState::Done);
    assert_eq!(
        applied.steps[1].result.as_ref().unwrap().txn.as_deref(),
        Some("20261119-abcdef")
    );
    let applies = cli
        .calls()
        .iter()
        .filter(|c| c.call == CliCall::InitApply(OwnerLanguage::En))
        .count();
    assert_eq!(applies, 1);
    assert!(cli.calls().iter().all(|c| c.cwd == folder));
    snap("apply", &applied, app.world.scratch());
}

#[test]
fn adopt_cancel_runs_nothing() {
    let diff = "+[project]\n";
    let (app, cli, confirm, _) = fixture(Choice::Cancel, [init(diff), init(diff)]);
    adopt::adopt_pick(&app.core).unwrap();
    let before = cli.calls().len();
    adopt::adopt_apply(&app.core, AdoptStepKind::Init, None).unwrap();
    assert_eq!(cli.calls().len(), before + 1, "only the required pre-confirm plan ran");
    assert!(
        !cli.calls()
            .iter()
            .any(|c| matches!(c.call, CliCall::InitApply(_) | CliCall::Doctor))
    );
    assert_eq!(confirm.shown().len(), 1);
    assert!(confirm.shown()[0].choices().contains(&Choice::Run));
}

#[test]
fn adopt_refused_without_owner_check() {
    let world = status_demo();
    let mut facts = owner_facts();
    facts.agent_markers = vec!["CASTER_AGENT_SHELL".into()];
    let core = act_core(&world, &facts);
    let cli = Arc::new(FakeCli::default());
    let confirm = Arc::new(FakeConfirm::new(Choice::Run));
    core.set_cli(cli.clone());
    core.set_confirm(confirm.clone());
    let e = adopt::adopt_pick(&core).unwrap_err();
    assert_eq!(e.code, ErrorCode::OwnerOnly);
    assert_eq!(cli.calls().len(), 0);
    assert_eq!(confirm.pick_count(), 0, "refused before the picker");

    let world = status_demo();
    let mut facts = owner_facts();
    facts.cli_version = Some(caster_app::version::APP_VERSION.into());
    let core = act_core(&world, &facts);
    let invalid = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let probe = invalid.clone();
    core.set_cli_probe(Box::new(move || {
        Some(if probe.load(std::sync::atomic::Ordering::SeqCst) {
            "different".into()
        } else {
            caster_app::version::APP_VERSION.into()
        })
    }));
    let diff = "+[project]\n";
    let folder = world.scratch().join("owner-adopt");
    std::fs::create_dir_all(&folder).unwrap();
    let folder = std::fs::canonicalize(folder).unwrap();
    let cli = Arc::new(FakeCli::new([
        init(diff),
        init(diff),
        init_applied("20261119-abcdef", diff),
        doctor(),
    ]));
    let confirm = Arc::new(FakeConfirm::with_folder(Choice::Run, folder));
    core.set_cli(cli.clone());
    core.set_confirm(confirm.clone());
    adopt::adopt_pick(&core).unwrap();
    adopt::adopt_apply(&core, AdoptStepKind::Init, None).unwrap();
    invalid.store(true, std::sync::atomic::Ordering::SeqCst);
    let before = cli.calls().len();
    for result in [
        adopt::adopt_plan(&core, AdoptStepKind::Init, None),
        adopt::adopt_apply(&core, AdoptStepKind::Init, None),
        adopt::adopt_undo(&core),
    ] {
        assert_eq!(result.unwrap_err().code, ErrorCode::OwnerOnly);
    }
    assert_eq!(cli.calls().len(), before);
    assert_eq!(confirm.shown().len(), 1);

    let world = status_demo();
    let core = act_core(&world, &facts);
    let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let probe = calls.clone();
    core.set_cli_probe(Box::new(move || {
        let n = probe.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Some(if n < 3 {
            caster_app::version::APP_VERSION.into()
        } else {
            "different".into()
        })
    }));
    let cli = Arc::new(FakeCli::new([init(diff), init(diff)]));
    let folder = world.scratch().join("second-owner-check");
    std::fs::create_dir_all(&folder).unwrap();
    let folder = std::fs::canonicalize(folder).unwrap();
    let confirm = Arc::new(FakeConfirm::with_folder(Choice::Run, folder));
    core.set_cli(cli.clone());
    core.set_confirm(confirm.clone());
    adopt::adopt_pick(&core).unwrap();
    let e = adopt::adopt_apply(&core, AdoptStepKind::Init, None).unwrap_err();
    assert_eq!(e.code, ErrorCode::OwnerOnly, "the check after the confirm refused");
    assert_eq!(confirm.shown().len(), 1, "refused after the dialog, not before it");
    assert!(!cli.calls().iter().any(|c| matches!(c.call, CliCall::InitApply(_))));
}

#[test]
fn adopt_apply_refuses_a_changed_plan() {
    let mut initial = InitOutput::default();
    initial.preset = "rust".into();
    initial.chained = vec!["husky".into()];
    initial.lfs = true;
    initial.plan = plan("+old = true\n");
    let (app, cli, confirm, _) = fixture(Choice::Run, [output(initial), init("+new = true\n")]);
    adopt::adopt_pick(&app.core).unwrap();
    let view = adopt::adopt_apply(&app.core, AdoptStepKind::Init, None).unwrap();
    assert_eq!(view.steps[1].state, StepState::Refused);
    assert!(view.steps[1].note.contains("folder changed"));
    let changed = view.plan.unwrap();
    assert_eq!(changed.files[0].lines.last().unwrap().text, "+new = true");
    assert_eq!(changed.preset.as_deref(), Some("rust"));
    assert_eq!(changed.chained, ["husky"]);
    assert!(changed.lfs);
    assert!(!cli.calls().iter().any(|c| matches!(c.call, CliCall::InitApply(_))));
    assert_eq!(confirm.shown().len(), 0, "a changed plan never reaches the confirm");
}

#[test]
fn adopt_reports_a_failed_transaction() {
    let diff = "+[project]\n";
    let (app, _, _, _) = fixture(
        Choice::Run,
        [
            init(diff),
            init(diff),
            Ok(CliOutput::error(
                CasterError::new(ErrorCode::TxnFailed, "write failed").with_run("caster init --yes"),
            )),
            doctor(),
        ],
    );
    adopt::adopt_pick(&app.core).unwrap();
    let view = adopt::adopt_apply(&app.core, AdoptStepKind::Init, None).unwrap();
    let result = view.steps[1].result.as_ref().unwrap();
    assert_eq!(result.error.as_ref().unwrap().code, ErrorCode::TxnFailed);
    assert_eq!(
        result.note,
        "nothing was changed; run `caster init --yes` in a terminal"
    );
    assert_eq!(view.steps[1].state, StepState::Failed);
}

#[test]
fn adopt_output_is_redacted() {
    let secret = format!("ghp_{}", "A".repeat(36));
    let diff = format!("--- a/caster.toml\n+++ b/caster.toml\n+token = \"{secret}\"\n");
    let (app, _, _, _) = fixture(Choice::Run, [init(&diff)]);
    let view = adopt::adopt_pick(&app.core).unwrap();
    let text = serde_json::to_string(&view).unwrap();
    assert!(!text.contains(&secret));
    assert!(text.contains("[redacted:"));

    let error = CasterError::new(ErrorCode::Io, format!("could not write {secret}"))
        .with_run(&format!("caster repair --token {secret}"));
    let (app, _, _, _) = fixture(Choice::Run, [Err(error)]);
    let view = adopt::adopt_pick(&app.core).unwrap();
    let text = serde_json::to_string(&view).unwrap();
    assert!(!text.contains(&secret));
    assert!(text.contains("[redacted:"));

    let world = status_demo();
    let core = act_core(&world, &owner_facts());
    let mut check = CheckResult::new("CFG001", "CFG", CheckStatus::Fail, format!("token {secret}"));
    check.evidence = vec![secret.clone()];
    check.fix = Some(format!("caster config --token {secret}"));
    let mut report = DoctorReport::default();
    report.checks = vec![check];
    core.set_cli(Arc::new(FakeCli::new([output(report)])));
    let text = serde_json::to_string(&caster_app::checks::checks_run(&core, "demo").unwrap()).unwrap();
    assert!(!text.contains(&secret));
    assert!(text.contains("[redacted:"));
}

#[test]
fn adopt_git_init_only_outside_a_repository() {
    let diff = "+[project]\n";
    let (app, cli, _, _) = fixture(
        Choice::Run,
        [
            no_repo(),
            no_repo(),
            Ok(CliOutput::data(Value::Null)),
            init(diff),
            doctor(),
        ],
    );
    adopt::adopt_pick(&app.core).unwrap();
    let view = adopt::adopt_apply(&app.core, AdoptStepKind::Git, None).unwrap();
    assert_eq!(view.steps[0].state, StepState::Done);
    assert_eq!(cli.calls().iter().filter(|c| c.call == CliCall::GitInit).count(), 1);
    assert!(view.plan.is_some());

    let (app, cli, _, _) = fixture(Choice::Run, [init(diff), init(diff)]);
    adopt::adopt_pick(&app.core).unwrap();
    adopt::adopt_apply(&app.core, AdoptStepKind::Git, None).unwrap();
    assert!(!cli.calls().iter().any(|c| c.call == CliCall::GitInit));
}

#[test]
fn adopt_undo_only_what_the_app_applied() {
    let diff = "+[project]\n";
    let (app, cli, _, _) = fixture(
        Choice::Run,
        [init(diff), init(diff), init_applied("20261119-abcdef", diff), doctor()],
    );
    adopt::adopt_pick(&app.core).unwrap();
    adopt::adopt_apply(&app.core, AdoptStepKind::Init, None).unwrap();
    let mut result = TxnResult::default();
    result.id = "20261119-abcdef".into();
    result.applied = vec!["caster.toml".into()];
    result.rolled_back = true;
    let mut rollback = RollbackOutput::default();
    rollback.result = Some(result);
    cli.push(output(rollback));
    let view = adopt::adopt_undo(&app.core).unwrap();
    assert!(view.steps[1].result.as_ref().unwrap().rolled_back);
    assert!(matches!(cli.calls().last().unwrap().call, CliCall::Rollback(_)));
    assert_eq!(cli.calls().last().unwrap().call.argv()[1], "20261119-abcdef");
    let before = cli.calls().len();
    assert!(adopt::adopt_undo(&app.core).is_err());
    assert_eq!(
        cli.calls().len(),
        before,
        "the app has no second transaction to roll back"
    );
    snap("undo", &view, app.world.scratch());
}

#[test]
fn adopt_picker_path_stays_in_rust() {
    let (app, cli, confirm, folder) = fixture(Choice::Run, [init("+[project]\n")]);
    let view = adopt::adopt_pick(&app.core).unwrap();
    assert_eq!(confirm.pick_count(), 1);
    assert_eq!(cli.calls()[0].cwd, folder);
    assert_eq!(adopt::adopt_view(&app.core).folder, view.folder);
    assert!(adopt::adopt_close(&app.core).folder.is_none());
    assert_eq!(cli.calls().len(), 1, "view and close need no path and no CLI call");
    let adopt_commands: Vec<_> = caster_app::ipc::manifest::COMMAND_SPECS
        .iter()
        .filter(|c| c.name.starts_with("adopt_"))
        .collect();
    assert!(
        adopt_commands
            .iter()
            .find(|c| c.name == "adopt_pick")
            .unwrap()
            .args
            .is_empty()
    );
    assert!(
        adopt_commands
            .iter()
            .flat_map(|c| c.args)
            .all(|a| !matches!(a.name, "path" | "folder" | "cwd"))
    );
    // No argument of the adoption, checks or start commands can carry a path: each is a project ID, a check ID or
    // one of the app's closed enums.
    use caster_app::ipc::manifest::{ArgType, Input};
    let closed = caster_app::ipc::manifest::COMMAND_SPECS.iter().filter(|c| {
        c.name.starts_with("adopt_") || c.name.starts_with("checks_") || c.name.starts_with("session_start")
    });
    for command in closed {
        for arg in command.args {
            assert!(
                matches!(
                    arg.ty,
                    ArgType::Str(Input::ProjectId | Input::CheckId) | ArgType::App("AdoptStepKind" | "OwnerLanguage")
                ),
                "{}: {} {:?}",
                command.name,
                arg.name,
                arg.ty
            );
        }
    }
}

#[test]
fn adopt_pick_matches_a_folder_inside_a_project() {
    let mut app = App::new();
    app.core.env = app.core.env.clone().with_ancestry(None);
    let folder = app.world.root().join("nested");
    std::fs::create_dir_all(&folder).unwrap();
    let folder = std::fs::canonicalize(folder).unwrap();
    let cli = Arc::new(FakeCli::default());
    app.core.set_cli(cli.clone());
    app.core
        .set_confirm(Arc::new(FakeConfirm::with_folder(Choice::Run, folder)));
    let view = adopt::adopt_pick(&app.core).unwrap();
    assert_eq!(view.folder.unwrap().project.as_deref(), Some("demo"));
    assert!(cli.calls().is_empty());
}

#[test]
fn adopt_plan_view_is_available_while_the_cli_runs() {
    struct BlockingCli {
        entered: std::sync::mpsc::Sender<()>,
        release: std::sync::Mutex<std::sync::mpsc::Receiver<()>>,
    }
    impl adopt::CasterCli for BlockingCli {
        fn run(&self, _: CliCall, _: &Path) -> Result<CliOutput, CasterError> {
            self.entered.send(()).unwrap();
            self.release.lock().unwrap().recv().unwrap();
            init("+[project]\n")
        }
    }
    let (app, _, _, _) = fixture(Choice::Run, [init("+[project]\n")]);
    let core = Arc::new(app.core);
    adopt::adopt_pick(&core).unwrap();
    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    core.set_cli(Arc::new(BlockingCli {
        entered: entered_tx,
        release: std::sync::Mutex::new(release_rx),
    }));
    let worker = {
        let core = core.clone();
        std::thread::spawn(move || adopt::adopt_plan(&core, AdoptStepKind::Init, None))
    };
    entered_rx.recv().unwrap();
    assert!(adopt::adopt_view(&core).busy.is_some());
    release_tx.send(()).unwrap();
    assert!(worker.join().unwrap().unwrap().busy.is_none());
}

#[test]
fn adopt_undo_is_blocked_after_a_failed_setup() {
    let diff = "+[project]\n";
    let (app, cli, _, _) = fixture(
        Choice::Run,
        [
            init(diff),
            init(diff),
            init_applied("20261119-abcdef", diff),
            doctor(),
            setup_plan(),
            setup_plan(),
            Ok(CliOutput::error(CasterError::new(ErrorCode::Io, "setup failed"))),
            doctor(),
            setup_plan(),
        ],
    );
    adopt::adopt_pick(&app.core).unwrap();
    adopt::adopt_apply(&app.core, AdoptStepKind::Init, None).unwrap();
    adopt::adopt_plan(&app.core, AdoptStepKind::Setup, None).unwrap();
    adopt::adopt_apply(&app.core, AdoptStepKind::Setup, None).unwrap();
    let before = cli.calls().len();
    assert_eq!(adopt::adopt_undo(&app.core).unwrap_err().code, ErrorCode::Usage);
    assert_eq!(cli.calls().len(), before);
    // A later setup plan resets the step, and Undo init stays blocked: setup has run.
    adopt::adopt_plan(&app.core, AdoptStepKind::Setup, None).unwrap();
    assert_eq!(adopt::adopt_undo(&app.core).unwrap_err().code, ErrorCode::Usage);
    assert_eq!(cli.calls().len(), before + 1);
}

#[test]
fn adopt_setup_and_close_have_views() {
    let diff = "+[project]\n";
    let (app, _, _, _) = fixture(Choice::Run, [init(diff), setup_plan()]);
    snap("view_empty", &adopt::adopt_view(&app.core), app.world.scratch());
    adopt::adopt_pick(&app.core).unwrap();
    let setup = adopt::adopt_plan(&app.core, AdoptStepKind::Setup, None).unwrap();
    assert_eq!(setup.plan.as_ref().unwrap().step, "setup");
    snap("plan_setup", &setup, app.world.scratch());
    snap("close", &adopt::adopt_close(&app.core), app.world.scratch());
}

#[test]
fn adopt_checks_are_redacted_and_sorted() {
    let world = status_demo();
    let core = act_core(&world, &owner_facts());
    let secret = format!("ghp_{}", "B".repeat(36));
    let mut pass = CheckResult::new("GIT001", "GIT", CheckStatus::Pass, "ok");
    pass.evidence = vec![secret.clone()];
    let fail = CheckResult::new("CFG001", "CFG", CheckStatus::Fail, format!("token {secret}"));
    let mut report = DoctorReport::default();
    report.checks = vec![pass, fail];
    let cli = Arc::new(FakeCli::new([output(report)]));
    core.set_cli(cli);
    let checks = caster_app::checks::checks_run(&core, "demo").unwrap();
    assert_eq!(checks.checks[0].check.id, "CFG001");
    let text = serde_json::to_string(&checks).unwrap();
    assert!(!text.contains(&secret));
    snap("checks", &checks, world.scratch());
}

#[test]
fn adopt_commands_answer_through_the_ipc() {
    let world = status_demo();
    let core = Arc::new(act_core(&world, &owner_facts()));
    let folder = world.scratch().join("ipc-adopt");
    std::fs::create_dir_all(&folder).unwrap();
    let folder = std::fs::canonicalize(folder).unwrap();
    let diff = "+[project]\n";
    let cli = Arc::new(FakeCli::new([init(diff), init(diff), setup_plan(), doctor()]));
    core.set_cli(cli.clone());
    core.set_confirm(Arc::new(FakeConfirm::with_folder(Choice::Cancel, folder)));
    let app = caster_app::builder(core, tauri::test::mock_builder())
        .build(tauri::generate_context!())
        .unwrap();
    let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .unwrap();
    let call = |cmd: &str, body: Value| {
        let request = tauri::webview::InvokeRequest {
            cmd: cmd.into(),
            callback: tauri::ipc::CallbackFn(0),
            error: tauri::ipc::CallbackFn(1),
            url: "http://tauri.localhost".parse().unwrap(),
            body: tauri::ipc::InvokeBody::Json(body),
            headers: Default::default(),
            invoke_key: tauri::test::INVOKE_KEY.to_string(),
        };
        tauri::test::get_ipc_response(&window, request).map(|b| b.deserialize::<Value>().unwrap())
    };
    assert!(call("adopt_view", serde_json::json!({})).unwrap()["folder"].is_null());
    assert_eq!(
        call("adopt_pick", serde_json::json!({})).unwrap()["steps"][1]["state"],
        "todo"
    );
    let cancelled = call("adopt_apply", serde_json::json!({"step": "init", "lang": "en"})).unwrap();
    assert_eq!(cancelled["steps"][1]["state"], "todo");
    snap("cancel", &cancelled, world.scratch());
    assert_eq!(
        call("adopt_plan", serde_json::json!({"step": "setup"})).unwrap()["plan"]["step"],
        "setup"
    );
    assert_eq!(call("adopt_undo", serde_json::json!({})).unwrap_err()["code"], "USAGE");
    assert!(call("adopt_close", serde_json::json!({})).unwrap()["folder"].is_null());
    assert!(call("checks_run", serde_json::json!({"project": "demo"})).unwrap()["checks"].is_array());
    assert!(
        !cli.calls()
            .iter()
            .any(|c| matches!(c.call, CliCall::InitApply(_) | CliCall::Rollback(_)))
    );
}

#[test]
fn checks_fix_buttons_are_a_closed_table() {
    let world = status_demo();
    let core = act_core(&world, &owner_facts());
    let fixes = [
        ("CFG001", "caster init --plan", Some("Review init…")),
        ("CFG002", "caster setup --yes", Some("Run setup…")),
        ("GIT001", "caster gate install", Some("Install the hooks…")),
        ("EXE001", "caster executor clone kimi", Some("Executors")),
        ("EXE002", "caster executor install kimi", Some("Executors")),
        ("GIT006", "caster attest-private --remote origin", Some("Attest…")),
        ("CFG003", "caster config explain gate", None),
        ("CFG004", "caster init --plan --force", None),
    ];
    let mut report = DoctorReport::default();
    report.checks = fixes
        .into_iter()
        .map(|(id, fix, _)| {
            let mut check = CheckResult::new(id, "TEST", CheckStatus::Warn, "fix available");
            check.fix = Some(fix.into());
            check
        })
        .collect();
    core.set_cli(Arc::new(FakeCli::new([output(report)])));
    let view = caster_app::checks::checks_run(&core, "demo").unwrap();
    let actual: Vec<_> = view
        .checks
        .iter()
        .map(|c| (c.check.id.as_str(), c.button.as_deref()))
        .collect();
    let expected: Vec<_> = fixes.into_iter().map(|(id, _, button)| (id, button)).collect();
    assert_eq!(actual, expected);
    assert_eq!(
        caster_app::checks::checks_fix(&core, "demo", "CFG003")
            .unwrap_err()
            .code,
        ErrorCode::Usage
    );
    assert_eq!(
        caster_app::checks::checks_fix(&core, "demo", "UNKNOWN")
            .unwrap_err()
            .code,
        ErrorCode::Usage
    );
}

#[test]
fn checks_attest_private_records_app_provenance() {
    let world = status_demo();
    let core = act_core(&world, &owner_facts());
    let confirm = Arc::new(FakeConfirm::new(Choice::Run));
    core.set_confirm(confirm.clone());
    let mut check = CheckResult::new("GIT006", "GIT", CheckStatus::Warn, "attest the private origin");
    check.fix = Some("caster attest-private --remote a-name-the-webview-cannot-use".into());
    let mut report = DoctorReport::default();
    report.checks = vec![check];
    let cli = Arc::new(FakeCli::new([output(report), doctor()]));
    core.set_cli(cli);
    caster_app::checks::checks_run(&core, "demo").unwrap();
    caster_app::checks::checks_fix(&core, "demo", "GIT006").unwrap();
    let acts = owner_acts(&world);
    assert_eq!(acts.len(), 1);
    let text = serde_json::to_string(&acts[0]).unwrap();
    assert!(text.contains("\"app\":{}"), "{text}");
    assert!(text.contains("attest_private"), "{text}");
    assert!(
        !text.contains("a-name-the-webview-cannot-use"),
        "the configured remote, never the fix text's: {text}"
    );
    let shown = confirm.shown();
    assert_eq!(shown.len(), 1);
    assert!(
        !shown[0].message.contains("a-name-the-webview-cannot-use"),
        "{}",
        shown[0].message
    );
}

#[test]
fn checks_gate_fix_uses_fixed_plan_then_apply() {
    let world = status_demo();
    let core = act_core(&world, &owner_facts());
    core.set_confirm(Arc::new(FakeConfirm::new(Choice::Run)));
    let mut check = CheckResult::new("GIT001", "GIT", CheckStatus::Warn, "install hooks");
    check.fix = Some("caster gate install".into());
    let mut report = DoctorReport::default();
    report.checks = vec![check];
    let mut gate = caster_contracts::flow::GateInstallOutput::default();
    gate.hooks = vec!["pre-commit".into()];
    gate.ok = true;
    let cli = Arc::new(FakeCli::new([
        output(report),
        output(gate.clone()),
        output(gate),
        doctor(),
    ]));
    core.set_cli(cli.clone());
    caster_app::checks::checks_run(&core, "demo").unwrap();
    caster_app::checks::checks_fix(&core, "demo", "GIT001").unwrap();
    assert_eq!(
        cli.calls().iter().map(|c| c.call.clone()).collect::<Vec<_>>(),
        [
            CliCall::Doctor,
            CliCall::GateInstallPlan,
            CliCall::GateInstall,
            CliCall::Doctor
        ]
    );
}

#[test]
fn checks_attest_dialog_redacts_the_remote() {
    let world = status_demo();
    let secret = format!("ghp_{}", "C".repeat(36));
    let url = format!("https://bob:hunter2@example.com/acme/{secret}/repo.git");
    let out = world
        .repo
        .git_command()
        .args(["config", "remote.origin.url", &url])
        .output()
        .unwrap();
    assert!(out.status.success());
    let core = act_core(&world, &owner_facts());
    let confirm = Arc::new(FakeConfirm::new(Choice::Cancel));
    core.set_confirm(confirm.clone());
    let mut check = CheckResult::new("GIT006", "GIT", CheckStatus::Warn, "attest the private origin");
    check.fix = Some("caster attest-private --remote origin".into());
    let mut report = DoctorReport::default();
    report.checks = vec![check];
    core.set_cli(Arc::new(FakeCli::new([output(report)])));
    caster_app::checks::checks_run(&core, "demo").unwrap();
    caster_app::checks::checks_fix(&core, "demo", "GIT006").unwrap();
    let shown = confirm.shown();
    assert_eq!(shown.len(), 1);
    let message = &shown[0].message;
    assert!(message.contains("example.com"), "{message}");
    assert!(!message.contains(&secret), "the full redaction: {message}");
    assert!(!message.contains("hunter2"), "the URL's credentials: {message}");
    assert!(owner_acts(&world).is_empty(), "cancelled: nothing recorded");
}
