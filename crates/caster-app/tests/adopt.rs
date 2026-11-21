//! The setup flow (D8a adoption, wave 7's one step at a time, docs/design/app.md §11.3) through `FakeCli` and
//! `FakeConfirm`: no test starts a process or opens a native dialog.

mod common;

use caster_app::adopt::{self, CliCall, CliOutput, FakeCli, TransactionId};
use caster_app::confirm::{Choice, Confirm, ConfirmRequest, FakeConfirm};
use caster_app::ipc::types::{AdoptStepKind, AdoptStepState, ModeWord, OwnerLanguage, RowState};
use caster_app::launcher;
use caster_app::state::AppCore;
use caster_contracts::adopt::{
    CheckResult, CheckStatus, DoctorReport, InitOutput, RollbackOutput, SetupOutput, TxnAction, TxnPlan, TxnResult,
    TxnStep,
};
use caster_contracts::{CasterError, ErrorCode};
use caster_testkit::worlds::{StatusDemo, status_demo};
use common::*;
use serde::Serialize;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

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

const SETUP_DIFF: &str = "--- a/user/config.toml\n+++ b/user/config.toml\n+projects = true\n";

fn setup_plan() -> Result<CliOutput, CasterError> {
    let mut out = SetupOutput::default();
    out.plan = plan(SETUP_DIFF);
    output(out)
}

fn setup_applied() -> Result<CliOutput, CasterError> {
    let mut result = TxnResult::default();
    result.id = "20261120-setup1".into();
    result.applied = vec!["config.toml".into()];
    let mut out = SetupOutput::default();
    out.plan = plan(SETUP_DIFF);
    out.result = Some(result);
    output(out)
}

fn doctor() -> Result<CliOutput, CasterError> {
    let mut out = DoctorReport::default();
    out.ok = true;
    output(out)
}

fn doctor_with(checks: Vec<CheckResult>) -> Result<CliOutput, CasterError> {
    let mut out = DoctorReport::default();
    out.checks = checks;
    output(out)
}

fn no_repo() -> Result<CliOutput, CasterError> {
    Ok(CliOutput::error(
        CasterError::new(ErrorCode::NotFound, "not inside a git repository").with_run("git init"),
    ))
}

fn calls(cli: &FakeCli) -> Vec<CliCall> {
    cli.calls().iter().map(|c| c.call.clone()).collect()
}

/// A plain start on the launcher, a folder to set up, and the fakes: the picker answers `folder`.
struct Flow {
    world: StatusDemo,
    core: AppCore,
    cli: Arc<FakeCli>,
    confirm: Arc<FakeConfirm>,
    folder: PathBuf,
}

fn flow(choice: Choice, answers: impl IntoIterator<Item = Result<CliOutput, CasterError>>) -> Flow {
    let world = status_demo();
    let core = launcher_core(&world, &owner_facts());
    let folder = world.scratch().join("adopt-me");
    std::fs::create_dir_all(&folder).unwrap();
    let folder = caster_app::paths::plain(&std::fs::canonicalize(folder).unwrap());
    let cli = Arc::new(FakeCli::new(answers));
    let confirm = Arc::new(FakeConfirm::with_folder(choice, folder.clone()));
    core.set_cli(cli.clone());
    core.set_confirm(confirm.clone());
    Flow {
        world,
        core,
        cli,
        confirm,
        folder,
    }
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
        (
            CliCall::UninstallMachinePlan,
            vec!["uninstall", "--scope", "machine", "--plan", "--json"],
        ),
        (
            CliCall::UninstallMachine,
            vec!["uninstall", "--scope", "machine", "--yes", "--json"],
        ),
    ];
    for (call, want) in cases {
        assert_eq!(call.argv(), want, "{call:?}");
    }
    for bad in ["", "../other", "txn --all", "a/b"] {
        assert!(TransactionId::new(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn adopt_open_folder_and_apply_init_use_the_fakes() {
    let diff = "--- a/caster.toml\n+++ b/caster.toml\n+[project]\n";
    let f = flow(
        Choice::Run,
        [
            init(diff),
            init(diff),
            init_applied("20261119-abcdef", diff),
            setup_plan(),
        ],
    );
    let mode = launcher::launcher_open_folder(&f.core).unwrap();
    assert_eq!(mode.mode, ModeWord::Setup);
    let picked = mode.setup.unwrap();
    assert_eq!(picked.folder.as_ref().unwrap().shown, f.folder.to_string_lossy());
    assert_eq!(
        picked.current,
        Some(AdoptStepKind::Init),
        "a git repository goes to Adopt"
    );
    assert_eq!(picked.plan.as_ref().unwrap().summary, "creates 1 file");
    assert_eq!(f.confirm.pick_count(), 1);
    assert_eq!(calls(&f.cli), [CliCall::InitPlan(OwnerLanguage::En)]);
    snap("pick", &picked, f.world.scratch());

    let applied = adopt::adopt_apply(&f.core, AdoptStepKind::Init, Some(OwnerLanguage::En)).unwrap();
    assert_eq!(applied.steps[1].state, AdoptStepState::Done);
    assert_eq!(
        applied.steps[1].result.as_ref().unwrap().txn.as_deref(),
        Some("20261119-abcdef")
    );
    assert_eq!(applied.current, Some(AdoptStepKind::Setup), "setup comes next");
    assert_eq!(applied.plan.as_ref().unwrap().step, "setup", "its plan is read");
    assert_eq!(
        calls(&f.cli),
        [
            CliCall::InitPlan(OwnerLanguage::En),
            CliCall::InitPlan(OwnerLanguage::En),
            CliCall::InitApply(OwnerLanguage::En),
            CliCall::SetupPlan,
        ]
    );
    assert!(f.cli.calls().iter().all(|c| c.cwd == f.folder));
    snap("apply", &applied, f.world.scratch());
}

#[test]
fn adopt_cancel_runs_nothing() {
    let diff = "+[project]\n";
    let f = flow(Choice::Cancel, [init(diff), init(diff)]);
    launcher::launcher_open_folder(&f.core).unwrap();
    let before = f.cli.calls().len();
    adopt::adopt_apply(&f.core, AdoptStepKind::Init, None).unwrap();
    assert_eq!(
        f.cli.calls().len(),
        before + 1,
        "only the required pre-confirm plan ran"
    );
    assert!(
        !calls(&f.cli)
            .iter()
            .any(|c| matches!(c, CliCall::InitApply(_) | CliCall::Doctor))
    );
    assert_eq!(f.confirm.shown().len(), 1);
    assert!(f.confirm.shown()[0].choices().contains(&Choice::Run));
}

/// A confirm that answers Run and, while its dialog is open, makes the CLI's version differ: the owner check after
/// the dialog must refuse.
struct FlipConfirm {
    flip: Arc<AtomicBool>,
    shown: std::sync::Mutex<usize>,
    folder: PathBuf,
}

impl Confirm for FlipConfirm {
    fn ask(&self, _req: &ConfirmRequest) -> Choice {
        *self.shown.lock().unwrap() += 1;
        self.flip.store(true, Ordering::SeqCst);
        Choice::Run
    }

    fn choose_folder(&self, _start: Option<&Path>) -> Option<PathBuf> {
        Some(self.folder.clone())
    }
}

#[test]
fn adopt_refused_without_owner_check() {
    // An agent's shell: refused before the picker, with no CLI call.
    let world = status_demo();
    let mut facts = owner_facts();
    facts.agent_markers = vec!["CASTER_AGENT_SHELL".into()];
    let core = launcher_core(&world, &facts);
    let cli = Arc::new(FakeCli::default());
    let confirm = Arc::new(FakeConfirm::new(Choice::Run));
    core.set_cli(cli.clone());
    core.set_confirm(confirm.clone());
    let e = launcher::launcher_open_folder(&core).unwrap_err();
    assert_eq!(e.code, ErrorCode::OwnerOnly);
    let e = launcher::launcher_create(&core, "acme").unwrap_err();
    assert_eq!(e.code, ErrorCode::OwnerOnly);
    assert_eq!(cli.calls().len(), 0);
    assert_eq!(confirm.pick_count(), 0, "refused before the picker");

    // The CLI's version changes once init is applied: every later step refuses before its CLI call.
    let world = status_demo();
    let mut facts = owner_facts();
    facts.cli_version = Some(caster_app::version::APP_VERSION.into());
    let core = launcher_core(&world, &facts);
    let invalid = Arc::new(AtomicBool::new(false));
    let probe = invalid.clone();
    core.set_cli_probe(Box::new(move || {
        Some(if probe.load(Ordering::SeqCst) {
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
        setup_plan(),
    ]));
    let confirm = Arc::new(FakeConfirm::with_folder(Choice::Run, folder));
    core.set_cli(cli.clone());
    core.set_confirm(confirm.clone());
    launcher::launcher_open_folder(&core).unwrap();
    adopt::adopt_apply(&core, AdoptStepKind::Init, None).unwrap();
    invalid.store(true, Ordering::SeqCst);
    let before = cli.calls().len();
    for result in [
        adopt::adopt_plan(&core, AdoptStepKind::Init, None),
        adopt::adopt_apply(&core, AdoptStepKind::Setup, None),
        adopt::adopt_undo(&core),
        adopt::setup_checks(&core),
    ] {
        assert!(result.is_err());
    }
    assert_eq!(
        adopt::adopt_plan(&core, AdoptStepKind::Setup, None).unwrap_err().code,
        ErrorCode::OwnerOnly
    );
    assert_eq!(cli.calls().len(), before);
    assert_eq!(confirm.shown().len(), 1);

    // The check after the confirm refuses: the dialog showed, nothing ran.
    let world = status_demo();
    let core = launcher_core(&world, &facts);
    let flip = Arc::new(AtomicBool::new(false));
    let probe = flip.clone();
    core.set_cli_probe(Box::new(move || {
        Some(if probe.load(Ordering::SeqCst) {
            "different".into()
        } else {
            caster_app::version::APP_VERSION.into()
        })
    }));
    let cli = Arc::new(FakeCli::new([init(diff), init(diff)]));
    let folder = world.scratch().join("second-owner-check");
    std::fs::create_dir_all(&folder).unwrap();
    let confirm = Arc::new(FlipConfirm {
        flip,
        shown: std::sync::Mutex::new(0),
        folder: std::fs::canonicalize(folder).unwrap(),
    });
    core.set_cli(cli.clone());
    core.set_confirm(confirm.clone());
    launcher::launcher_open_folder(&core).unwrap();
    let e = adopt::adopt_apply(&core, AdoptStepKind::Init, None).unwrap_err();
    assert_eq!(e.code, ErrorCode::OwnerOnly, "the check after the confirm refused");
    assert_eq!(
        *confirm.shown.lock().unwrap(),
        1,
        "refused after the dialog, not before it"
    );
    assert!(!calls(&cli).iter().any(|c| matches!(c, CliCall::InitApply(_))));
}

#[test]
fn adopt_apply_refuses_a_changed_plan() {
    let mut initial = InitOutput::default();
    initial.preset = "rust".into();
    initial.chained = vec!["husky".into()];
    initial.lfs = true;
    initial.plan = plan("+old = true\n");
    let f = flow(Choice::Run, [output(initial), init("+new = true\n")]);
    launcher::launcher_open_folder(&f.core).unwrap();
    let view = adopt::adopt_apply(&f.core, AdoptStepKind::Init, None).unwrap();
    assert_eq!(view.steps[1].state, AdoptStepState::Refused);
    assert!(view.steps[1].note.contains("folder changed"));
    let changed = view.plan.unwrap();
    assert_eq!(changed.files[0].lines.last().unwrap().text, "+new = true");
    assert_eq!(changed.preset.as_deref(), Some("rust"));
    assert_eq!(changed.chained, ["husky"]);
    assert!(changed.lfs);
    assert!(!calls(&f.cli).iter().any(|c| matches!(c, CliCall::InitApply(_))));
    assert_eq!(f.confirm.shown().len(), 0, "a changed plan never reaches the confirm");
}

#[test]
fn adopt_reports_a_failed_transaction() {
    let diff = "+[project]\n";
    let f = flow(
        Choice::Run,
        [
            init(diff),
            init(diff),
            Ok(CliOutput::error(
                CasterError::new(ErrorCode::TxnFailed, "write failed").with_run("caster init --yes"),
            )),
        ],
    );
    launcher::launcher_open_folder(&f.core).unwrap();
    let view = adopt::adopt_apply(&f.core, AdoptStepKind::Init, None).unwrap();
    let result = view.steps[1].result.as_ref().unwrap();
    assert_eq!(result.error.as_ref().unwrap().code, ErrorCode::TxnFailed);
    assert_eq!(
        result.note,
        "nothing was changed; run `caster init --yes` in a terminal"
    );
    assert_eq!(view.steps[1].state, AdoptStepState::Failed);
    assert_eq!(
        view.current,
        Some(AdoptStepKind::Init),
        "the failing step stays on screen"
    );
    assert!(!calls(&f.cli).contains(&CliCall::Doctor), "no check before setup");
}

#[test]
fn adopt_output_is_redacted() {
    let secret = format!("ghp_{}", "A".repeat(36));
    let diff = format!("--- a/caster.toml\n+++ b/caster.toml\n+token = \"{secret}\"\n");
    let f = flow(Choice::Run, [init(&diff)]);
    let mode = launcher::launcher_open_folder(&f.core).unwrap();
    let text = serde_json::to_string(&mode).unwrap();
    assert!(!text.contains(&secret));
    assert!(text.contains("[redacted:"));

    let error = CasterError::new(ErrorCode::Io, format!("could not write {secret}"))
        .with_run(&format!("caster repair --token {secret}"));
    let f = flow(Choice::Run, [Err(error)]);
    let mode = launcher::launcher_open_folder(&f.core).unwrap();
    let text = serde_json::to_string(&mode).unwrap();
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
    let f = flow(
        Choice::Run,
        [no_repo(), no_repo(), Ok(CliOutput::data(Value::Null)), init(diff)],
    );
    let mode = launcher::launcher_open_folder(&f.core).unwrap();
    let setup = mode.setup.unwrap();
    assert_eq!(
        setup.current,
        Some(AdoptStepKind::Git),
        "not a repository: the Git step"
    );
    assert!(setup.plan.is_none());
    let view = adopt::adopt_apply(&f.core, AdoptStepKind::Git, None).unwrap();
    assert_eq!(view.steps[0].state, AdoptStepState::Done);
    assert_eq!(view.current, Some(AdoptStepKind::Init), "Adopt comes next");
    assert_eq!(calls(&f.cli).iter().filter(|c| **c == CliCall::GitInit).count(), 1);
    assert!(view.plan.is_some());
    assert!(!calls(&f.cli).contains(&CliCall::Doctor), "no check before setup");

    let f = flow(Choice::Run, [init(diff), init(diff)]);
    let mode = launcher::launcher_open_folder(&f.core).unwrap();
    assert_eq!(
        mode.setup.unwrap().steps[0].state,
        AdoptStepState::Skipped,
        "already a repository"
    );
    adopt::adopt_apply(&f.core, AdoptStepKind::Git, None).unwrap();
    assert!(!calls(&f.cli).contains(&CliCall::GitInit));
}

#[test]
fn adopt_undo_only_what_the_app_applied() {
    let diff = "+[project]\n";
    let f = flow(
        Choice::Run,
        [
            init(diff),
            init(diff),
            init_applied("20261119-abcdef", diff),
            setup_plan(),
        ],
    );
    launcher::launcher_open_folder(&f.core).unwrap();
    adopt::adopt_apply(&f.core, AdoptStepKind::Init, None).unwrap();
    let mut result = TxnResult::default();
    result.id = "20261119-abcdef".into();
    result.applied = vec!["caster.toml".into()];
    result.rolled_back = true;
    let mut rollback = RollbackOutput::default();
    rollback.result = Some(result);
    f.cli.push(output(rollback));
    let view = adopt::adopt_undo(&f.core).unwrap();
    assert!(view.steps[1].result.as_ref().unwrap().rolled_back);
    assert_eq!(view.current, Some(AdoptStepKind::Init));
    assert!(matches!(f.cli.calls().last().unwrap().call, CliCall::Rollback(_)));
    assert_eq!(f.cli.calls().last().unwrap().call.argv()[1], "20261119-abcdef");
    let before = f.cli.calls().len();
    assert!(adopt::adopt_undo(&f.core).is_err());
    assert_eq!(
        f.cli.calls().len(),
        before,
        "the app has no second transaction to roll back"
    );
    snap("undo", &view, f.world.scratch());
}

#[test]
fn adopt_picker_path_stays_in_rust() {
    let f = flow(Choice::Run, [init("+[project]\n")]);
    let mode = launcher::launcher_open_folder(&f.core).unwrap();
    assert_eq!(f.confirm.pick_count(), 1);
    assert_eq!(f.cli.calls()[0].cwd, f.folder);
    assert_eq!(adopt::adopt_view(&f.core).folder, mode.setup.unwrap().folder);
    assert!(adopt::adopt_close(&f.core).folder.is_none());
    assert_eq!(f.cli.calls().len(), 1, "view and close need no path and no CLI call");
    // No argument of the launcher, setup, adoption, checks or start commands can carry a path: each is a row key, a
    // project name, a project ID, a check ID or one of the app's closed enums.
    use caster_app::ipc::manifest::{ArgType, COMMAND_SPECS, Input};
    for name in [
        "launcher_open_folder",
        "app_mode",
        "launcher_list",
        "project_close",
        "setup_open",
    ] {
        let c = COMMAND_SPECS.iter().find(|c| c.name == name).unwrap();
        assert!(c.args.is_empty(), "{name}");
    }
    let closed = COMMAND_SPECS.iter().filter(|c| {
        [
            "adopt_",
            "checks_",
            "session_start",
            "launcher_",
            "setup_",
            "project_close",
        ]
        .iter()
        .any(|p| c.name.starts_with(p))
    });
    for command in closed {
        for arg in command.args {
            assert!(!matches!(arg.name, "path" | "folder" | "cwd" | "location"));
            assert!(
                matches!(
                    arg.ty,
                    ArgType::Str(Input::ProjectId | Input::CheckId | Input::RowKey | Input::ProjectName)
                        | ArgType::App("AdoptStepKind" | "OwnerLanguage")
                ),
                "{}: {} {:?}",
                command.name,
                arg.name,
                arg.ty
            );
        }
    }
}

/// A folder inside a listed project is not that project (§11.2): it gets its own repository and setup.
#[test]
fn adopt_open_folder_inside_a_project_starts_its_own_setup() {
    let world = status_demo();
    ensure_listed(&world);
    let core = launcher_core(&world, &owner_facts());
    let folder = world.root().join("nested");
    std::fs::create_dir_all(&folder).unwrap();
    let folder = std::fs::canonicalize(folder).unwrap();
    let cli = Arc::new(FakeCli::default());
    core.set_cli(cli.clone());
    core.set_confirm(Arc::new(FakeConfirm::with_folder(Choice::Run, folder)));
    let mode = launcher::launcher_open_folder(&core).unwrap();
    assert_eq!(mode.mode, ModeWord::Setup, "never the enclosing project");
    assert!(core.slots().is_empty());
    let view = mode.setup.unwrap();
    assert_eq!(view.current, Some(AdoptStepKind::Git));
    assert!(
        view.steps[0].note.contains("inside the repository at"),
        "{:?}",
        view.steps[0]
    );
    assert!(cli.calls().is_empty(), "no plan in the enclosing repository");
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
    let f = flow(Choice::Run, [init("+[project]\n")]);
    let core = Arc::new(f.core);
    launcher::launcher_open_folder(&core).unwrap();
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
    let f = flow(
        Choice::Run,
        [
            init(diff),
            init(diff),
            init_applied("20261119-abcdef", diff),
            setup_plan(),
            setup_plan(),
            Ok(CliOutput::error(CasterError::new(ErrorCode::Io, "setup failed"))),
            setup_plan(),
        ],
    );
    launcher::launcher_open_folder(&f.core).unwrap();
    adopt::adopt_apply(&f.core, AdoptStepKind::Init, None).unwrap();
    let failed = adopt::adopt_apply(&f.core, AdoptStepKind::Setup, None).unwrap();
    assert_eq!(failed.steps[2].state, AdoptStepState::Failed);
    assert_eq!(failed.current, Some(AdoptStepKind::Setup), "Try again stays on setup");
    let before = f.cli.calls().len();
    assert_eq!(adopt::adopt_undo(&f.core).unwrap_err().code, ErrorCode::Usage);
    assert_eq!(f.cli.calls().len(), before);
    // A later setup plan (Try again) resets the step, and Undo init stays blocked: setup has run.
    adopt::adopt_plan(&f.core, AdoptStepKind::Setup, None).unwrap();
    assert_eq!(adopt::adopt_undo(&f.core).unwrap_err().code, ErrorCode::Usage);
    assert_eq!(f.cli.calls().len(), before + 1);
    assert!(!calls(&f.cli).contains(&CliCall::Doctor), "no check while setup fails");
}

#[test]
fn adopt_setup_and_close_have_views() {
    let diff = "+[project]\n";
    let f = flow(Choice::Run, [init(diff), setup_plan()]);
    snap("view_empty", &adopt::adopt_view(&f.core), f.world.scratch());
    launcher::launcher_open_folder(&f.core).unwrap();
    let setup = adopt::adopt_plan(&f.core, AdoptStepKind::Setup, None).unwrap();
    assert_eq!(setup.plan.as_ref().unwrap().step, "setup");
    snap("plan_setup", &setup, f.world.scratch());
    snap("close", &adopt::adopt_close(&f.core), f.world.scratch());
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

/// Doctor runs only on the Check step, after setup (§11.3), and "Open project" opens only a listed project whose
/// config loads.
#[test]
fn setup_flow_checks_only_after_setup() {
    // The world's repository has a caster.toml but is not listed on this machine: the flow starts at setup.
    let world = status_demo();
    let core = launcher_core(&world, &owner_facts());
    let root = caster_app::paths::plain(&std::fs::canonicalize(world.root()).unwrap());
    let cli = Arc::new(FakeCli::new([
        setup_plan(),
        setup_plan(),
        setup_applied(),
        doctor(),
        doctor(),
    ]));
    let confirm = Arc::new(FakeConfirm::with_folder(Choice::Run, root.clone()));
    core.set_cli(cli.clone());
    core.set_confirm(confirm.clone());
    let mode = launcher::launcher_open_folder(&core).unwrap();
    assert_eq!(mode.mode, ModeWord::Setup, "a folder that is not listed never opens");
    let view = mode.setup.unwrap();
    assert_eq!(
        view.current,
        Some(AdoptStepKind::Setup),
        "caster.toml is there: Set up on this machine"
    );
    assert_eq!(view.steps[1].state, AdoptStepState::Skipped);
    assert_eq!(calls(&cli), [CliCall::SetupPlan]);
    assert_eq!(
        adopt::setup_checks(&core).unwrap_err().code,
        ErrorCode::Usage,
        "no check before setup"
    );
    assert_eq!(adopt::setup_open(&core).unwrap_err().code, ErrorCode::Usage);

    let checked = adopt::adopt_apply(&core, AdoptStepKind::Setup, None).unwrap();
    assert_eq!(
        calls(&cli),
        [
            CliCall::SetupPlan,
            CliCall::SetupPlan,
            CliCall::SetupApply,
            CliCall::Doctor
        ],
        "doctor runs right after setup, once"
    );
    assert_eq!(checked.current, Some(AdoptStepKind::Checks));
    assert_eq!(checked.steps[3].state, AdoptStepState::Done);
    assert!(!checked.ready, "the fake setup listed nothing");
    assert!(cli.calls().iter().all(|c| c.cwd == root));

    // What setup writes on a real machine: the user config's entry. The checks again, then Open project.
    ensure_listed(&world);
    let again = adopt::setup_checks(&core).unwrap();
    assert!(again.ready, "listed, and its config loads");
    let opened = adopt::setup_open(&core).unwrap();
    assert_eq!(opened.mode, ModeWord::Project);
    assert_eq!(opened.project.as_deref(), Some("demo"));
    assert_eq!(core.slots().len(), 1);
    assert!(
        adopt::adopt_view(&core).folder.is_none(),
        "the flow ends when the project opens"
    );
}

/// The Check step's fix buttons work on the folder being set up, never on another project (§11.3).
#[test]
fn setup_flow_fix_buttons_target_the_folder() {
    let world = status_demo();
    // Another project is listed and would be the open one in an older app: the fixes must not go there.
    ensure_listed(&world);
    let core = launcher_core(&world, &owner_facts());
    let other = caster_testkit::FixtureRepo::new("main").config(caster_testkit::worlds::STATUS_DEMO_CONFIG);
    let folder = caster_app::paths::plain(&std::fs::canonicalize(other.root()).unwrap());
    let mut hooks = CheckResult::new("GIT001", "GIT", CheckStatus::Fail, "hooks missing");
    hooks.fix = Some("caster gate install".into());
    let mut setup_fix = CheckResult::new("CFG002", "CFG", CheckStatus::Fail, "not set up");
    setup_fix.fix = Some("caster setup --yes".into());
    let mut gate = caster_contracts::flow::GateInstallOutput::default();
    gate.hooks = vec!["pre-commit".into()];
    gate.ok = true;
    let cli = Arc::new(FakeCli::new([
        setup_plan(),
        setup_plan(),
        setup_applied(),
        doctor_with(vec![hooks.clone(), setup_fix.clone()]),
        output(gate.clone()),
        output(gate),
        doctor_with(vec![setup_fix.clone()]),
        setup_plan(),
    ]));
    let confirm = Arc::new(FakeConfirm::with_folder(Choice::Run, folder.clone()));
    core.set_cli(cli.clone());
    core.set_confirm(confirm.clone());
    launcher::launcher_open_folder(&core).unwrap();
    let checked = adopt::adopt_apply(&core, AdoptStepKind::Setup, None).unwrap();
    let shown = checked.checks.as_ref().unwrap();
    let button = |id: &str| {
        shown
            .checks
            .iter()
            .find(|c| c.check.id == id)
            .and_then(|c| c.button.clone())
    };
    assert_eq!(button("GIT001").as_deref(), Some("Install the hooks…"));
    assert_eq!(button("CFG002").as_deref(), Some("Run setup…"));
    assert_eq!(checked.steps[3].state, AdoptStepState::Failed);
    assert!(!checked.ready);

    let fixed = adopt::setup_fix(&core, "GIT001").unwrap();
    assert_eq!(fixed.current, Some(AdoptStepKind::Checks));
    assert_eq!(fixed.checks.unwrap().checks.len(), 1, "doctor ran again");
    let back = adopt::setup_fix(&core, "CFG002").unwrap();
    assert_eq!(
        back.current,
        Some(AdoptStepKind::Setup),
        "Run setup goes back to its step"
    );
    assert_eq!(back.plan.unwrap().step, "setup");
    assert_eq!(
        calls(&cli),
        [
            CliCall::SetupPlan,
            CliCall::SetupPlan,
            CliCall::SetupApply,
            CliCall::Doctor,
            CliCall::GateInstallPlan,
            CliCall::GateInstall,
            CliCall::Doctor,
            CliCall::SetupPlan,
        ]
    );
    assert!(
        cli.calls().iter().all(|c| c.cwd == folder),
        "every call in the folder: {:?}",
        cli.calls()
    );
    assert!(core.slots().is_empty(), "no project opened on the way");
}

/// "Back to projects" changes nothing: the folder stays in the list as needs setup (§11.3).
#[test]
fn setup_flow_back_keeps_needs_setup_row() {
    let f = flow(Choice::Run, [init("+[project]\n")]);
    std::fs::write(f.folder.join("notes.txt"), "mine\n").unwrap();
    let before: Vec<_> = std::fs::read_dir(&f.folder)
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    launcher::launcher_open_folder(&f.core).unwrap();
    let closed = adopt::adopt_close(&f.core);
    assert!(closed.folder.is_none());
    assert_eq!(launcher::app_mode(&f.core).mode, ModeWord::Launcher);
    let view = launcher::launcher_view(&f.core);
    let row = view
        .projects
        .iter()
        .find(|r| r.name == "adopt-me")
        .expect("the unfinished setup stays in the list");
    assert_eq!(row.state, RowState::NeedsSetup);
    assert!(!row.listed);
    let after: Vec<_> = std::fs::read_dir(&f.folder)
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(before, after, "nothing written in the folder");
    assert_eq!(calls(&f.cli), [CliCall::InitPlan(OwnerLanguage::En)]);
    // Opening the row again starts its flow where the folder is.
    f.cli.push(init("+[project]\n"));
    let again = launcher::launcher_open(&f.core, &row.key).unwrap();
    assert_eq!(again.setup.unwrap().current, Some(AdoptStepKind::Init));
}

#[test]
fn adopt_commands_answer_through_the_ipc() {
    let world = status_demo();
    ensure_listed(&world);
    let core = Arc::new(launcher_core(&world, &owner_facts()));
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
    assert_eq!(call("app_mode", serde_json::json!({})).unwrap()["mode"], "launcher");
    let list = call("launcher_list", serde_json::json!({})).unwrap();
    assert_eq!(list["projects"][0]["state"], "ready");
    let demo_key = list["projects"][0]["key"].as_str().unwrap().to_string();
    assert!(call("adopt_view", serde_json::json!({})).unwrap()["folder"].is_null());
    let opened = call("launcher_open_folder", serde_json::json!({})).unwrap();
    assert_eq!(opened["mode"], "setup");
    assert_eq!(opened["setup"]["steps"][1]["state"], "todo");
    let cancelled = call("adopt_apply", serde_json::json!({"step": "init", "lang": "en"})).unwrap();
    assert_eq!(cancelled["steps"][1]["state"], "todo");
    snap("cancel", &cancelled, world.scratch());
    assert_eq!(
        call("adopt_plan", serde_json::json!({"step": "setup"})).unwrap()["plan"]["step"],
        "setup"
    );
    assert_eq!(call("adopt_undo", serde_json::json!({})).unwrap_err()["code"], "USAGE");
    assert_eq!(
        call("setup_checks", serde_json::json!({})).unwrap_err()["code"],
        "USAGE"
    );
    assert!(call("adopt_close", serde_json::json!({})).unwrap()["folder"].is_null());
    assert_eq!(
        call("launcher_open", serde_json::json!({"key": "C:/Windows"})).unwrap_err()["code"],
        "USAGE"
    );
    let project = call("launcher_open", serde_json::json!({"key": demo_key})).unwrap();
    assert_eq!(project["mode"], "project");
    assert_eq!(project["project"], "demo");
    assert!(call("checks_run", serde_json::json!({"project": "demo"})).unwrap()["checks"].is_array());
    assert_eq!(
        call("project_close", serde_json::json!({})).unwrap()["mode"],
        "launcher"
    );
    assert!(
        !calls(&cli)
            .iter()
            .any(|c| matches!(c, CliCall::InitApply(_) | CliCall::Rollback(_)))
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
fn adoption_asks_no_executor_question() {
    let txn = TransactionId::new("20261119-abcdef").unwrap();
    let all = [
        CliCall::GitInit,
        CliCall::InitPlan(OwnerLanguage::En),
        CliCall::InitPlan(OwnerLanguage::PtBr),
        CliCall::InitApply(OwnerLanguage::En),
        CliCall::InitApply(OwnerLanguage::PtBr),
        CliCall::SetupPlan,
        CliCall::SetupApply,
        CliCall::Rollback(txn),
        CliCall::Doctor,
        CliCall::GateInstallPlan,
        CliCall::GateInstall,
        CliCall::UninstallMachinePlan,
        CliCall::UninstallMachine,
    ];
    for call in all {
        let argv = call.argv().join(" ").to_lowercase();
        assert!(!argv.contains("executor"), "{call:?}: {argv}");
    }
    // The steps the setup flow shows after picking a folder.
    let diff = "--- a/caster.toml
+++ b/caster.toml
+[project]
";
    let f = flow(Choice::Run, [init(diff), setup_plan()]);
    let picked = launcher::launcher_open_folder(&f.core).unwrap().setup.unwrap();
    assert!(!picked.steps.is_empty());
    let steps = serde_json::to_string(&picked.steps).unwrap().to_lowercase();
    assert!(!steps.contains("executor"), "{steps}");
    for call in calls(&f.cli) {
        assert!(!call.argv().join(" ").to_lowercase().contains("executor"), "{call:?}");
    }
}

#[test]
fn checks_list_no_executor_check() {
    let world = status_demo();
    let core = act_core(&world, &owner_facts());
    let fixes = [
        ("EXE001", "caster executor clone kimi"),
        ("EXE002", "caster executor install kimi"),
        ("EXE003", "caster executor smoke kimi"),
        ("EXE004", "caster init --executor kimi"),
        ("EXE005", "caster setup --executor kimi"),
    ];
    let mut report = DoctorReport::default();
    report.checks = fixes
        .into_iter()
        .map(|(id, fix)| {
            let mut check = CheckResult::new(id, "TEST", CheckStatus::Warn, "fix available");
            check.fix = Some(fix.into());
            check
        })
        .collect();
    core.set_cli(Arc::new(FakeCli::new([output(report)])));
    let view = caster_app::checks::checks_run(&core, "demo").unwrap();
    assert_eq!(view.checks.len(), fixes.len());
    for c in &view.checks {
        assert_eq!(c.button, None, "{} has a button", c.check.id);
        assert_eq!(
            caster_app::checks::checks_fix(&core, "demo", &c.check.id)
                .unwrap_err()
                .code,
            ErrorCode::Usage
        );
    }
    // The closed table's buttons name no executor either.
    let json = serde_json::to_string(&view).unwrap();
    assert!(!json.contains("Executors"), "{json}");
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
