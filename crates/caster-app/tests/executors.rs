//! D8c executors from the app, through `FakeCli`, `FakeConfirm` and a recording console: no test starts a process,
//! opens a native window or touches a real executor home (every home here is a scratch dir with fake files).

mod common;

use caster_app::adopt::{CliCall, CliOutput, ExecutorName, FakeCli};
use caster_app::confirm::{Choice, FakeConfirm};
use caster_app::console::{ConsoleCommand, RecordingConsole};
use caster_app::executors::{self, POLL_EVERY, POLL_FOR, UNSAFE};
use caster_app::ipc::types::ExecutorStepKind;
use caster_app::state::AppCore;
use caster_contracts::adopt::{
    CheckResult, CheckStatus, DoctorReport, InitOutput, SetupOutput, TxnAction, TxnPlan, TxnResult, TxnStep,
};
use caster_contracts::exec::{ExecutorClone, ExecutorInstall, SmokeResult};
use caster_contracts::{CasterError, ErrorCode};
use caster_testkit::worlds::{StatusDemo, status_demo};
use common::*;
use serde::Serialize;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

/// A credential the vendor CLI would keep in its home: nothing the app shows may ever contain it.
const SENTINEL: &str = "kimi-device-token-0f9e8d7c6b5a";

/// How far the executor got before the test starts.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Stage {
    None,
    Allowed,
    Configured,
    Cloned,
    Installed,
}

struct Fixture {
    world: StatusDemo,
    core: AppCore,
    cli: Arc<FakeCli>,
    confirm: Arc<FakeConfirm>,
    console: Arc<RecordingConsole>,
    clone: PathBuf,
    home: PathBuf,
}

fn fwd(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// The golden world with `kimi` brought to `stage`: allowed in `caster.toml`, its `[[executors]]` entry, a clone
/// (`.git`), and an install (the guard and its policy) beside a fake credential file.
fn world_at(stage: Stage) -> (StatusDemo, PathBuf, PathBuf) {
    let world = status_demo();
    let clone = world.scratch().join("exec").join("demo-kimi");
    let home = world.scratch().join("exec-home").join("kimi");
    if stage >= Stage::Allowed {
        let cfg = world.root().join("caster.toml");
        let text = std::fs::read_to_string(&cfg).unwrap();
        std::fs::write(
            &cfg,
            format!("{text}\n[executors.kimi]\nenabled = true\ntools = [\"git\"]\n"),
        )
        .unwrap();
    }
    if stage >= Stage::Configured {
        let text = std::fs::read_to_string(&world.user_file).unwrap();
        std::fs::write(
            &world.user_file,
            format!(
                "{text}\n[[executors]]\nname = 'kimi'\nkind = 'kimi'\nproject = 'demo'\nclone = '{}'\nhome = '{}'\n\
                 cli = 'kimi'\nquota = false\n",
                fwd(&clone),
                fwd(&home)
            ),
        )
        .unwrap();
    }
    if stage >= Stage::Cloned {
        std::fs::create_dir_all(clone.join(".git")).unwrap();
    }
    if stage >= Stage::Installed {
        let dir = home.join("caster");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(format!("caster-guard{}", std::env::consts::EXE_SUFFIX)),
            b"fake",
        )
        .unwrap();
        std::fs::write(dir.join("guard-policy.json"), b"{}").unwrap();
        std::fs::create_dir_all(home.join("credentials")).unwrap();
        std::fs::write(
            home.join("credentials").join("kimi-code.json"),
            format!("{{\"token\": \"{SENTINEL}\"}}"),
        )
        .unwrap();
    }
    (world, clone, home)
}

fn fixture(stage: Stage, choice: Choice, answers: impl IntoIterator<Item = Result<CliOutput, CasterError>>) -> Fixture {
    let (world, clone, home) = world_at(stage);
    let core = act_core(&world, &owner_facts());
    let cli = Arc::new(FakeCli::new(answers));
    let confirm = Arc::new(FakeConfirm::new(choice));
    let console = Arc::new(RecordingConsole::default());
    core.set_cli(cli.clone());
    core.set_confirm(confirm.clone());
    core.set_console(console.clone());
    Fixture {
        world,
        core,
        cli,
        confirm,
        console,
        clone,
        home,
    }
}

fn output<T: Serialize>(value: T) -> Result<CliOutput, CasterError> {
    Ok(CliOutput::data(serde_json::to_value(value).unwrap()))
}

fn plan(path: &str, diff: &str) -> TxnPlan {
    let mut step = TxnStep::default();
    step.path = path.into();
    step.action = TxnAction::Replace;
    step.diff = diff.into();
    let mut plan = TxnPlan::default();
    plan.steps = vec![step];
    plan
}

fn result(id: &str, path: &str) -> TxnResult {
    let mut r = TxnResult::default();
    r.id = id.into();
    r.applied = vec![path.into()];
    r
}

fn setup_plan() -> Result<CliOutput, CasterError> {
    let mut out = SetupOutput::default();
    out.plan = plan(
        "C:/u/config.toml",
        "+[[executors]]\n+name = \"kimi\"\n+clone = \"C:/work/demo-kimi\"\n",
    );
    output(out)
}

fn setup_applied() -> Result<CliOutput, CasterError> {
    let mut out = SetupOutput::default();
    out.plan = plan(
        "C:/u/config.toml",
        "+[[executors]]\n+name = \"kimi\"\n+clone = \"C:/work/demo-kimi\"\n",
    );
    out.result = Some(result("20261119-setup", "C:/u/config.toml"));
    output(out)
}

fn status(logged_in: bool) -> Result<CliOutput, CasterError> {
    let mut check = if logged_in {
        CheckResult::new("EXE002", "EXE", CheckStatus::Pass, "kimi: the CLI has been logged in")
    } else {
        CheckResult::new("EXE002", "EXE", CheckStatus::Warn, "1 of 1 executors need attention")
    };
    if !logged_in {
        check.evidence = vec!["kimi: the CLI has not been logged in with its executor home".into()];
    }
    let mut report = DoctorReport::default();
    report.checks = vec![check];
    output(report)
}

fn smoke(ok: bool) -> Result<CliOutput, CasterError> {
    let mut r = SmokeResult::default();
    r.name = "kimi".into();
    r.ok = ok;
    r.logged_in = true;
    r.guard_blocks = ok;
    if !ok {
        r.findings = vec![
            "kimi: the guard let a write outside the clone through; stop and fix the install (caster executor install kimi)"
                .into(),
        ];
    }
    Ok(CliOutput {
        data: serde_json::to_value(r).unwrap(),
        error: None,
        exit: Some(if ok { 0 } else { 10 }),
    })
}

fn doctor_ok() -> Result<CliOutput, CasterError> {
    let mut out = DoctorReport::default();
    out.ok = true;
    output(out)
}

fn calls(cli: &FakeCli) -> Vec<CliCall> {
    cli.calls().into_iter().map(|c| c.call).collect()
}

fn kimi() -> ExecutorName {
    ExecutorName::new("kimi").unwrap()
}

fn snap(name: &str, value: &impl Serialize, scratch: &Path) {
    insta::with_settings!({ prepend_module_to_snapshot => false }, {
        insta::assert_json_snapshot!(format!("executors__{name}"), redact(&json(value), scratch));
    });
}

#[test]
fn executor_steps_use_fixed_argv() {
    let n = kimi();
    let argv = |c: CliCall| c.argv();
    assert_eq!(
        argv(CliCall::AllowExecutorPlan(n.clone())),
        ["init", "--executor", "kimi", "--plan", "--json"]
    );
    assert_eq!(
        argv(CliCall::AllowExecutor(n.clone())),
        ["init", "--executor", "kimi", "--yes", "--json"]
    );
    assert_eq!(
        argv(CliCall::ConfigureExecutorPlan(n.clone())),
        ["setup", "--executor", "kimi", "--plan", "--json"]
    );
    assert_eq!(
        argv(CliCall::ConfigureExecutor(n.clone())),
        ["setup", "--executor", "kimi", "--yes", "--json"]
    );
    assert_eq!(
        argv(CliCall::ExecutorClone(n.clone())),
        ["executor", "clone", "kimi", "--json"]
    );
    assert_eq!(
        argv(CliCall::ExecutorInstallPlan(n.clone())),
        ["executor", "install", "kimi", "--plan", "--json"]
    );
    assert_eq!(
        argv(CliCall::ExecutorInstall(n.clone())),
        ["executor", "install", "kimi", "--yes", "--json"]
    );
    assert_eq!(argv(CliCall::ExecutorSmoke(n)), ["executor", "smoke", "kimi", "--json"]);
    assert_eq!(argv(CliCall::LoginStatus), ["doctor", "--check", "EXE002", "--json"]);
    // A name is a lowercase key: never a flag, a path, a shell word or a long text.
    for bad in [
        "",
        "Kimi",
        "-p",
        "--yes",
        "../kimi",
        "kimi code",
        "kimi;whoami",
        "C:/x",
        &"k".repeat(65),
    ] {
        assert_eq!(ExecutorName::new(bad).unwrap_err().code, ErrorCode::Usage, "{bad:?}");
    }
    assert_eq!(ExecutorName::new("codex-2_b").unwrap().as_str(), "codex-2_b");
}

#[test]
fn executor_name_must_be_listed() {
    let f = fixture(
        Stage::Configured,
        Choice::Run,
        [Ok(CliOutput::data(
            serde_json::to_value({
                let mut o = InitOutput::default();
                o.plan = plan("caster.toml", "+[executors.codex]\n");
                o
            })
            .unwrap(),
        ))],
    );
    for (name, step) in [
        ("nope", ExecutorStepKind::Configure),
        ("../kimi", ExecutorStepKind::Install),
        ("aider", ExecutorStepKind::Allow),
        ("codex", ExecutorStepKind::Configure),
        ("KIMI", ExecutorStepKind::Allow),
    ] {
        let e = executors::executor_plan(&f.core, "demo", name, step).unwrap_err();
        assert_eq!(e.code, ErrorCode::Usage, "{name}");
        let e = executors::executor_apply(&f.core, "demo", name, step).unwrap_err();
        assert_eq!(e.code, ErrorCode::Usage, "{name}");
    }
    for name in ["nope", "codex", ""] {
        assert_eq!(
            executors::executor_smoke(&f.core, "demo", name).unwrap_err().code,
            ErrorCode::Usage
        );
        assert_eq!(
            executors::executor_login(&f.core, "demo", name).unwrap_err().code,
            ErrorCode::Usage
        );
    }
    assert!(
        f.cli.calls().is_empty(),
        "nothing ran for a name the list does not show"
    );
    assert!(f.confirm.shown().is_empty());
    assert!(f.console.calls().is_empty());

    // A preset kind not listed yet may be allowed; its call names the preset, never the webview's text.
    let view = executors::executor_plan(&f.core, "demo", "codex", ExecutorStepKind::Allow).unwrap();
    assert_eq!(
        calls(&f.cli),
        [CliCall::AllowExecutorPlan(ExecutorName::new("codex").unwrap())]
    );
    assert_eq!(view.steps["codex"].offered.as_deref(), Some("allow"));
    assert!(view.steps["codex"].plan.is_some());
    assert_eq!(view.add, ["codex"]);
    // A project that is not a slot is refused before anything else.
    assert_eq!(
        executors::executors_list(&f.core, "other").unwrap_err().code,
        ErrorCode::Usage
    );
}

#[test]
fn executor_list_offers_each_step_in_order() {
    let words = |stage: Stage| -> (Option<String>, Vec<String>) {
        let f = fixture(stage, Choice::Cancel, []);
        let view = executors::executors_list(&f.core, "demo").unwrap();
        assert!(f.cli.calls().is_empty(), "the list is the in-process registry read");
        (view.steps.get("kimi").and_then(|s| s.offered.clone()), view.add)
    };
    assert_eq!(
        words(Stage::None),
        (None, vec!["kimi".to_string(), "codex".to_string()])
    );
    assert_eq!(
        words(Stage::Allowed),
        (Some("configure".into()), vec!["codex".to_string()])
    );
    assert_eq!(words(Stage::Configured).0.as_deref(), Some("clone"));
    assert_eq!(words(Stage::Cloned).0.as_deref(), Some("install"));
    assert_eq!(words(Stage::Installed).0.as_deref(), Some("login"));
    let f = fixture(Stage::Installed, Choice::Cancel, []);
    snap(
        "list_installed",
        &executors::executors_list(&f.core, "demo").unwrap(),
        f.world.scratch(),
    );
}

#[test]
fn executor_configure_runs_one_setup_call() {
    let f = fixture(
        Stage::Allowed,
        Choice::Run,
        [setup_plan(), setup_plan(), setup_applied()],
    );
    // No plan read yet: the apply refuses and runs nothing.
    assert_eq!(
        executors::executor_apply(&f.core, "demo", "kimi", ExecutorStepKind::Configure)
            .unwrap_err()
            .code,
        ErrorCode::Usage
    );
    let view = executors::executor_plan(&f.core, "demo", "kimi", ExecutorStepKind::Configure).unwrap();
    assert_eq!(view.steps["kimi"].plan.as_ref().unwrap().step, "configure");
    snap("plan_configure", &view, f.world.scratch());
    let view = executors::executor_apply(&f.core, "demo", "kimi", ExecutorStepKind::Configure).unwrap();
    let applies: Vec<Vec<String>> = f
        .cli
        .calls()
        .into_iter()
        .map(|c| c.call.argv())
        .filter(|a| a.contains(&"--yes".to_string()))
        .collect();
    assert_eq!(applies, [["setup", "--executor", "kimi", "--yes", "--json"]]);
    assert!(f.cli.calls().iter().all(|c| c.cwd == f.core.slot("demo").unwrap().repo));
    let shown = f.confirm.shown();
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].choices(), [Choice::Run]);
    assert!(
        shown[0].message.contains("caster setup --executor kimi --yes"),
        "{}",
        shown[0].message
    );
    let last = view.steps["kimi"].last.as_ref().unwrap();
    assert!(last.ok);
    assert!(view.steps["kimi"].plan.is_none());
}

#[test]
fn executor_cancel_and_a_changed_plan_run_nothing() {
    let f = fixture(Stage::Allowed, Choice::Cancel, [setup_plan(), setup_plan()]);
    executors::executor_plan(&f.core, "demo", "kimi", ExecutorStepKind::Configure).unwrap();
    executors::executor_apply(&f.core, "demo", "kimi", ExecutorStepKind::Configure).unwrap();
    assert_eq!(f.confirm.shown().len(), 1);
    assert!(!calls(&f.cli).iter().any(|c| matches!(c, CliCall::ConfigureExecutor(_))));

    let mut changed = SetupOutput::default();
    changed.plan = plan(
        "C:/u/config.toml",
        "+[[executors]]\n+name = \"kimi\"\n+home = \"~/.other\"\n",
    );
    let f = fixture(Stage::Allowed, Choice::Run, [setup_plan(), output(changed)]);
    executors::executor_plan(&f.core, "demo", "kimi", ExecutorStepKind::Configure).unwrap();
    let view = executors::executor_apply(&f.core, "demo", "kimi", ExecutorStepKind::Configure).unwrap();
    assert!(f.confirm.shown().is_empty(), "a changed plan never reaches the dialog");
    assert!(!calls(&f.cli).iter().any(|c| matches!(c, CliCall::ConfigureExecutor(_))));
    let steps = &view.steps["kimi"];
    assert!(
        steps
            .last
            .as_ref()
            .unwrap()
            .note
            .contains("the plan changed since you read it")
    );
    assert!(
        steps.plan.as_ref().unwrap().files[0]
            .lines
            .iter()
            .any(|l| l.text.contains("~/.other"))
    );
}

#[test]
fn executor_steps_refused_without_owner_check() {
    let (world, _, _) = world_at(Stage::Installed);
    let mut facts = owner_facts();
    facts.agent_markers = vec!["CASTER_AGENT_SHELL".into()];
    let core = act_core(&world, &facts);
    let cli = Arc::new(FakeCli::new([]));
    let confirm = Arc::new(FakeConfirm::new(Choice::Run));
    let console = Arc::new(RecordingConsole::default());
    core.set_cli(cli.clone());
    core.set_confirm(confirm.clone());
    core.set_console(console.clone());
    for step in [
        ExecutorStepKind::Allow,
        ExecutorStepKind::Clone,
        ExecutorStepKind::Install,
    ] {
        assert_eq!(
            executors::executor_apply(&core, "demo", "kimi", step).unwrap_err().code,
            ErrorCode::OwnerOnly
        );
    }
    assert_eq!(
        executors::executor_login(&core, "demo", "kimi").unwrap_err().code,
        ErrorCode::OwnerOnly
    );
    assert_eq!(
        executors::executor_smoke(&core, "demo", "kimi").unwrap_err().code,
        ErrorCode::OwnerOnly
    );
    assert!(cli.calls().is_empty());
    assert!(confirm.shown().is_empty());
    assert!(console.calls().is_empty());
    // The list is a read: it still answers.
    assert!(executors::executors_list(&core, "demo").is_ok());
}

#[test]
fn executor_clone_and_install_show_their_results() {
    let mut cloned = ExecutorClone::default();
    cloned.name = "kimi".into();
    cloned.clone = "C:/work/demo-kimi".into();
    cloned.sparse = vec!["/*".into(), "!/CLAUDE.md".into()];
    let mut install_plan = ExecutorInstall::default();
    install_plan.name = "kimi".into();
    install_plan.plan = plan("C:/h/.kimi-demo/caster/guard-policy.json", "+{}\n");
    let mut installed = install_plan.clone();
    installed.result = Some(result("20261119-install", "C:/h/.kimi-demo/caster/guard-policy.json"));
    installed.shim = vec!["git".into()];
    let f = fixture(Stage::Configured, Choice::Run, [output(cloned)]);
    let view = executors::executor_apply(&f.core, "demo", "kimi", ExecutorStepKind::Clone).unwrap();
    assert_eq!(calls(&f.cli), [CliCall::ExecutorClone(kimi())]);
    let shown = f.confirm.shown();
    assert_eq!(shown.len(), 1);
    assert!(
        shown[0].message.replace('\\', "/").contains(&fwd(&f.clone)),
        "{}",
        shown[0].message
    );
    let note = &view.steps["kimi"].last.as_ref().unwrap().note;
    assert!(
        note.contains("2 sparse pattern(s)") && note.contains("passes the leak lint"),
        "{note}"
    );
    assert_eq!(
        executors::executor_plan(&f.core, "demo", "kimi", ExecutorStepKind::Clone)
            .unwrap_err()
            .code,
        ErrorCode::Usage,
        "clone has no plan"
    );

    let f = fixture(
        Stage::Cloned,
        Choice::Run,
        [output(install_plan.clone()), output(install_plan), output(installed)],
    );
    executors::executor_plan(&f.core, "demo", "kimi", ExecutorStepKind::Install).unwrap();
    let view = executors::executor_apply(&f.core, "demo", "kimi", ExecutorStepKind::Install).unwrap();
    assert_eq!(
        calls(&f.cli),
        [
            CliCall::ExecutorInstallPlan(kimi()),
            CliCall::ExecutorInstallPlan(kimi()),
            CliCall::ExecutorInstall(kimi())
        ]
    );
    assert!(f.confirm.shown()[0].message.replace('\\', "/").contains(&fwd(&f.home)));
    let last = view.steps["kimi"].last.as_ref().unwrap();
    assert!(last.ok && last.note.contains("PATH shim: git"), "{}", last.note);
}

#[test]
fn executor_smoke_unsafe_guard_is_shown() {
    let f = fixture(Stage::Installed, Choice::Run, [smoke(false)]);
    let view = executors::executor_smoke(&f.core, "demo", "kimi").unwrap();
    assert!(f.confirm.shown().is_empty(), "the smoke is a read: no confirm");
    assert_eq!(calls(&f.cli), [CliCall::ExecutorSmoke(kimi())]);
    let steps = &view.steps["kimi"];
    let last = steps.last.as_ref().unwrap();
    assert!(!last.ok);
    assert_eq!(last.exit, Some(10));
    assert_eq!(last.note, UNSAFE);
    assert!(!steps.smoke.as_ref().unwrap().guard_blocks);
    snap("smoke_unsafe", &view, f.world.scratch());

    // Not logged in (`PROVIDER_AUTH`, exit 7): "logged in: no", and Log in stays offered.
    let f = fixture(
        Stage::Installed,
        Choice::Run,
        [Ok(CliOutput {
            error: Some(CasterError::new(
                ErrorCode::ProviderAuth,
                "executor kimi: the CLI is not logged in",
            )),
            exit: Some(7),
            ..CliOutput::default()
        })],
    );
    let view = executors::executor_smoke(&f.core, "demo", "kimi").unwrap();
    assert_eq!(view.steps["kimi"].logged_in, Some(false));
    assert_eq!(view.steps["kimi"].offered.as_deref(), Some("login"));
}

#[test]
fn executor_login_opens_the_launcher_only() {
    let f = fixture(Stage::Installed, Choice::Run, []);
    let launcher = executors::launcher(&f.core, "demo", "kimi").unwrap();
    let name = if cfg!(windows) { "launch.cmd" } else { "launch.sh" };
    assert_eq!(launcher.path(), f.home.join("caster").join(name));
    assert_eq!(
        ConsoleCommand::ExecutorLogin(launcher.clone())
            .argv(&f.core.env, None)
            .unwrap(),
        [launcher.path().to_string_lossy().into_owned()]
    );
    let view = executors::executor_login(&f.core, "demo", "kimi").unwrap();
    assert!(view.steps["kimi"].login_open);
    let opened = f.console.calls();
    assert_eq!(opened.len(), 1);
    assert_eq!(opened[0].argv, [launcher.path().to_string_lossy().into_owned()]);
    assert_eq!(opened[0].cwd, f.clone, "the console runs in the executor's clone");
    let program = Path::new(&opened[0].argv[0])
        .file_stem()
        .unwrap()
        .to_string_lossy()
        .to_lowercase();
    assert_ne!(program, "claude");
    assert!(f.cli.calls().is_empty(), "opening the console runs no CLI call");
    let shown = f.confirm.shown();
    assert_eq!(shown.len(), 1);
    assert!(shown[0].message.contains("types nothing"), "{}", shown[0].message);
    assert!(shown[0].message.contains("device code"), "{}", shown[0].message);
    // A second login while the first console is open is refused before its dialog.
    assert_eq!(
        executors::executor_login(&f.core, "demo", "kimi").unwrap_err().code,
        ErrorCode::RunActive
    );
    assert_eq!(f.confirm.shown().len(), 1);
    assert_eq!(f.console.calls().len(), 1);

    // Cancel opens nothing; an executor that is not installed is refused before its dialog.
    let f = fixture(Stage::Installed, Choice::Cancel, []);
    executors::executor_login(&f.core, "demo", "kimi").unwrap();
    assert!(f.console.calls().is_empty());
    let f = fixture(Stage::Cloned, Choice::Run, []);
    assert_eq!(
        executors::executor_login(&f.core, "demo", "kimi").unwrap_err().code,
        ErrorCode::Usage
    );
    assert!(f.confirm.shown().is_empty() && f.console.calls().is_empty());
}

/// Every text the app produced for the owner in a test, for the credential check.
fn everything_shown(f: &Fixture) -> String {
    let mut text = serde_json::to_string(&executors::executors_list(&f.core, "demo").unwrap()).unwrap();
    for e in f.console.executor_events() {
        text.push_str(&serde_json::to_string(&e).unwrap());
    }
    for c in f.confirm.shown() {
        text.push_str(&c.message);
    }
    text
}

#[test]
fn executor_login_polls_status_only() {
    let f = fixture(
        Stage::Installed,
        Choice::Run,
        [status(false), status(true), smoke(true)],
    );
    executors::executor_login(&f.core, "demo", "kimi").unwrap();
    let t0 = Instant::now();
    executors::follow_at(&f.core, t0);
    assert!(f.cli.calls().is_empty(), "nothing before the first 10 s");
    executors::follow_at(&f.core, t0 + POLL_EVERY);
    assert_eq!(calls(&f.cli), [CliCall::LoginStatus]);
    let view = executors::executors_list(&f.core, "demo").unwrap();
    assert_eq!(view.steps["kimi"].logged_in, Some(false));
    assert!(view.steps["kimi"].login_open);
    executors::follow_at(&f.core, t0 + POLL_EVERY * 2);
    // Logged in: the polling stops and the smoke runs once.
    assert_eq!(
        calls(&f.cli),
        [
            CliCall::LoginStatus,
            CliCall::LoginStatus,
            CliCall::ExecutorSmoke(kimi())
        ]
    );
    executors::follow_at(&f.core, t0 + POLL_EVERY * 3);
    assert_eq!(
        f.cli.calls().len(),
        3,
        "nothing more once the login is followed to its end"
    );
    let events = f.console.executor_events();
    let last = &events.last().unwrap().view.steps["kimi"];
    assert_eq!(last.logged_in, Some(true));
    assert!(!last.login_open);
    assert!(last.smoke.as_ref().unwrap().ok);
    assert!(events.iter().all(|e| e.project == "demo"));
    assert_eq!(
        f.console.calls().len(),
        1,
        "one console, and the app wrote nothing into it"
    );
    // bar: files read under an executor home by the app == 0. The only answers are the CLI's, and no text the app
    // shows holds the credential the fake vendor home keeps.
    assert!(!everything_shown(&f).contains(SENTINEL));

    // At most 15 minutes: then the smoke once, without another status read.
    let f = fixture(Stage::Installed, Choice::Run, [smoke(true)]);
    executors::executor_login(&f.core, "demo", "kimi").unwrap();
    executors::follow_at(&f.core, Instant::now() + POLL_FOR);
    assert_eq!(calls(&f.cli), [CliCall::ExecutorSmoke(kimi())]);
    assert!(!executors::executors_list(&f.core, "demo").unwrap().steps["kimi"].login_open);

    // The console closed: one last status read, then the smoke.
    let f = fixture(Stage::Installed, Choice::Run, [status(false), smoke(true)]);
    executors::executor_login(&f.core, "demo", "kimi").unwrap();
    f.console.exit(0, 0);
    executors::follow_at(&f.core, Instant::now());
    assert_eq!(calls(&f.cli), [CliCall::LoginStatus, CliCall::ExecutorSmoke(kimi())]);
}

#[test]
fn executor_app_reads_no_file_of_the_executor_home() {
    // bar: files read under an executor home by the app == 0. The executor code opens no file: it never calls a
    // file-reading API, and the login status and the smoke come from the CLI.
    let src = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/executors.rs")).unwrap();
    let code: String = src
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    let reads = [
        "fs::read",
        "read_to_string",
        "File::open",
        "OpenOptions",
        "read_dir",
        "read_json",
        "metadata(",
    ];
    let found: Vec<&str> = reads.iter().copied().filter(|r| code.contains(r)).collect();
    assert_eq!(found, Vec::<&str>::new(), "file reads in src/executors.rs");
}

#[test]
fn executor_fix_button_runs_the_executor_step() {
    let mut check = CheckResult::new("EXE004", "EXE", CheckStatus::Warn, "1 of 1 executors need attention");
    check.fix = Some("caster executor clone kimi".into());
    let mut report = DoctorReport::default();
    report.checks = vec![check];
    let mut cloned = ExecutorClone::default();
    cloned.clone = "C:/work/demo-kimi".into();
    let f = fixture(
        Stage::Configured,
        Choice::Run,
        [output(report.clone()), output(cloned), doctor_ok()],
    );
    let checks = caster_app::checks::checks_run(&f.core, "demo").unwrap();
    assert_eq!(checks.checks[0].button.as_deref(), Some("Executors"));
    caster_app::checks::checks_fix(&f.core, "demo", "EXE004").unwrap();
    assert_eq!(
        calls(&f.cli),
        [CliCall::Doctor, CliCall::ExecutorClone(kimi()), CliCall::Doctor]
    );
    let shown = f.confirm.shown();
    assert_eq!(shown.len(), 1, "the clone's own confirm, and no other");
    assert!(shown[0].title.contains("Clone"));
    let view = executors::executors_list(&f.core, "demo").unwrap();
    assert!(view.steps["kimi"].last.as_ref().unwrap().ok);

    // Cancel at the clone's confirm runs nothing, and the checks are not run again.
    let f = fixture(Stage::Configured, Choice::Cancel, [output(report)]);
    caster_app::checks::checks_run(&f.core, "demo").unwrap();
    caster_app::checks::checks_fix(&f.core, "demo", "EXE004").unwrap();
    assert_eq!(calls(&f.cli), [CliCall::Doctor]);

    // A fix that names an executor the project does not list runs nothing.
    let mut check = CheckResult::new("EXE001", "EXE", CheckStatus::Warn, "x");
    check.fix = Some("caster executor install ghost".into());
    let mut report = DoctorReport::default();
    report.checks = vec![check];
    let f = fixture(Stage::Cloned, Choice::Run, [output(report)]);
    caster_app::checks::checks_run(&f.core, "demo").unwrap();
    assert_eq!(
        caster_app::checks::checks_fix(&f.core, "demo", "EXE001")
            .unwrap_err()
            .code,
        ErrorCode::Usage
    );
    assert_eq!(calls(&f.cli), [CliCall::Doctor]);
    assert!(f.confirm.shown().is_empty());
}

#[test]
fn executor_commands_answer_through_the_ipc() {
    let f = fixture(Stage::Installed, Choice::Cancel, []);
    let console = f.console.clone();
    let core = Arc::new(f.core);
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
    let view = call("executors_list", serde_json::json!({"project": "demo"})).unwrap();
    assert_eq!(view["steps"]["kimi"]["offered"], "login");
    assert!(
        call(
            "executor_plan",
            serde_json::json!({"project": "demo", "name": "kimi", "step": "rm -rf"})
        )
        .is_err()
    );
    assert_eq!(
        call(
            "executor_apply",
            serde_json::json!({"project": "demo", "name": "../kimi", "step": "clone"})
        )
        .unwrap_err()["code"],
        "USAGE"
    );
    let cancelled = call("executor_login", serde_json::json!({"project": "demo", "name": "kimi"})).unwrap();
    assert_eq!(cancelled["steps"]["kimi"]["login_open"], false);
    assert!(console.calls().is_empty());
}

#[test]
fn executor_clone_and_home_must_not_contain_each_other() {
    // The app's placement check matches caster-exec's: a home inside the clone is refused before any dialog.
    let f = fixture(Stage::Installed, Choice::Run, []);
    let text = std::fs::read_to_string(&f.world.user_file).unwrap();
    let nested = f.clone.join("home");
    std::fs::write(&f.world.user_file, text.replace(&fwd(&f.home), &fwd(&nested))).unwrap();
    assert_eq!(
        executors::launcher(&f.core, "demo", "kimi").unwrap_err().code,
        ErrorCode::ConfigInvalid
    );
    assert!(f.confirm.shown().is_empty() && f.console.calls().is_empty());
}
