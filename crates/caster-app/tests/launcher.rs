//! The launcher (docs/design/app.md §11): the project list and its states, Create, Open folder, Remove from list,
//! Delete to the Recycle Bin, the plain paths, the user config flag and the single-project view. Every CLI call goes
//! through `FakeCli`, every dialog through `FakeConfirm` and every Explorer or Recycle Bin call through `FakeShell`.

mod common;

use caster_app::adopt::{CliCall, CliOutput, FakeCli};
use caster_app::confirm::{Choice, FakeConfirm};
use caster_app::ipc::types::{AdoptStepKind, AdoptStepState, ModeWord, OwnerLanguage, RowState};
use caster_app::launcher::{self, Recent, RecentEntry};
use caster_app::paths::{AppPaths, plain};
use caster_app::projects::LaunchOpts;
use caster_app::shell::FakeShell;
use caster_app::state::AppCore;
use caster_contracts::adopt::{InitOutput, TxnAction, TxnPlan, TxnResult, TxnStep, UninstallOutput};
use caster_contracts::{CasterError, ErrorCode};
use caster_testkit::worlds::{STATUS_DEMO_CONFIG, StatusDemo, status_demo};
use common::*;
use serde::Serialize;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::Arc;

fn output<T: Serialize>(value: T) -> Result<CliOutput, CasterError> {
    Ok(CliOutput::data(serde_json::to_value(value).unwrap()))
}

fn txn_plan(paths: &[&str]) -> TxnPlan {
    let mut plan = TxnPlan::default();
    plan.label = "plan".into();
    plan.steps = paths
        .iter()
        .map(|p| {
            let mut step = TxnStep::default();
            step.path = (*p).into();
            step.action = TxnAction::Create;
            step.diff = "+[project]\n".into();
            step
        })
        .collect();
    plan
}

fn init() -> Result<CliOutput, CasterError> {
    let mut out = InitOutput::default();
    out.preset = "rust".into();
    out.plan = txn_plan(&["caster.toml"]);
    output(out)
}

/// An init plan as `caster init --plan` prints it for a new Rust project (the setup screenshot's data).
fn realistic_init() -> Result<CliOutput, CasterError> {
    let step = |path: &str, action: TxnAction, diff: &str| {
        let mut s = TxnStep::default();
        s.path = path.into();
        s.action = action;
        s.diff = diff.into();
        s
    };
    let mut plan = TxnPlan::default();
    plan.label = "init".into();
    plan.steps = vec![
        step(
            "caster.toml",
            TxnAction::Create,
            "--- /dev/null|+++ b/caster.toml|@@ -0,0 +1,12 @@|+schema = 1|+|+[project]|+id = \"acme-api\"|+name = \"acme-api\"|+owner_language = \"en\"|+|+[gate]|+verify = \"cargo xtask check\"|+|+[git]|+integration_branch = \"main\"",
        ),
        step(
            "CLAUDE.md",
            TxnAction::Merge,
            "--- /dev/null|+++ b/CLAUDE.md|@@ -0,0 +1,4 @@|+<!-- >>> caster -->|+Agents follow the caster rules of this repository.|+<!-- <<< caster -->",
        ),
        step(
            ".caster/hooks/pre-commit",
            TxnAction::Create,
            "--- /dev/null|+++ b/.caster/hooks/pre-commit|@@ -0,0 +1,2 @@|+#!/bin/sh|+exec caster gate verify --hook pre-commit",
        ),
        step(
            ".gitattributes",
            TxnAction::Merge,
            "--- a/.gitattributes|+++ b/.gitattributes|@@ -0,0 +1 @@|+* text=auto eol=lf",
        ),
        step(
            "core.hooksPath",
            TxnAction::GitConfig,
            "+core.hooksPath = .caster/hooks",
        ),
    ];
    for s in &mut plan.steps {
        s.diff = s.diff.replace('|', "\n");
    }
    let mut out = InitOutput::default();
    out.preset = "rust".into();
    out.plan = plan;
    out.verify = "cargo xtask check".into();
    output(out)
}

fn no_repo() -> Result<CliOutput, CasterError> {
    Ok(CliOutput::error(
        CasterError::new(ErrorCode::NotFound, "not inside a git repository").with_run("git init"),
    ))
}

fn uninstall(steps: &[&str], applied: bool) -> Result<CliOutput, CasterError> {
    let mut out = UninstallOutput::default();
    out.scope = "machine".into();
    out.plan = txn_plan(steps);
    if applied {
        let mut r = TxnResult::default();
        r.id = "20261120-remove1".into();
        r.applied = steps.iter().map(|s| (*s).to_string()).collect();
        out.result = Some(r);
    }
    output(out)
}

fn calls(cli: &FakeCli) -> Vec<CliCall> {
    cli.calls().iter().map(|c| c.call.clone()).collect()
}

/// A launcher start over `world` with the fakes connected.
fn start(world: &StatusDemo, choice: Choice, folder: Option<&Path>) -> (AppCore, Arc<FakeCli>, Arc<FakeConfirm>) {
    let core = launcher_core(world, &owner_facts());
    let cli = Arc::new(FakeCli::default());
    let confirm = Arc::new(match folder {
        Some(f) => FakeConfirm::with_folder(choice, f.to_path_buf()),
        None => FakeConfirm::new(choice),
    });
    core.set_cli(cli.clone());
    core.set_confirm(confirm.clone());
    (core, cli, confirm)
}

fn row_key(core: &AppCore, name: &str) -> String {
    launcher::launcher_view(core)
        .projects
        .iter()
        .find(|r| r.name == name)
        .unwrap_or_else(|| panic!("a row {name}"))
        .key
        .clone()
}

fn recent(core: &AppCore, folders: &[(&Path, &str)]) {
    let at: chrono::DateTime<chrono::Utc> = "2026-11-20T00:00:00Z".parse().unwrap();
    let r = Recent {
        last_location: None,
        projects: folders
            .iter()
            .map(|(f, n)| RecentEntry {
                folder: f.to_path_buf(),
                name: (*n).into(),
                opened: Some(at),
                created: false,
            })
            .collect(),
    };
    launcher::save(&core.paths, &r).unwrap();
}

fn snap(name: &str, value: &impl Serialize, scratch: &Path) {
    insta::with_settings!({ prepend_module_to_snapshot => false }, {
        insta::assert_json_snapshot!(format!("launcher__{name}"), redact(&json(value), scratch));
    });
}

#[test]
fn launcher_lists_projects_with_state() {
    let world = status_demo();
    let s = world.scratch();
    let nothing = s.join("no-config");
    std::fs::create_dir_all(&nothing).unwrap();
    let broken = s.join("bad-config");
    std::fs::create_dir_all(&broken).unwrap();
    std::fs::write(broken.join("caster.toml"), "schema = 1\n[project\nid = \n").unwrap();
    let gone = s.join("gone");
    world.list_projects(&[("nothing", &nothing), ("broken", &broken), ("gone", &gone)]);
    let (core, cli, _) = start(&world, Choice::Run, None);
    let unfinished = s.join("unfinished");
    std::fs::create_dir_all(&unfinished).unwrap();
    recent(&core, &[(&unfinished, "unfinished")]);

    let view = launcher::launcher_view(&core);
    let by = |name: &str| view.projects.iter().find(|r| r.name == name).unwrap();
    assert_eq!(view.projects[0].name, "unfinished", "the most recent first");
    assert_eq!(by("Demo").state, RowState::Ready);
    assert!(by("Demo").listed);
    assert_eq!(by("nothing").state, RowState::NeedsSetup);
    assert!(
        by("nothing").detail.contains("no caster.toml"),
        "{}",
        by("nothing").detail
    );
    assert_eq!(by("broken").state, RowState::ConfigError);
    assert!(!by("broken").detail.is_empty(), "the config error's line");
    assert_eq!(by("gone").state, RowState::FolderMissing);
    assert_eq!(by("unfinished").state, RowState::NeedsSetup);
    assert!(!by("unfinished").listed);
    assert!(view.acts && view.note.is_empty(), "{}", view.note);
    assert!(view.error.is_none());
    assert!(core.slots().is_empty(), "the list opens no project and reads none");
    assert!(cli.calls().is_empty(), "the list starts no process");
    // Row keys digest the scratch paths, so they differ between runs.
    let mut keyless = json(&view);
    for row in keyless["projects"].as_array_mut().unwrap() {
        row["key"] = Value::String("[key]".into());
    }
    snap("list", &keyless, s);

    // A config error never opens; a missing folder neither.
    let e = launcher::launcher_open(&core, &row_key(&core, "broken")).unwrap_err();
    assert_eq!(e.code, ErrorCode::ConfigInvalid);
    let e = launcher::launcher_open(&core, &row_key(&core, "gone")).unwrap_err();
    assert_eq!(e.code, ErrorCode::NotFound);
    assert!(core.slots().is_empty());
    assert_eq!(launcher::app_mode(&core).mode, ModeWord::Launcher);

    // A launch that names the broken project opens the launcher, with the reason once.
    let launch = LaunchOpts {
        project_id: Some("broken".into()),
        data_dir: Some(s.join("app-data")),
        ..LaunchOpts::default()
    };
    let named = AppCore::new(
        launch,
        world.env_facts().with_ancestry(None),
        AppPaths::at(s.join("app-data")),
        &owner_facts(),
    )
    .unwrap();
    assert!(named.slots().is_empty());
    let mode = launcher::app_mode(&named);
    assert_eq!(mode.mode, ModeWord::Launcher);
    assert!(mode.note.contains("caster.toml does not load"), "{}", mode.note);
    assert!(launcher::app_mode(&named).note.is_empty(), "shown once");

    // A launch that names a folder that needs setup starts its setup flow on the window's first call.
    let launch = LaunchOpts {
        project_dir: Some(nothing.clone()),
        data_dir: Some(s.join("app-data")),
        ..LaunchOpts::default()
    };
    let named = AppCore::new(
        launch,
        world.env_facts().with_ancestry(None),
        AppPaths::at(s.join("app-data")),
        &owner_facts(),
    )
    .unwrap();
    let cli = Arc::new(FakeCli::new([init()]));
    named.set_cli(cli.clone());
    assert!(cli.calls().is_empty(), "nothing runs at start");
    let mode = launcher::app_mode(&named);
    assert_eq!(mode.mode, ModeWord::Setup);
    assert_eq!(mode.setup.unwrap().current, Some(AdoptStepKind::Init));
    assert_eq!(calls(&cli), [CliCall::InitPlan(OwnerLanguage::En, None)]);
}

#[test]
fn launcher_empty_start_offers_create_and_open() {
    let world = status_demo();
    let (core, cli, _) = start(&world, Choice::Run, None);
    let view = launcher::launcher_view(&core);
    assert!(view.projects.is_empty());
    assert!(view.acts, "Create and Open are offered");
    assert!(view.note.is_empty() && view.error.is_none());
    assert_eq!(launcher::app_mode(&core).mode, ModeWord::Launcher);
    assert!(cli.calls().is_empty());

    // Owner acts off: one line says why, and Create and Open are not offered.
    let mut facts = owner_facts();
    facts.agent_markers = vec!["CLAUDECODE".into()];
    let core = launcher_core(&world, &facts);
    core.set_cli(Arc::new(FakeCli::default()));
    let view = launcher::launcher_view(&core);
    assert!(!view.acts);
    assert!(view.note.starts_with("Owner acts are off"), "{}", view.note);
    // No CLI at all.
    let core = launcher_core(&world, &owner_facts());
    let view = launcher::launcher_view(&core);
    assert!(!view.acts);
    assert!(view.note.contains("No caster CLI"), "{}", view.note);
}

#[test]
fn launcher_refused_without_owner_check() {
    let world = status_demo();
    world.list_projects(&[]);
    let mut facts = owner_facts();
    facts.agent_markers = vec!["CASTER_AGENT_SHELL".into()];
    let core = launcher_core(&world, &facts);
    let cli = Arc::new(FakeCli::default());
    let confirm = Arc::new(FakeConfirm::with_folder(Choice::Run, world.scratch().to_path_buf()));
    let shell = Arc::new(FakeShell::default());
    core.set_cli(cli.clone());
    core.set_confirm(confirm.clone());
    core.set_shell(shell.clone());
    let key = row_key(&core, "Demo");
    for e in [
        launcher::launcher_open_folder(&core).unwrap_err(),
        launcher::launcher_create(&core, "acme").unwrap_err(),
        launcher::launcher_remove(&core, &key).unwrap_err(),
        launcher::launcher_delete(&core, &key).unwrap_err(),
    ] {
        assert_eq!(e.code, ErrorCode::OwnerOnly, "{e:?}");
    }
    assert!(cli.calls().is_empty());
    assert_eq!(confirm.pick_count(), 0);
    assert!(confirm.shown().is_empty());
    assert!(shell.recycled().is_empty());
}

#[test]
fn launcher_create_validates_name() {
    let world = status_demo();
    let location = world.scratch().join("projects-here");
    std::fs::create_dir_all(&location).unwrap();
    let (core, cli, confirm) = start(&world, Choice::Run, Some(&location));
    let long = "x".repeat(65);
    for bad in [
        "",
        ".",
        "..",
        "a/b",
        "a\\b",
        "C:",
        "../up",
        "con",
        "NUL.txt",
        "com1",
        "lpt9.md",
        "name.",
        "with space",
        "trailing ",
        "é",
        long.as_str(),
    ] {
        let e = launcher::launcher_create(&core, bad).unwrap_err();
        assert_eq!(e.code, ErrorCode::Usage, "{bad:?}");
        assert!(e.message.chars().count() < 160, "{}", e.message);
    }
    assert_eq!(confirm.pick_count(), 0, "a bad name never reaches the picker");
    std::fs::create_dir_all(location.join("taken")).unwrap();
    let e = launcher::launcher_create(&core, "taken").unwrap_err();
    assert_eq!(e.code, ErrorCode::Usage);
    assert!(e.message.contains("exists already"), "{}", e.message);
    assert!(confirm.shown().is_empty(), "an existing folder is never confirmed");
    assert!(cli.calls().is_empty());
}

#[test]
fn launcher_create_runs_git_init_after_confirm() {
    let world = status_demo();
    let location = plain(&std::fs::canonicalize(world.scratch()).unwrap()).join("projects-here");
    std::fs::create_dir_all(&location).unwrap();

    // Cancel: no folder, no process.
    let (core, cli, confirm) = start(&world, Choice::Cancel, Some(&location));
    let mode = launcher::launcher_create(&core, "acme-api").unwrap();
    assert_eq!(mode.mode, ModeWord::Launcher);
    assert!(!location.join("acme-api").exists());
    assert!(cli.calls().is_empty());
    assert_eq!(confirm.shown().len(), 1);

    let (core, cli, confirm) = start(&world, Choice::Run, Some(&location));
    cli.push(Ok(CliOutput::data(Value::Null)));
    cli.push(realistic_init());
    let mode = launcher::launcher_create(&core, "acme-api").unwrap();
    let folder = location.join("acme-api");
    assert!(folder.is_dir(), "the named folder is created");
    let shown = confirm.shown();
    assert_eq!(shown.len(), 1, "one confirm");
    assert!(
        shown[0]
            .message
            .starts_with(&format!("Create acme-api in {}:", location.display())),
        "{}",
        shown[0].message
    );
    assert!(shown[0].message.contains("git init"));
    assert_eq!(
        cli.calls()
            .iter()
            .map(|c| (c.call.clone(), c.cwd.clone()))
            .collect::<Vec<_>>(),
        [
            (CliCall::GitInit, folder.clone()),
            (CliCall::InitPlan(OwnerLanguage::En, None), folder.clone())
        ],
        "git init in the new folder, then Adopt's plan"
    );
    assert_eq!(mode.mode, ModeWord::Setup);
    let setup = mode.setup.unwrap();
    assert_eq!(setup.current, Some(AdoptStepKind::Init), "the flow continues at Adopt");
    assert_eq!(setup.steps[0].state, AdoptStepState::Done);
    assert_eq!(
        setup.plan.as_ref().unwrap().summary,
        "creates 2 files, changes 2 files, sets 1 git config value"
    );
    snap("setup_adopt", &setup, world.scratch());
    assert_eq!(launcher::load(&core.paths).last_location, Some(location.clone()));
    assert_eq!(
        confirm.started_in(),
        None,
        "the first picker starts where Windows chooses"
    );

    // The next Create starts the picker at the remembered location.
    let (core2, _, confirm2) = start(&world, Choice::Cancel, Some(&location));
    launcher::launcher_create(&core2, "second").unwrap();
    assert_eq!(confirm2.started_in(), Some(location.clone()));
    drop(core);
}

#[test]
fn launcher_open_classifies_folder() {
    let world = status_demo();
    let nothing = world.scratch().join("listed-without-config");
    std::fs::create_dir_all(&nothing).unwrap();
    world.list_projects(&[("nothing", &nothing)]);
    let (core, cli, _) = start(&world, Choice::Run, None);
    let open = |folder: &Path| {
        core.set_confirm(Arc::new(FakeConfirm::with_folder(Choice::Run, folder.to_path_buf())));
        launcher::launcher_open_folder(&core).unwrap()
    };

    // A caster.toml, not listed on this machine: Set up on this machine.
    let other = caster_testkit::FixtureRepo::new("main").config(STATUS_DEMO_CONFIG);
    let mut setup = caster_contracts::adopt::SetupOutput::default();
    setup.plan = txn_plan(&["config.toml"]);
    cli.push(output(setup));
    let mode = open(other.root());
    assert_eq!(mode.mode, ModeWord::Setup);
    let setup = mode.setup.unwrap();
    assert_eq!(setup.steps[1].state, AdoptStepState::Skipped);
    assert_eq!(setup.current, Some(AdoptStepKind::Setup));
    caster_app::adopt::adopt_close(&core);

    // No caster.toml and not a repository: Git.
    let bare = world.scratch().join("bare");
    std::fs::create_dir_all(&bare).unwrap();
    cli.push(no_repo());
    let setup = open(&bare).setup.unwrap();
    assert_eq!(setup.current, Some(AdoptStepKind::Git));
    caster_app::adopt::adopt_close(&core);

    // Listed, but without a caster.toml: the flow at Git or Adopt, never "already listed".
    cli.push(init());
    let setup = open(&nothing).setup.unwrap();
    assert_eq!(setup.current, Some(AdoptStepKind::Init));
    assert!(setup.folder.as_ref().unwrap().project.is_none());
    assert!(
        setup.steps.iter().all(|s| !s.note.contains("already listed")),
        "{:?}",
        setup.steps
    );
    caster_app::adopt::adopt_close(&core);
    let before = cli.calls().len();

    // Listed and ready: it opens, with no CLI call.
    let mode = open(world.root());
    assert_eq!(mode.mode, ModeWord::Project);
    assert_eq!(mode.project.as_deref(), Some("demo"));
    assert_eq!(cli.calls().len(), before);
    assert_eq!(
        calls(&cli),
        [
            CliCall::SetupPlan,
            CliCall::InitPlan(OwnerLanguage::En, None),
            CliCall::InitPlan(OwnerLanguage::En, None)
        ],
        "no doctor before setup"
    );
}

#[test]
fn paths_never_show_verbatim_prefix() {
    let world = status_demo();
    let root = plain(&std::fs::canonicalize(world.root()).unwrap());
    // A repo written in its verbatim form in the user config.
    let text = std::fs::read_to_string(&world.user_file).unwrap();
    std::fs::write(
        &world.user_file,
        format!("{text}\n[projects.demo]\nrepo = '\\\\?\\{}'\n", root.display()),
    )
    .unwrap();
    let folder = world.scratch().join("verbatim pick");
    std::fs::create_dir_all(&folder).unwrap();
    let verbatim = PathBuf::from(format!(
        "\\\\?\\{}",
        plain(&std::fs::canonicalize(&folder).unwrap()).display()
    ));
    let (core, cli, confirm) = start(&world, Choice::Cancel, Some(&verbatim));
    cli.push(init());
    cli.push(init());
    let mut answers: Vec<Value> = vec![
        json(&launcher::launcher_view(&core)),
        json(&launcher::launcher_open_folder(&core).unwrap()),
    ];
    answers.push(json(
        &caster_app::adopt::adopt_apply(&core, AdoptStepKind::Init, None).unwrap(),
    ));
    answers.push(json(&caster_app::adopt::adopt_view(&core)));
    caster_app::adopt::adopt_close(&core);
    answers.push(json(&launcher::launcher_open(&core, &row_key(&core, "Demo")).unwrap()));
    answers.push(json(&caster_app::reads::app_info(&core)));
    answers.push(json(&caster_app::reads::projects_list(&core)));
    answers.push(caster_app::reads::dump(&core));
    let text = serde_json::to_string(&answers).unwrap();
    for prefix in ["\\\\\\\\?\\\\", "//?/", "\\\\\\\\.\\\\"] {
        assert!(!text.contains(prefix), "a verbatim prefix {prefix} in {text}");
    }
    // The dialogs name plain paths too.
    let shown = confirm.shown();
    assert!(!shown.is_empty());
    assert!(shown.iter().all(|r| !r.message.contains("\\\\?\\")), "{shown:?}");
    // The CLI runs in the plain folder.
    assert!(
        cli.calls()
            .iter()
            .all(|c| !c.cwd.to_string_lossy().starts_with("\\\\?\\"))
    );
}

#[test]
fn cli_gets_user_config_flag() {
    let file = PathBuf::from("\\\\?\\C:\\caster\\config.toml");
    for call in [
        CliCall::InitPlan(OwnerLanguage::En, None),
        CliCall::InitApply(OwnerLanguage::En, None),
        CliCall::SetupPlan,
        CliCall::SetupApply,
        CliCall::Doctor,
        CliCall::GateInstallPlan,
        CliCall::UninstallMachinePlan,
        CliCall::UninstallMachine,
    ] {
        let args = call.args(Some(&file));
        assert_eq!(&args[..args.len() - 2], call.argv().as_slice(), "{call:?}");
        assert_eq!(
            &args[args.len() - 2..],
            ["--config".to_string(), "C:\\caster\\config.toml".to_string()],
            "{call:?}: the plain file"
        );
        assert_eq!(call.args(None), call.argv(), "the default config: no flag");
    }
    assert_eq!(CliCall::GitInit.args(Some(&file)), ["init"], "git takes no caster flag");

    // The world names its user config with CASTER_CONFIG; `--user-config` wins.
    let world = status_demo();
    let core = launcher_core(&world, &owner_facts());
    assert_eq!(core.cli_config(), Some(world.user_file.clone()));
    let own = world.scratch().join("userconf").join("other.toml");
    std::fs::copy(&world.user_file, &own).unwrap();
    let launch = LaunchOpts {
        user_config: Some(own.clone()),
        data_dir: Some(world.scratch().join("app-data")),
        ..LaunchOpts::default()
    };
    let flagged = AppCore::new(
        launch,
        world.env_facts().with_ancestry(None),
        AppPaths::at(world.scratch().join("app-data")),
        &owner_facts(),
    )
    .unwrap();
    assert_eq!(flagged.cli_config(), Some(own));
    // The default user config: no flag.
    let vars = world
        .env_facts()
        .vars
        .into_iter()
        .filter(|(k, _)| k != "CASTER_CONFIG")
        .collect();
    let default = AppCore::new(
        LaunchOpts {
            data_dir: Some(world.scratch().join("app-data")),
            ..LaunchOpts::default()
        },
        caster_op::EnvFacts::from_vars(vars, false, false).with_ancestry(None),
        AppPaths::at(world.scratch().join("app-data")),
        &owner_facts(),
    )
    .unwrap();
    assert_eq!(default.cli_config(), None);
}

#[test]
fn remove_from_list_runs_uninstall_machine() {
    let world = status_demo();
    let gone = world.scratch().join("gone");
    world.list_projects(&[("gone", &gone)]);
    let user_before = std::fs::read_to_string(&world.user_file).unwrap();
    let (core, cli, confirm) = start(&world, Choice::Run, None);
    let key = row_key(&core, "Demo");

    // Cancel: the plan only.
    core.set_confirm(Arc::new(FakeConfirm::new(Choice::Cancel)));
    cli.push(uninstall(&["config.toml", "plugin caster"], false));
    launcher::launcher_remove(&core, &key).unwrap();
    assert_eq!(calls(&cli), [CliCall::UninstallMachinePlan]);

    core.set_confirm(confirm.clone());
    cli.push(uninstall(&["config.toml", "plugin caster"], false));
    cli.push(uninstall(&["config.toml", "plugin caster"], true));
    launcher::launcher_remove(&core, &key).unwrap();
    assert_eq!(
        calls(&cli),
        [
            CliCall::UninstallMachinePlan,
            CliCall::UninstallMachinePlan,
            CliCall::UninstallMachine
        ]
    );
    assert!(
        cli.calls().iter().all(|c| c.cwd == world.root()),
        "in the project's folder"
    );
    let shown = confirm.shown();
    assert_eq!(shown.len(), 1);
    assert!(
        shown[0].message.contains("caster uninstall --scope machine"),
        "{}",
        shown[0].message
    );
    assert!(shown[0].message.contains("files are untouched"));
    assert_eq!(
        std::fs::read_to_string(&world.user_file).unwrap(),
        user_before,
        "the app never edits the user config itself"
    );
    assert!(world.root().join("caster.toml").is_file());

    // A missing folder: the CLI cannot run there; its error and the terminal command, nothing else.
    let before = cli.calls().len();
    let e = launcher::launcher_remove(&core, &row_key(&core, "gone")).unwrap_err();
    assert_eq!(e.code, ErrorCode::Usage);
    assert_eq!(
        e.remediation.as_ref().and_then(|r| r.command.as_deref()),
        Some("caster uninstall --scope machine")
    );
    assert_eq!(cli.calls().len(), before);
    // Nothing setup added (a hand-written entry): the same.
    cli.push(uninstall(&[], false));
    let e = launcher::launcher_remove(&core, &key).unwrap_err();
    assert_eq!(e.code, ErrorCode::Usage);
    assert!(e.remediation.is_some());

    // An unfinished setup leaves the recent list after a confirm; no process.
    let unfinished = world.scratch().join("unfinished");
    std::fs::create_dir_all(&unfinished).unwrap();
    recent(&core, &[(&unfinished, "unfinished")]);
    let before = cli.calls().len();
    let view = launcher::launcher_remove(&core, &row_key(&core, "unfinished")).unwrap();
    assert!(view.projects.iter().all(|r| r.name != "unfinished"));
    assert!(unfinished.is_dir(), "its files stay");
    assert_eq!(cli.calls().len(), before);
}

#[test]
fn delete_moves_to_recycle_bin_after_confirm() {
    // Cancel: nothing applied, nothing recycled.
    let world = status_demo();
    world.list_projects(&[]);
    let (core, cli, _) = start(&world, Choice::Cancel, None);
    let shell = Arc::new(FakeShell::default());
    core.set_shell(shell.clone());
    cli.push(uninstall(&["config.toml"], false));
    launcher::launcher_delete(&core, &row_key(&core, "Demo")).unwrap();
    assert_eq!(calls(&cli), [CliCall::UninstallMachinePlan]);
    assert!(shell.recycled().is_empty());

    // Run, with the project open: Remove from list, the project closes, then the folder goes to the Recycle Bin.
    let core = act_core(&world, &owner_facts());
    assert_eq!(core.slots().len(), 1);
    let cli = Arc::new(FakeCli::new([
        uninstall(&["config.toml"], false),
        uninstall(&["config.toml"], true),
    ]));
    let confirm = Arc::new(FakeConfirm::new(Choice::Run));
    let shell = Arc::new(FakeShell::default());
    core.set_cli(cli.clone());
    core.set_confirm(confirm.clone());
    core.set_shell(shell.clone());
    launcher::launcher_delete(&core, &row_key(&core, "Demo")).unwrap();
    assert_eq!(calls(&cli), [CliCall::UninstallMachinePlan, CliCall::UninstallMachine]);
    assert_eq!(shell.recycled().len(), 1);
    assert!(caster_op::same_path(&shell.recycled()[0], world.root()));
    let shown = confirm.shown();
    assert_eq!(shown.len(), 1, "one confirm names the folder and the Recycle Bin");
    assert!(shown[0].message.contains("Recycle Bin"), "{}", shown[0].message);
    assert!(shown[0].message.contains("Nothing is deleted permanently"));
    assert!(core.slots().is_empty(), "the deleted project closed");

    // An unfinished setup (git init ran): no uninstall, the folder to the Recycle Bin, the row gone.
    let scrap = world.scratch().join("scrap");
    std::fs::create_dir_all(scrap.join(".git")).unwrap();
    recent(&core, &[(&scrap, "scrap")]);
    let before = cli.calls().len();
    let view = launcher::launcher_delete(&core, &row_key(&core, "scrap")).unwrap();
    assert_eq!(cli.calls().len(), before);
    assert!(caster_op::same_path(shell.recycled().last().unwrap(), &scrap));
    assert!(view.projects.iter().all(|r| r.name != "scrap"));
}

#[test]
fn delete_refuses_unsafe_folders() {
    let world = status_demo();
    let outer = world.scratch().join("outer");
    let inner = outer.join("inner");
    std::fs::create_dir_all(&inner).unwrap();
    world.list_projects(&[("inner", &inner)]);
    let (core, cli, confirm) = start(&world, Choice::Run, None);
    let shell = Arc::new(FakeShell::default());
    core.set_shell(shell.clone());
    let drive = world.root().ancestors().last().unwrap().to_path_buf();
    let home = core.env.home().expect("the world's home");
    let above_home = home.parent().unwrap().to_path_buf();
    let nested = world.root().join("nested");
    std::fs::create_dir_all(&nested).unwrap();
    let rows: Vec<(PathBuf, &str)> = vec![
        (drive, "the drive"),
        (home, "the home"),
        (above_home, "above the home"),
        (outer, "holds others"),
        (nested, "not a root"),
    ];
    let refs: Vec<(&Path, &str)> = rows.iter().map(|(p, n)| (p.as_path(), *n)).collect();
    recent(&core, &refs);
    for (_, name) in &rows {
        let e = launcher::launcher_delete(&core, &row_key(&core, name)).unwrap_err();
        assert_eq!(e.code, ErrorCode::Usage, "{name}: {e:?}");
        assert!(e.message.starts_with("Delete refused"), "{name}: {}", e.message);
    }
    assert!(confirm.shown().is_empty(), "refused before any dialog");
    assert!(shell.recycled().is_empty());
    assert!(cli.calls().is_empty());
}

#[test]
fn project_view_has_one_project() {
    let world = status_demo();
    let other = caster_testkit::FixtureRepo::new("main").config(STATUS_DEMO_CONFIG);
    world.list_projects(&[("other", other.root())]);
    let core = core_for(&world, launch_c(&world));
    let ids = |core: &AppCore| core.slots().iter().map(|s| s.id.clone()).collect::<Vec<_>>();
    assert_eq!(ids(&core), ["demo"], "only the open project has a slot");
    assert_eq!(core.projects_view().projects.len(), 1);
    assert_eq!(core.focused().as_deref(), Some("demo"));
    assert!(caster_app::tray::tooltip(&core).starts_with("caster: Demo: "));
    assert!(
        !caster_app::command_list::COMMANDS.contains(&"focus_project"),
        "no switcher"
    );

    let key = launcher::row_key(other.root());
    let mode = launcher::launcher_open(&core, &key).unwrap();
    assert_eq!(mode.project.as_deref(), Some("other"));
    assert_eq!(ids(&core), ["other"], "opening another project closes the first");
    assert_eq!(core.projects_view().projects.len(), 1);

    let mode = launcher::project_close(&core);
    assert_eq!(mode.mode, ModeWord::Launcher);
    assert!(core.slots().is_empty());
    assert_eq!(caster_app::tray::tooltip(&core), "caster: no project open");
    assert!(core.focused().is_none());
}

#[test]
fn open_folder_inside_a_repository_starts_at_git() {
    // A folder inside the demo repository: `caster init` would adopt the repository above it, so the flow asks for
    // the folder's own repository first and reads no plan.
    let world = status_demo();
    let folder = world.root().join("tools").join("game");
    std::fs::create_dir_all(&folder).unwrap();
    let (core, cli, confirm) = start(&world, Choice::Cancel, Some(&folder));
    let mode = launcher::launcher_open_folder(&core).unwrap();
    assert_eq!(mode.mode, ModeWord::Setup, "never the enclosing project");
    let view = mode.setup.unwrap();
    assert_eq!(view.current, Some(AdoptStepKind::Git));
    assert!(
        view.steps[0].note.contains("inside the repository at"),
        "{:?}",
        view.steps[0]
    );
    assert!(
        cli.calls().is_empty(),
        "no plan before the folder has its own repository"
    );
    let e = caster_app::adopt::adopt_plan(&core, AdoptStepKind::Init, None).unwrap_err();
    assert_eq!(e.code, ErrorCode::Usage);
    // Initialise git… says why, and Cancel runs nothing.
    caster_app::adopt::adopt_apply(&core, AdoptStepKind::Git, None).unwrap();
    let shown = confirm.shown();
    assert_eq!(shown.len(), 1);
    assert!(
        shown[0].message.contains("caster needs its own repository here"),
        "{}",
        shown[0].message
    );
    assert!(cli.calls().is_empty());
}

#[test]
fn second_launch_switches_from_a_project_to_a_setup_flow() {
    let world = status_demo();
    let core = act_core(&world, &owner_facts());
    assert_eq!(core.mode().mode, ModeWord::Project);
    let cli = Arc::new(FakeCli::new([no_repo()]));
    core.set_cli(cli.clone());
    core.set_confirm(Arc::new(FakeConfirm::new(Choice::Cancel)));
    let fresh = world.scratch().join("fresh");
    std::fs::create_dir_all(&fresh).unwrap();
    let argv = vec!["caster-app".to_string(), "-C".to_string(), "fresh".to_string()];
    let target = caster_app::second_launch_target(&core, &argv, world.scratch()).expect("-C names a folder");
    assert!(caster_op::same_path(&target, &fresh), "{}", target.display());
    let mode = launcher::open_path(&core, &target).unwrap();
    assert_eq!(mode.mode, ModeWord::Setup, "the window switches to the setup flow");
    assert!(core.slots().is_empty(), "the open project closed");
    assert!(core.focused().is_none());
    assert_eq!(core.mode().mode, ModeWord::Setup);
}

#[test]
fn delete_refuses_a_folder_that_is_not_a_projects_own() {
    // A folder opened as a project (Documents, say), with no .git and no caster.toml: Delete refuses it.
    let world = status_demo();
    let documents = world.scratch().join("Documents");
    std::fs::create_dir_all(documents.join("notes")).unwrap();
    let (core, cli, confirm) = start(&world, Choice::Run, Some(&documents));
    cli.push(no_repo());
    launcher::launcher_open_folder(&core).unwrap();
    caster_app::adopt::adopt_close(&core);
    let shell = Arc::new(FakeShell::default());
    core.set_shell(shell.clone());
    let before = confirm.shown().len();
    let e = launcher::launcher_delete(&core, &row_key(&core, "Documents")).unwrap_err();
    assert_eq!(e.code, ErrorCode::Usage, "{e:?}");
    assert!(e.message.contains("not a project's own folder"), "{}", e.message);
    assert_eq!(confirm.shown().len(), before, "refused before any dialog");
    assert!(shell.recycled().is_empty());
    assert!(documents.join("notes").is_dir());

    // A folder the app created through Create is the project's own, even before git init left its `.git`.
    let made = world.scratch().join("made");
    std::fs::create_dir_all(&made).unwrap();
    let (core, cli, _) = start(&world, Choice::Run, Some(&made));
    let shell = Arc::new(FakeShell::default());
    core.set_shell(shell.clone());
    cli.push(Ok(CliOutput::data(Value::Null)));
    cli.push(no_repo());
    launcher::launcher_create(&core, "game").unwrap();
    let game = made.join("game");
    assert!(game.is_dir() && !game.join(".git").exists());
    caster_app::adopt::adopt_close(&core);
    launcher::launcher_delete(&core, &row_key(&core, "game")).unwrap();
    assert_eq!(shell.recycled().len(), 1);
    assert!(caster_op::same_path(&shell.recycled()[0], &game));
}

#[test]
fn launcher_shows_a_malformed_user_config() {
    let world = status_demo();
    std::fs::write(&world.user_file, "schema = 1\n[projects.demo\nrepo = 'x'\n").unwrap();
    let core = launcher_core(&world, &owner_facts());
    assert_eq!(
        launcher::app_mode(&core).mode,
        ModeWord::Launcher,
        "the app starts on the launcher"
    );
    let view = launcher::launcher_view(&core);
    assert!(view.projects.is_empty());
    let e = view.error.expect("the user config's error is shown");
    let file = world.user_file.file_name().unwrap().to_string_lossy().into_owned();
    assert!(e.message.contains(&file), "names the file: {}", e.message);
    assert!(e.message.contains(":2:"), "names the line: {}", e.message);
}
