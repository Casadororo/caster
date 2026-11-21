//! The launcher's whole chain on the real CLI (docs/design/app.md §11.7, docs/design/engine.md §10): Create, git init,
//! Adopt (`caster init`, with the owner's gate command), Set up on this machine (`caster setup`), the checks
//! (`caster doctor`), Commit (`caster adopt commit`), Private origin (`git remote add`, then Attest…) and Open
//! project, through `NativeCli` and `FakeConfirm`, with the CLI that `CASTER_TEST_CLI` names (`cargo build -p caster`
//! of this tree).
//!
//! Without `CASTER_TEST_CLI` the test says so and passes; with it set to a missing file it fails. Every machine write
//! is isolated in a scratch dir: the user config is `--config <scratch>/config.toml` with `[ops] root` and the
//! Claude home in the scratch dir, the children's homes and app data dirs are the scratch dir's, git is hermetic, and
//! Claude Code is a fake `claude` script that records its arguments. Before setup is applied, every absolute path of
//! its plan must be inside the scratch dir; otherwise the chain stops at `setup --plan` and says so.

mod common;

use caster_app::adopt::{self, NativeCli};
use caster_app::confirm::{Choice, FakeConfirm};
use caster_app::ipc::types::{AdoptStepKind, AdoptStepState, ModeWord};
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

/// The owner's gate command of the walks: it passes in a fresh project.
const GATE: &str = "test -f caster.toml";

/// The private origin the create walk adds (`.invalid` never resolves: nothing is pushed).
const ORIGIN: &str = "https://example.invalid/acme/acme.git";

/// Every ledger line under the scratch ops root that names `word`.
fn ledger_lines(ops: &Path, word: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut dirs = vec![ops.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                dirs.push(p);
            } else if p.extension().is_some_and(|x| x == "jsonl") {
                let text = std::fs::read_to_string(&p).unwrap_or_default();
                found.extend(text.lines().filter(|l| l.contains(word)).map(str::to_string));
            }
        }
    }
    found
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
    /// The whole environment of a process the test starts itself: the runner's system variables, the scratch
    /// machine's and the extra ones.
    child_env: Vec<(String, OsString)>,
}

impl Rig {
    /// Points the folder picker at `folder`; every dialog answers Run.
    fn pick(&mut self, folder: &Path) {
        self.confirm = Arc::new(FakeConfirm::with_folder(Choice::Run, folder.to_path_buf()));
        self.core.set_confirm(self.confirm.clone());
    }
}

fn rig(cli: &Path) -> Rig {
    rig_with(cli, |_| Vec::new())
}

/// [`rig`] with `extra` variables (of the scratch dir) for the app, its CLI children and the test's own children;
/// they win over the runner's (`PATH`).
fn rig_with(cli: &Path, extra: impl FnOnce(&Path) -> Vec<(String, OsString)>) -> Rig {
    let tmp = tempfile::Builder::new().prefix("caster-real-cli").tempdir().unwrap();
    let scratch = plain(&std::fs::canonicalize(tmp.path()).unwrap());
    let extra = extra(&scratch);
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
    let mut child_env: BTreeMap<String, OsString> = caster_testkit::system_env()
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
    child_env.extend(vars.iter().cloned());
    for (k, v) in &extra {
        facts.insert(k.clone(), v.to_string_lossy().into_owned());
        child_env.insert(k.clone(), v.clone());
    }
    vars.extend(extra);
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
        child_env: child_env.into_iter().collect(),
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
        child_env,
        ..
    } = rig(&cli);

    // Create: the folder, git init, then Adopt's plan, which shows the bootstrap gate command.
    let mode = launcher::launcher_create(&core, "acme").unwrap();
    let folder = projects.join("acme");
    assert!(folder.join(".git").exists(), "git init ran in the new folder");
    let view = mode.setup.expect("the setup flow");
    assert_eq!(view.steps[0].state, AdoptStepState::Done, "{:?}", view.steps[0]);
    assert_eq!(
        view.current,
        Some(AdoptStepKind::Init),
        "init's plan: {:?}",
        view.steps[1]
    );
    let plan = view.plan.clone().expect("init's plan");
    assert!(plan.bootstrap, "the generic preset has no gate command: {plan:?}");
    assert_eq!(plan.verify.as_deref(), Some(caster_adopt::BOOTSTRAP_VERIFY));
    reached("Create, git init and init --plan with the bootstrap gate command");

    // The owner edits the gate command: init's plan is read again with it.
    let view = adopt::adopt_plan_with(&core, AdoptStepKind::Init, None, Some(GATE)).unwrap();
    let plan = view.plan.clone().expect("init's plan, read again");
    assert_eq!((plan.verify.as_deref(), plan.bootstrap), (Some(GATE), false));
    assert!(
        plan.files
            .iter()
            .any(|f| f.path.ends_with("caster.toml") && f.lines.iter().any(|l| l.text.contains(GATE))),
        "the plan's caster.toml carries the gate command: {plan:?}"
    );
    reached("init --plan --verify with the owner's gate command");

    // Adopt: caster init --yes --verify=..., then setup's plan.
    let view = adopt::adopt_apply(&core, AdoptStepKind::Init, None).unwrap();
    assert_eq!(view.steps[1].state, AdoptStepState::Done, "{:?}", view.steps[1]);
    let toml = std::fs::read_to_string(folder.join("caster.toml")).unwrap();
    assert!(
        toml.contains(&format!("verify = \"{GATE}\"")),
        "Apply… wrote the gate command: {toml}"
    );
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
    assert_eq!(view.steps[2].state, AdoptStepState::Done, "{:?}", view.steps[2]);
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
    assert!(view.listed, "listed in the scratch user config, and its config loads");
    assert!(!view.ready, "Open project waits for the adoption's commit");
    let user = std::fs::read_to_string(&config).unwrap();
    assert!(user.contains("[projects.acme]"), "setup listed the project: {user}");
    let e = adopt::setup_open(&core).unwrap_err();
    assert!(e.message.contains("commit the adoption first"), "{}", e.message);

    // Commit…: the plan names init's files and the subject; Commit makes one commit on the integration branch, through
    // the gate, which logs a pass for its tree.
    let view = adopt::adopt_plan(&core, AdoptStepKind::Commit, None).unwrap();
    assert_eq!(view.current, Some(AdoptStepKind::Commit), "{:?}", view.steps[4]);
    let shown = view.commit.clone().expect("the commit's plan");
    assert_eq!(shown.subject, "Adopt caster (generic preset)");
    assert!(shown.paths.iter().any(|p| p == "caster.toml"), "{shown:?}");
    assert!(shown.sha.is_none());
    let view = adopt::adopt_apply(&core, AdoptStepKind::Commit, None).unwrap();
    assert_eq!(view.steps[4].state, AdoptStepState::Done, "{:?}", view.steps[4]);
    assert!(view.ready, "committed: Open project is open");
    assert_eq!(view.current, Some(AdoptStepKind::Origin));
    let made = view.commit.clone().expect("the commit");
    assert_eq!(
        git_in(&child_env, &folder, &["rev-list", "--count", "HEAD"]),
        "1",
        "one commit"
    );
    assert_eq!(
        git_in(&child_env, &folder, &["rev-parse", "--abbrev-ref", "HEAD"]),
        made.branch,
        "on the integration branch"
    );
    let head = git_in(&child_env, &folder, &["rev-parse", "HEAD"]);
    assert!(head.starts_with(made.sha.as_deref().unwrap()), "{head} {made:?}");
    assert_eq!(
        git_in(&child_env, &folder, &["log", "-1", "--format=%s"]),
        "Adopt caster (generic preset)"
    );
    let tree = git_in(&child_env, &folder, &["rev-parse", "HEAD^{tree}"]);
    let common = git_in(
        &child_env,
        &folder,
        &["rev-parse", "--path-format=absolute", "--git-common-dir"],
    );
    let log = std::fs::read_to_string(Path::new(&common).join("caster").join("gate.log")).unwrap_or_default();
    assert!(
        log.lines().any(|l| l.starts_with(&format!("pass {tree} "))),
        "gate.log has a pass for the commit's tree {tree}: {log}"
    );
    reached("adopt commit, through the gate");

    // Private origin: git remote add, then Attest… records attest-private for its URL.
    let view = adopt::adopt_apply_with(&core, AdoptStepKind::Origin, None, None, Some(ORIGIN)).unwrap();
    assert_eq!(view.steps[5].state, AdoptStepState::Done, "{:?}", view.steps[5]);
    assert_eq!(git_in(&child_env, &folder, &["remote", "get-url", "origin"]), ORIGIN);
    let attested = ledger_lines(&scratch.join("ops"), "attest_private");
    assert!(
        attested.iter().any(|l| l.contains(ORIGIN)),
        "attest-private names the origin: {attested:?}"
    );
    reached("Private origin and Attest…");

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
    assert_eq!(
        shown.len(),
        6,
        "Create, Apply init, Run setup, Commit, Add origin, Attest: {shown:?}"
    );
    assert!(
        shown[1].message.contains(GATE),
        "Apply… shows the gate command: {:?}",
        shown[1]
    );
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
    assert_eq!(view.steps[0].state, AdoptStepState::Todo);
    assert!(
        view.steps[0].note.contains("not a git repository"),
        "{:?}",
        view.steps[0]
    );
    assert!(!folder.join(".git").exists(), "nothing written before the confirm");

    let view = adopt::adopt_apply(&rig.core, AdoptStepKind::Git, None).unwrap();
    assert!(folder.join(".git").is_dir(), "git init ran in the folder");
    assert_eq!(view.steps[0].state, AdoptStepState::Done, "{:?}", view.steps[0]);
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

// ---------------------------------------------------------------------------------------------------------------
// The engine's screens on the real CLI (brief E4).

/// The slice the engine builds.
const SLICE: &str = "G1-S1";

/// What the walk says as it goes, for the report.
fn walk(step: &str) {
    eprintln!("real_cli_engine_panel_and_agents: {step}");
}

/// A run of the fake `claude` in the queue: its stream lines as `<name>.jsonl`, its settings as `<name>.env`.
fn queue_run(queue: &Path, name: &str, lines: &[serde_json::Value], env: &[(&str, String)]) {
    let text: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
    std::fs::write(queue.join(format!("{name}.jsonl")), text.join("\n") + "\n").unwrap();
    let env: Vec<String> = env.iter().map(|(k, v)| format!("{k}={v}")).collect();
    std::fs::write(queue.join(format!("{name}.env")), env.join("\n")).unwrap();
}

fn init_line() -> serde_json::Value {
    serde_json::json!({"type": "system", "subtype": "init", "session_id": "{session}", "cwd": "{cwd}", "note": "{prompt}"})
}

fn said(text: &str) -> serde_json::Value {
    serde_json::json!({"type": "assistant", "message": {"role": "assistant", "content": [{"type": "text", "text": text}]}})
}

fn result_line(text: &str) -> serde_json::Value {
    serde_json::json!({
        "type": "result", "subtype": "success", "is_error": false, "session_id": "{session}", "num_turns": 2,
        "result": text, "total_cost_usd": 0.25, "usage": {"input_tokens": 1000, "output_tokens": 200}
    })
}

/// A complete brief for `id` whose acceptance checks that `file` exists.
fn brief_text(id: &str, file: &str) -> String {
    format!(
        "# {id}: Add the greeting\n<!-- caster mode=FULL executor=claude effort=high -->\n## Goal\nThe repository holds \
         `{file}`.\n## Inputs\n- `caster.toml`\n## Behaviours\n- `{file}` exists and holds one line.\n## Code map\n\
         - `{file}:1` - the new file\n## Acceptance\n```acceptance\nrun: test -f {file}\nentry: tests/files.rs::file_exists\n\
         ```\n## Out of scope\nEverything else.\n## Coordination\ntouches: {file}\n## Stop rule\nStop when the acceptance \
         passes.\n## Effort\nOne hour.\n"
    )
}

/// Runs `program` in `dir` with the rig's whole environment: the exit code, stdout and stderr.
fn run_in(env: &[(String, OsString)], program: &Path, dir: &Path, args: &[&str]) -> (Option<i32>, String, String) {
    let out = std::process::Command::new(program)
        .args(args)
        .current_dir(dir)
        .env_clear()
        .envs(env.iter().map(|(k, v)| (k.as_str(), v.as_os_str())))
        .stdin(std::process::Stdio::null())
        .output()
        .unwrap_or_else(|e| panic!("{} runs: {e}", program.display()));
    (
        out.status.code(),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// `caster <args> --json` of the build under test; its `data`, or a panic with the envelope.
fn caster_json(env: &[(String, OsString)], cli: &Path, dir: &Path, args: &[&str]) -> serde_json::Value {
    let mut all: Vec<&str> = args.to_vec();
    all.push("--json");
    let (code, out, err) = run_in(env, cli, dir, &all);
    let v: serde_json::Value =
        serde_json::from_str(out.trim()).unwrap_or_else(|e| panic!("caster {args:?}: {e}: {out}\n{err}"));
    assert_eq!(
        (code, &v["ok"]),
        (Some(0), &serde_json::json!(true)),
        "caster {args:?}: {v:#}\n{err}"
    );
    v["data"].clone()
}

/// Git in `dir`, hermetic, with the rig's environment (its `PATH` finds the `caster` the generated hooks run).
fn git_in(env: &[(String, OsString)], dir: &Path, args: &[&str]) -> String {
    let (code, out, err) = run_in(env, Path::new("git"), dir, args);
    assert_eq!(code, Some(0), "git {args:?}: {out}\n{err}");
    out.trim().to_string()
}

/// Polls `f` every 200 ms until it holds, for at most `secs`; panics with `what` and the engine's log tail.
fn until(what: &str, secs: u64, ops: &Path, mut f: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(secs);
    while !f() {
        if std::time::Instant::now() >= deadline {
            let log = std::fs::read_to_string(caster_state::engine::log_path(ops)).unwrap_or_default();
            let tail: Vec<&str> = log.lines().rev().take(40).collect();
            panic!(
                "{what}: not within {secs} s; engine log (newest first):\n{}",
                tail.join("\n")
            );
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

/// The newest build step of [`SLICE`], when the engine has one.
fn build_step(ops: &Path) -> Option<caster_contracts::engine::StepRecord> {
    caster_state::engine::read_steps(ops)
        .into_iter()
        .rev()
        .find(|s| s.kind == caster_contracts::engine::StepKind::Build && s.slice.as_deref() == Some(SLICE))
}

/// Kills what the walk started, passed or not: every engine it started and every fake run that wrote its pid.
struct Cleanup {
    engines: std::cell::RefCell<Vec<u32>>,
    queue: PathBuf,
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        let mut pids: Vec<u32> = self.engines.borrow().clone();
        if let Ok(rd) = std::fs::read_dir(&self.queue) {
            for e in rd
                .flatten()
                .filter(|e| e.path().extension().is_some_and(|x| x == "pid"))
            {
                if let Some(pid) = std::fs::read_to_string(e.path())
                    .ok()
                    .and_then(|t| t.trim().parse().ok())
                {
                    pids.push(pid);
                }
            }
        }
        for pid in pids {
            kill_tree(pid);
        }
    }
}

/// Kills a process and its children.
fn kill_tree(pid: u32) {
    let pid = pid.to_string();
    let _ = if cfg!(windows) {
        std::process::Command::new("taskkill")
            .args(["/F", "/T", "/PID", &pid])
            .output()
    } else {
        std::process::Command::new("kill").args(["-9", &pid]).output()
    };
}

/// The entry walk of brief E4 on the real CLI: a project adopted through the CLI under test, `caster-engine` of that
/// build on the rig's `PATH` and its `fake-exec` as `[claude] cli` playing a `FAKE_EXEC_QUEUE` (never the real
/// `claude`). Start… is confirmed; the Engine panel reads running; Agents shows the build step's stream; the step
/// waits on Q1, asked as its MCP server asks; Send answers… resumes it; Stop…; `caster engine status --json` through
/// the CLI reads stopped; a killed engine reads interrupted, and Resume engine… starts it again. Every engine act
/// goes through `acts::run`: the owner check, the native confirm (scripted) and `ACT_OPS`.
#[test]
fn real_cli_engine_panel_and_agents() {
    use caster_app::{acts, feed, reads};
    use caster_contracts::engine::StepState;
    use serde_json::json;

    let Some(cli) = test_cli() else {
        eprintln!("real_cli_engine_panel_and_agents: CASTER_TEST_CLI is not set; the engine walk did not run");
        return;
    };
    let exe = |name: &str| format!("{name}{}", std::env::consts::EXE_SUFFIX);
    let build_dir = cli.parent().unwrap().to_path_buf();
    for bin in ["caster-engine", "fake-exec"] {
        assert!(
            build_dir.join(exe(bin)).is_file(),
            "{} is not built beside the CLI under test: cargo build -p caster-engine -p caster-testkit",
            exe(bin)
        );
    }
    let mut rig = rig_with(&cli, |scratch| {
        // Copies of that build's engine and fake: a leftover process never locks the build's output.
        let bin = scratch.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        for name in ["caster-engine", "fake-exec"] {
            std::fs::copy(build_dir.join(exe(name)), bin.join(exe(name))).unwrap();
        }
        let queue = scratch.join("queue");
        std::fs::create_dir_all(&queue).unwrap();
        let system: Vec<PathBuf> = caster_testkit::system_env()
            .into_iter()
            .find(|(k, _)| *k == "PATH")
            .map(|(_, v)| std::env::split_paths(&v).collect())
            .unwrap_or_default();
        let path = std::env::join_paths([bin, build_dir.clone()].into_iter().chain(system)).unwrap();
        vec![
            ("PATH".to_string(), path),
            ("FAKE_EXEC_QUEUE".to_string(), OsString::from(fwd(&queue))),
        ]
    });
    let queue = rig.scratch.join("queue");
    let cleanup = Cleanup {
        engines: std::cell::RefCell::new(Vec::new()),
        queue: queue.clone(),
    };
    let env = rig.child_env.clone();

    // Adopt through the real CLI: Create, init, setup, the checks, Open project.
    let mode = launcher::launcher_create(&rig.core, "acme").unwrap();
    assert_eq!(mode.setup.as_ref().and_then(|v| v.current), Some(AdoptStepKind::Init));
    let folder = rig.projects.join("acme");
    adopt::adopt_plan_with(&rig.core, AdoptStepKind::Init, None, Some(GATE)).unwrap();
    let view = adopt::adopt_apply(&rig.core, AdoptStepKind::Init, None).unwrap();
    assert_eq!(view.current, Some(AdoptStepKind::Setup), "{:?}", view.steps);
    let root = norm(&rig.scratch.to_string_lossy());
    let plan = view.plan.clone().expect("setup's plan");
    let outside: Vec<&str> = plan
        .files
        .iter()
        .map(|f| f.path.as_str())
        .filter(|p| absolute(p) && !norm(p).starts_with(&root))
        .collect();
    if !outside.is_empty() {
        eprintln!(
            "real_cli_engine_panel_and_agents: stopped at setup --plan: writes outside the scratch dir: {outside:?}"
        );
        return;
    }
    std::fs::write(
        rig.scratch.join("fake").join("version.txt"),
        plugin_version(&view).unwrap_or_default(),
    )
    .unwrap();
    let view = adopt::adopt_apply(&rig.core, AdoptStepKind::Setup, None).unwrap();
    assert!(view.listed && !view.ready, "{:?}", view.steps);
    adopt::adopt_plan(&rig.core, AdoptStepKind::Commit, None).unwrap();
    let view = adopt::adopt_apply(&rig.core, AdoptStepKind::Commit, None).unwrap();
    assert!(view.ready, "{:?}", view.steps);
    let mode = adopt::setup_open(&rig.core).unwrap();
    assert_eq!(mode.project.as_deref(), Some("acme"));
    walk("adopted acme through the CLI under test (init with the gate command, setup, checks, Commit…, Open project)");

    // A planned and briefed slice, all through the CLI's own commands.
    let toml_path = folder.join("caster.toml");
    let text = std::fs::read_to_string(&toml_path).unwrap();
    assert!(text.contains(&format!("verify = \"{GATE}\"")), "{text}");
    assert_eq!(
        git_in(&env, &folder, &["status", "--porcelain"]),
        "",
        "the adoption is committed"
    );
    caster_json(
        &env,
        &cli,
        &folder,
        &["slice", "new", SLICE, "--title", "Add the greeting", "--commit"],
    );
    let brief = caster_json(&env, &cli, &folder, &["brief", "new", SLICE]);
    let rel = brief["path"].as_str().unwrap().to_string();
    std::fs::write(folder.join(&rel), brief_text(SLICE, "src/greeting.txt")).unwrap();
    caster_json(&env, &cli, &folder, &["brief", "commit", SLICE, "-m", "brief G1-S1"]);
    assert_eq!(git_in(&env, &folder, &["status", "--porcelain"]), "");
    walk("G1-S1 planned and briefed through the CLI");

    // `[claude] cli` is that build's fake-exec, and the queue holds its runs: the build that waits on Q1, then three
    // slow runs (the resume after Send answers, the one after the restart, the one after the kill).
    let fake_claude = fwd(&rig
        .scratch
        .join("fake")
        .join(if cfg!(windows) { "claude.cmd" } else { "claude" }));
    let user = std::fs::read_to_string(&rig.config).unwrap();
    assert!(user.contains(&fake_claude), "{user}");
    let fake_exec = fwd(&rig.scratch.join("bin").join(exe("fake-exec")));
    std::fs::write(&rig.config, user.replace(&fake_claude, &fake_exec)).unwrap();
    let pid_file = |n: &str| ("FAKE_EXEC_PID_FILE", fwd(&queue.join(format!("{n}.pid"))));
    queue_run(
        &queue,
        "01-build",
        &[
            init_line(),
            said("The wording of the greeting is the owner's call."),
            result_line("I asked the owner.\nStatus: waiting on Q1"),
        ],
        &[("FAKE_EXEC_DELAY_MS", "5000".into()), pid_file("01")],
    );
    for n in ["02", "03", "04"] {
        queue_run(
            &queue,
            &format!("{n}-resume"),
            &[init_line(), said("Writing the greeting."), result_line("Done.")],
            &[("FAKE_EXEC_DELAY_MS", "120000".into()), pid_file(n)],
        );
    }

    // Start…, confirmed: the owner check, the native confirm and `engine.start`.
    let confirm = Arc::new(FakeConfirm::new(Choice::Act));
    rig.core.set_confirm(confirm.clone());
    rig.confirm = confirm.clone();
    let factory = rig.core.slot("acme").unwrap().factory().cloned().unwrap();
    let ops = factory().unwrap().project.unwrap().ops_dir;
    let started = acts::act_engine_start(&rig.core, "acme").unwrap();
    let started = started.recorded.expect("Start… was confirmed and ran");
    cleanup.engines.borrow_mut().push(started.pid);
    assert!(started.pid > 0);
    assert_eq!(confirm.shown()[0].title, "Start the engine · acme");
    walk(&format!("Start… confirmed: engine pid {}", started.pid));

    // The Engine panel reads running, with the build step running in it.
    until("the build step runs with its session", 120, &ops, || {
        build_step(&ops).is_some_and(|b| {
            b.state == StepState::Running && b.agent.as_ref().is_some_and(|a| !a.session_id.is_empty())
        })
    });
    let status = reads::engine_status(&rig.core, "acme").unwrap();
    assert_eq!(
        (&status["state"], &status["live"]),
        (&json!("running"), &json!(true)),
        "{status:#}"
    );
    let build = build_step(&ops).unwrap();
    assert!(
        status["steps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["step"] == build.step.as_str() && s["state"] == "running"),
        "{status:#}"
    );
    walk(&format!(
        "the Engine panel reads {} with {} running",
        status["state"], build.step
    ));

    // Agents shows the build step's stream.
    until("the build's stream has its first line", 30, &ops, || {
        feed::step_page(&rig.core, "acme", &build.step, None)
            .is_ok_and(|p| p.items.iter().any(|i| i.text.contains("owner's call")))
    });
    let page = feed::step_page(&rig.core, "acme", &build.step, None).unwrap();
    assert_eq!(page.session.name, build.step);
    walk(&format!(
        "Agents shows {}'s stream: {:?}",
        build.step,
        page.items.last().map(|i| i.text.clone())
    ));

    // The step asks Q1 as its MCP server asks: the session registered for the step, `ask_add` in its environment.
    let agent = build.agent.clone().unwrap();
    let sessions = ops.join("sessions.json");
    let mut file: serde_json::Value = std::fs::read_to_string(&sessions)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_else(|| json!({"sessions": []}));
    file["sessions"].as_array_mut().unwrap().push(json!({
        "session_id": agent.session_id, "role": "lane", "via": "step_token",
        "registered_at": chrono::Utc::now(), "step": build.step, "slice": SLICE, "worktree": agent.cwd,
    }));
    std::fs::write(&sessions, serde_json::to_string_pretty(&file).unwrap()).unwrap();
    let mut mcp_env = env.clone();
    mcp_env.push(("CASTER_ENGINE_STEP".into(), OsString::from(&build.step)));
    mcp_env.push(("CASTER_ROLE".into(), OsString::from("lane")));
    let call = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "ask_add", "arguments": {
        "title": "Greeting", "question": "Which greeting?", "options": ["a=hello", "b=hi"], "default": "a",
    }}});
    let mut child = std::process::Command::new(&cli)
        .args(["mcp", "serve"])
        .current_dir(&folder)
        .env_clear()
        .envs(mcp_env.iter().map(|(k, v)| (k.as_str(), v.as_os_str())))
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    {
        use std::io::Write;
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(format!("{call}\n").as_bytes()).unwrap();
    }
    let out = child.wait_with_output().unwrap();
    let reply: serde_json::Value = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .find(|v| v["id"] == 1)
        .unwrap_or_else(|| {
            panic!(
                "no MCP reply: {}\n{}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            )
        });
    assert_eq!(reply["result"]["isError"], false, "{reply:#}");
    assert_eq!(reply["result"]["structuredContent"]["n"], 1, "{reply:#}");
    walk("the build step asked Q1 through `caster mcp serve` in its session's environment");

    // The step waits on Q1: Needs you lists it, and Send answers… is the act.
    until("the build waits on the owner", 90, &ops, || {
        build_step(&ops).is_some_and(|b| b.state == StepState::WaitingOwner)
    });
    let status = reads::engine_status(&rig.core, "acme").unwrap();
    assert_eq!(status["waiting"][0]["step"], build.step.as_str(), "{status:#}");
    assert_eq!(status["waiting"][0]["questions"], json!(["Q1"]), "{status:#}");
    walk(&format!(
        "{} waits on Q1; the engine reads {}",
        build.step, status["state"]
    ));

    // Send answers…, confirmed: the step resumes (Q1 takes its default) and runs again.
    let released = acts::act_release(&rig.core, "acme").unwrap();
    let released = released.recorded.expect("Send answers… was confirmed and ran");
    assert!(
        released.recorded && released.steps == [build.step.clone()],
        "{released:?}"
    );
    assert_eq!(confirm.shown().last().unwrap().buttons.ok.0, "Send answers");
    until("the resumed build took the queue's second run", 90, &ops, || {
        queue.join("02-resume.jsonl.taken").exists()
    });
    until("the build runs again after Send answers", 60, &ops, || {
        build_step(&ops).is_some_and(|b| b.state == StepState::Running)
    });
    walk("Send answers… resumed the build: it runs again");

    // Stop…, confirmed: the engine stops, and the CLI reads stopped.
    let stopped = acts::act_engine_stop(&rig.core, "acme").unwrap();
    let stopped = stopped.recorded.expect("Stop… was confirmed and ran");
    assert!(stopped.was_running && stopped.stopped, "{stopped:?}");
    let cli_status = caster_json(&env, &cli, &folder, &["engine", "status"]);
    assert_eq!(
        (&cli_status["state"], &cli_status["live"], &cli_status["interrupted"]),
        (&json!("stopped"), &json!(false), &json!(false)),
        "{cli_status:#}"
    );
    walk(&format!(
        "Stop… confirmed; `caster engine status --json` reads {}",
        cli_status["state"]
    ));

    // A killed engine reads interrupted, and Resume engine… starts it again.
    let again = acts::act_engine_start(&rig.core, "acme")
        .unwrap()
        .recorded
        .expect("Start… again");
    cleanup.engines.borrow_mut().push(again.pid);
    until("the build resumes after the restart", 90, &ops, || {
        queue.join("03-resume.jsonl.taken").exists()
    });
    kill_tree(again.pid);
    until("the killed engine's lock is not live", 30, &ops, || {
        reads::engine_status(&rig.core, "acme").is_ok_and(|s| s["live"] == false)
    });
    let status = reads::engine_status(&rig.core, "acme").unwrap();
    assert_eq!(
        (&status["state"], &status["interrupted"]),
        (&json!("stopped"), &json!(true)),
        "{status:#}"
    );
    walk(&format!(
        "killed engine pid {}: the panel reads interrupted: {}",
        again.pid, status["reason"]
    ));
    let resumed = acts::act_engine_start(&rig.core, "acme")
        .unwrap()
        .recorded
        .expect("Resume engine… ran");
    cleanup.engines.borrow_mut().push(resumed.pid);
    let shown = confirm.shown();
    assert_eq!(shown.last().unwrap().title, "Resume the engine · acme");
    assert_eq!(shown.last().unwrap().buttons.ok.0, "Resume");
    let status = reads::engine_status(&rig.core, "acme").unwrap();
    assert_eq!(
        (&status["state"], &status["live"], &status["interrupted"]),
        (&json!("running"), &json!(true), &json!(false)),
        "{status:#}"
    );
    walk(&format!(
        "Resume engine… confirmed: engine pid {} reads {}",
        resumed.pid, status["state"]
    ));

    // The owner's stop ends the walk; every act asked once.
    let last = acts::act_engine_stop(&rig.core, "acme")
        .unwrap()
        .recorded
        .expect("the last Stop…");
    assert!(last.stopped, "{last:?}");
    let titles: Vec<String> = confirm.shown().iter().map(|r| r.title.clone()).collect();
    assert_eq!(
        titles,
        [
            "Start the engine · acme",
            "Send answers · acme",
            "Stop the engine · acme",
            "Start the engine · acme",
            "Resume the engine · acme",
            "Stop the engine · acme"
        ],
        "one confirm per act"
    );
    walk("the last Stop… confirmed; the walk is done");
}
