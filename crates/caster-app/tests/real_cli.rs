//! The launcher's whole chain on the real CLI (docs/design/app.md §11.7): Create, git init, Adopt (`caster init`),
//! Set up on this machine (`caster setup`), the checks (`caster doctor`) and Open project, through `NativeCli` and
//! `FakeConfirm`, with the CLI that `CASTER_TEST_CLI` names (`cargo build -p caster` of this tree).
//!
//! Without `CASTER_TEST_CLI` the test says so and passes; with it set to a missing file it fails. Every machine write
//! is isolated in a scratch dir: the user config is `--config <scratch>/config.toml` with `[ops] root` and the
//! Claude home in the scratch dir, the children's homes and app data dirs are the scratch dir's, git is hermetic, and
//! Claude Code is a fake `claude` script that records its arguments. Before setup is applied, every absolute path of
//! its plan must be inside the scratch dir; otherwise the chain stops at `setup --plan` and says so.

mod common;

use caster_app::adopt::{self, NativeCli};
use caster_app::confirm::{Choice, FakeConfirm};
use caster_app::ipc::types::{AdoptStepKind, ModeWord, StepState};
use caster_app::launcher;
use caster_app::paths::{AppPaths, plain};
use caster_app::projects::LaunchOpts;
use caster_app::state::AppCore;
use common::*;
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// The CLI under test: `CASTER_TEST_CLI`, taken from the workspace root when relative.
fn test_cli() -> Option<PathBuf> {
    let raw = std::env::var_os("CASTER_TEST_CLI").filter(|v| !v.is_empty())?;
    let p = PathBuf::from(&raw);
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
    let found = [p.clone(), root.join(&p)]
        .into_iter()
        .find(|c| c.is_file())
        .unwrap_or_else(|| panic!("CASTER_TEST_CLI names {}, which is not a file", p.display()));
    Some(plain(&std::fs::canonicalize(found).unwrap()))
}

/// A path with forward slashes, for TOML.
fn fwd(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// A path as compared: forward slashes, lower case, no trailing slash.
fn norm(p: &str) -> String {
    p.replace('\\', "/").trim_end_matches('/').to_lowercase()
}

fn absolute(p: &str) -> bool {
    let b = p.as_bytes();
    p.starts_with('/') || p.starts_with('\\') || (b.len() > 2 && b[1] == b':' && b[0].is_ascii_alphabetic())
}

/// The fake Claude Code: logs every call, answers `plugin list` from what `plugin install` recorded, with the
/// version in `version.txt` (the plugin version the materialised marketplace names).
fn fake_claude(dir: &Path) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    if cfg!(windows) {
        let script = dir.join("claude.cmd");
        std::fs::write(
            &script,
            r#"@echo off
setlocal
set "STATE=%~dp0plugins.json"
>>"%~dp0calls.log" echo %*
if not "%~1"=="plugin" exit /b 0
if "%~2"=="list" goto list
if "%~2"=="install" goto install
exit /b 0
:list
if exist "%STATE%" type "%STATE%"
if not exist "%STATE%" echo []
exit /b 0
:install
set /p VER=<"%~dp0version.txt"
>"%STATE%" echo [{"id":"%~3","version":"%VER%","scope":"%~5","enabled":true,"projectPath":"%CD:\=/%"}]
exit /b 0
"#
            .replace('\n', "\r\n"),
        )
        .unwrap();
        script
    } else {
        let script = dir.join("claude");
        std::fs::write(
            &script,
            r#"#!/bin/sh
d=$(dirname "$0")
echo "$*" >> "$d/calls.log"
[ "$1" = plugin ] || exit 0
case "$2" in
  list) if [ -f "$d/plugins.json" ]; then cat "$d/plugins.json"; else echo '[]'; fi ;;
  install) printf '[{"id":"%s","version":"%s","scope":"%s","enabled":true,"projectPath":"%s"}]\n' "$3" "$(cat "$d/version.txt")" "$5" "$PWD" > "$d/plugins.json" ;;
esac
exit 0
"#,
        )
        .unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        script
    }
}

/// The plugin version a setup plan materialises (`"version": "<crate>+<tree>"` in a marketplace or plugin manifest).
fn plugin_version(view: &caster_app::ipc::types::AdoptView) -> Option<String> {
    let plan = view.plan.as_ref()?;
    plan.files
        .iter()
        .filter(|f| f.path.ends_with("marketplace.json") || f.path.ends_with("plugin.json"))
        .flat_map(|f| f.lines.iter())
        .find_map(|l| {
            let (_, rest) = l.text.split_once("\"version\"")?;
            let rest = rest.trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
            Some(rest.split('"').next()?.to_string())
        })
}

fn reached(step: &str) {
    eprintln!("real_cli_create_to_open: reached {step}");
}

/// The scratch machine of a real-CLI test: its dirs, the user config, the app core on the CLI under test, and the
/// confirm whose folder picker answers `pick`.
struct Rig {
    _tmp: tempfile::TempDir,
    scratch: PathBuf,
    projects: PathBuf,
    config: PathBuf,
    git: caster_op::fakes::GitTestEnv,
    core: AppCore,
    confirm: Arc<FakeConfirm>,
}

impl Rig {
    /// Points the folder picker at `folder`; every dialog answers Run.
    fn pick(&mut self, folder: &Path) {
        self.confirm = Arc::new(FakeConfirm::with_folder(Choice::Run, folder.to_path_buf()));
        self.core.set_confirm(self.confirm.clone());
    }
}

fn rig(cli: &Path) -> Rig {
    let tmp = tempfile::Builder::new().prefix("caster-real-cli").tempdir().unwrap();
    let scratch = plain(&std::fs::canonicalize(tmp.path()).unwrap());
    let dir = |d: &str| {
        let p = scratch.join(d);
        std::fs::create_dir_all(&p).unwrap();
        p
    };
    let (home, appdata, localdata, claude_home, ops, projects, data) = (
        dir("home"),
        dir("appdata"),
        dir("localdata"),
        dir("claude-home"),
        dir("ops"),
        dir("projects"),
        dir("app-data"),
    );
    let claude = fake_claude(&scratch.join("fake"));
    let config = scratch.join("config.toml");
    std::fs::write(
        &config,
        format!(
            "schema = 1\n\n[claude]\nhome = '{}'\ncli = '{}'\n\n[ops]\nroot = '{}'\n\n[quota]\nclaude = false\n",
            fwd(&claude_home),
            fwd(&claude),
            fwd(&ops)
        ),
    )
    .unwrap();

    // The children's environment: the scratch homes and data dirs, the scratch user config, hermetic git.
    let git = caster_op::fakes::git_test_env(&home);
    let mut vars: Vec<(String, OsString)> = vec![
        ("HOME".into(), home.clone().into()),
        ("USERPROFILE".into(), home.clone().into()),
        ("APPDATA".into(), appdata.clone().into()),
        ("LOCALAPPDATA".into(), localdata.clone().into()),
        ("XDG_CONFIG_HOME".into(), appdata.clone().into()),
        ("XDG_DATA_HOME".into(), localdata.clone().into()),
        ("CASTER_CONFIG".into(), config.clone().into()),
        ("NO_COLOR".into(), "1".into()),
    ];
    vars.extend(git.vars().iter().filter(|(k, _)| k != "HOME").cloned());
    let mut facts: BTreeMap<String, String> = vars
        .iter()
        .map(|(k, v)| (k.clone(), v.to_string_lossy().into_owned()))
        .collect();
    for (k, v) in caster_testkit::system_env() {
        facts.insert(k.to_string(), v.to_string_lossy().into_owned());
    }
    let env = caster_op::EnvFacts::from_vars(facts, false, false).with_ancestry(None);
    let launch = LaunchOpts {
        data_dir: Some(data.clone()),
        ..LaunchOpts::default()
    };
    let core = AppCore::new(launch, env.clone(), AppPaths::at(data.clone()), &owner_facts()).unwrap();
    assert_eq!(core.cli_config(), Some(config.clone()));
    // The app finds the CLI beside itself, as an installed app does.
    let app_exe = cli.with_file_name(format!("caster-app{}", std::env::consts::EXE_SUFFIX));
    let native = NativeCli::new(env, Some(app_exe))
        .with_config(core.cli_config())
        .with_env(vars, caster_op::fakes::GIT_INHERITED);
    core.set_cli(Arc::new(native));
    let confirm = Arc::new(FakeConfirm::with_folder(Choice::Run, projects.clone()));
    core.set_confirm(confirm.clone());

    Rig {
        _tmp: tmp,
        scratch,
        projects,
        config,
        git,
        core,
        confirm,
    }
}

#[test]
fn real_cli_create_to_open() {
    let Some(cli) = test_cli() else {
        eprintln!("real_cli_create_to_open: CASTER_TEST_CLI is not set; the real-CLI chain did not run");
        return;
    };
    let Rig {
        _tmp,
        scratch,
        projects,
        config,
        core,
        confirm,
        ..
    } = rig(&cli);

    // Create: the folder, git init, then Adopt's plan.
    let mode = launcher::launcher_create(&core, "acme").unwrap();
    let folder = projects.join("acme");
    assert!(folder.join(".git").exists(), "git init ran in the new folder");
    let view = mode.setup.expect("the setup flow");
    assert_eq!(view.steps[0].state, StepState::Done, "{:?}", view.steps[0]);
    assert_eq!(
        view.current,
        Some(AdoptStepKind::Init),
        "init's plan: {:?}",
        view.steps[1]
    );
    reached("Create, git init and init --plan");

    // Adopt: caster init --yes, then setup's plan.
    let view = adopt::adopt_apply(&core, AdoptStepKind::Init, None).unwrap();
    assert_eq!(view.steps[1].state, StepState::Done, "{:?}", view.steps[1]);
    assert!(folder.join("caster.toml").is_file());
    assert_eq!(view.current, Some(AdoptStepKind::Setup), "{:?}", view.steps[2]);
    let plan = view.plan.clone().expect("setup's plan");
    assert_eq!(plan.step, "setup");
    reached("init --yes and setup --plan");

    // Isolation: every absolute path setup would write is inside the scratch dir.
    let root = norm(&scratch.to_string_lossy());
    let outside: Vec<&str> = plan
        .files
        .iter()
        .map(|f| f.path.as_str())
        .filter(|p| absolute(p) && !norm(p).starts_with(&root))
        .collect();
    if !outside.is_empty() {
        eprintln!(
            "real_cli_create_to_open: stopped at setup --plan: these writes are outside the scratch dir: {outside:?}"
        );
        return;
    }
    let version = plugin_version(&view).unwrap_or_default();
    std::fs::write(scratch.join("fake").join("version.txt"), &version).unwrap();

    // Set up on this machine: caster setup --yes, then the checks run once.
    let view = adopt::adopt_apply(&core, AdoptStepKind::Setup, None).unwrap();
    assert_eq!(view.steps[2].state, StepState::Done, "{:?}", view.steps[2]);
    reached("setup --yes");
    assert_eq!(view.current, Some(AdoptStepKind::Checks));
    let checks = view
        .checks
        .clone()
        .unwrap_or_else(|| panic!("the checks ran: {:?}", view.steps[3]));
    let failing: Vec<String> = checks
        .checks
        .iter()
        .filter(|c| c.check.status == caster_contracts::adopt::CheckStatus::Fail)
        .map(|c| format!("{} {}", c.check.id, c.check.message))
        .collect();
    assert!(
        failing.is_empty(),
        "failing checks (plugin version {version:?}): {failing:?}"
    );
    reached("doctor");
    assert!(view.ready, "listed in the scratch user config, and its config loads");
    let user = std::fs::read_to_string(&config).unwrap();
    assert!(user.contains("[projects.acme]"), "setup listed the project: {user}");

    // Open project.
    let mode = adopt::setup_open(&core).unwrap();
    assert_eq!(mode.mode, ModeWord::Project);
    assert_eq!(mode.project.as_deref(), Some("acme"));
    assert_eq!(core.slots().len(), 1);
    assert!(adopt::adopt_view(&core).folder.is_none());
    let row = launcher::launcher_view(&core);
    assert!(
        row.projects
            .iter()
            .any(|r| r.name == "acme" && r.state == caster_app::ipc::types::RowState::Ready)
    );
    reached("Open project");

    // Claude Code was only ever the fake, and every path it was given is inside the scratch dir.
    let log = std::fs::read_to_string(scratch.join("fake").join("calls.log")).unwrap_or_default();
    for word in log.split_whitespace().filter(|w| absolute(w)) {
        assert!(norm(word).starts_with(&root), "the fake claude was given {word}");
    }
    assert!(log.contains("plugin install"), "{log}");
    // Every dialog named plain paths and asked once per write.
    let shown = confirm.shown();
    assert_eq!(shown.len(), 3, "Create, Apply init, Run setup: {shown:?}");
    assert!(shown.iter().all(|r| !r.message.contains("\\\\?\\")));
}

/// Owner path (b): Open on a folder holding only `PROMPT.md`, outside any repository. The real CLI answers init's
/// plan with `NOT_FOUND` and the `git init` remedy, so the flow stops at Git; Initialise git… then reads Adopt's plan.
#[test]
fn real_cli_open_folder_without_git() {
    let Some(cli) = test_cli() else {
        eprintln!("real_cli_open_folder_without_git: CASTER_TEST_CLI is not set; it did not run");
        return;
    };
    let mut rig = rig(&cli);
    let folder = rig.projects.join("prompt-only");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("PROMPT.md"), "# A co-op game\n").unwrap();
    rig.pick(&folder);

    let mode = launcher::launcher_open_folder(&rig.core).unwrap();
    assert_eq!(mode.mode, ModeWord::Setup);
    let view = mode.setup.expect("the setup flow");
    assert_eq!(view.current, Some(AdoptStepKind::Git), "{:?}", view.steps);
    assert_eq!(view.steps[0].state, StepState::Todo);
    assert!(
        view.steps[0].note.contains("not a git repository"),
        "{:?}",
        view.steps[0]
    );
    assert!(!folder.join(".git").exists(), "nothing written before the confirm");

    let view = adopt::adopt_apply(&rig.core, AdoptStepKind::Git, None).unwrap();
    assert!(folder.join(".git").is_dir(), "git init ran in the folder");
    assert_eq!(view.steps[0].state, StepState::Done, "{:?}", view.steps[0]);
    assert_eq!(view.current, Some(AdoptStepKind::Init), "{:?}", view.steps[1]);
    let plan = view.plan.expect("init's plan");
    assert!(plan.files.iter().any(|f| f.path == "caster.toml"), "{:?}", plan.files);
    assert!(!folder.join("caster.toml").exists(), "a plan writes nothing");
    let shown = rig.confirm.shown();
    assert_eq!(shown.len(), 1, "one confirm, for git init: {shown:?}");
    assert!(
        shown[0].message.contains("Creates git's metadata only"),
        "{:?}",
        shown[0]
    );
}

/// A folder inside another repository gets its own (§11.2): the Git step names the enclosing repository, no plan
/// runs before git init, and init's plan is then the folder's, with nothing written in the enclosing repository.
#[test]
fn real_cli_open_folder_inside_a_repository() {
    let Some(cli) = test_cli() else {
        eprintln!("real_cli_open_folder_inside_a_repository: CASTER_TEST_CLI is not set; it did not run");
        return;
    };
    let mut rig = rig(&cli);
    let outer = rig.projects.join("monorepo");
    std::fs::create_dir_all(&outer).unwrap();
    let st = rig.git.git(&outer).args(["init", "-q"]).status().unwrap();
    assert!(st.success());
    let folder = outer.join("tools").join("game");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("PROMPT.md"), "# A co-op game\n").unwrap();
    rig.pick(&folder);

    let mode = launcher::launcher_open_folder(&rig.core).unwrap();
    let view = mode.setup.expect("the setup flow");
    assert_eq!(view.current, Some(AdoptStepKind::Git), "{:?}", view.steps);
    let note = &view.steps[0].note;
    assert!(
        note.contains("inside the repository at") && note.contains(&*outer.to_string_lossy()),
        "{note}"
    );
    let refused = adopt::adopt_plan(&rig.core, AdoptStepKind::Init, None).unwrap_err();
    assert_eq!(refused.code, caster_contracts::ErrorCode::Usage, "{refused:?}");

    let view = adopt::adopt_apply(&rig.core, AdoptStepKind::Git, None).unwrap();
    let shown = rig.confirm.shown();
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert!(shown[0].message.contains("inside the repository at"), "{:?}", shown[0]);
    assert!(folder.join(".git").is_dir(), "the folder has its own repository");
    assert_eq!(view.current, Some(AdoptStepKind::Init), "{:?}", view.steps[1]);
    let plan = view.plan.expect("init's plan, in the folder");
    assert!(plan.files.iter().any(|f| f.path == "caster.toml"), "{:?}", plan.files);
    assert!(
        plan.files.iter().all(|f| !f.path.starts_with("tools/")),
        "paths are the folder's own, not the enclosing repository's: {:?}",
        plan.files
    );
    assert!(!outer.join("caster.toml").exists() && !folder.join("caster.toml").exists());
}
