//! Adoption through fixed CLI argument lists (docs/design/app.md §10.3 to §10.5), and the runner the executor
//! steps share (§10.8). The picked folder, the init transaction ID and the executor names stay in Rust; every CLI
//! string is redacted when converted to an IPC view.

use crate::confirm::{Choice, ConfirmRequest};
use crate::ipc::types::{
    AdoptStep, AdoptStepKind, AdoptStepState, AdoptView, ChecksView, DiffLine, FolderView, LineKind, OwnerLanguage,
    PlanFile, PlanView, StepResult,
};
use crate::projects::lock;
use crate::state::AppCore;
use caster_contracts::adopt::{InitOutput, RollbackOutput, SetupOutput, TxnAction, TxnPlan, TxnResult};
use caster_contracts::{CasterError, ErrorCode};
use caster_op::EnvFacts;
use serde_json::Value;
use std::collections::VecDeque;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

const STDOUT_MAX: usize = 8 * 1024 * 1024;
const FILE_LINES: usize = 400;
const PLAN_LINES: usize = 4_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransactionId(String);

impl TransactionId {
    pub fn new(id: impl Into<String>) -> Result<Self, CasterError> {
        let id = id.into();
        let valid = !id.is_empty()
            && id.len() <= 128
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
        if valid {
            Ok(Self(id))
        } else {
            Err(CasterError::new(
                ErrorCode::Usage,
                "the CLI returned an invalid transaction ID",
            ))
        }
    }
}

/// An executor name for an argument list: a lowercase key, as `caster init --executor` takes it (letters, digits,
/// `-` and `_`, starting with a letter). [`crate::executors`] builds it only from a name the registry read
/// `executor.list` shows for the project, or from a preset kind: never from the webview's text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecutorName(String);

impl ExecutorName {
    pub fn new(name: impl Into<String>) -> Result<Self, CasterError> {
        let name = name.into();
        let valid = name.len() <= 64
            && name.chars().next().is_some_and(|c| c.is_ascii_lowercase())
            && name
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_');
        if valid {
            Ok(Self(name))
        } else {
            let shown: String = name.chars().take(64).collect();
            Err(CasterError::new(
                ErrorCode::Usage,
                format!("{shown:?} is not an executor name"),
            ))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Every process call the app's adoption, check fixes and executor steps can make. No webview string becomes an
/// argument.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliCall {
    GitInit,
    InitPlan(OwnerLanguage),
    InitApply(OwnerLanguage),
    SetupPlan,
    SetupApply,
    Rollback(TransactionId),
    Doctor,
    GateInstallPlan,
    GateInstall,
    /// `init --executor <N> --plan`: allow the executor in the project (D8c).
    AllowExecutorPlan(ExecutorName),
    AllowExecutor(ExecutorName),
    /// `setup --executor <N> --plan`: its machine entry (D8c).
    ConfigureExecutorPlan(ExecutorName),
    ConfigureExecutor(ExecutorName),
    ExecutorClone(ExecutorName),
    ExecutorInstallPlan(ExecutorName),
    ExecutorInstall(ExecutorName),
    ExecutorSmoke(ExecutorName),
    /// `doctor --check EXE002`: whether each executor's CLI was logged in (a credential file exists; the CLI
    /// never reads it, and the app reads nothing of the executor home).
    LoginStatus,
    /// `uninstall --scope machine --plan`: what Remove from list takes away (§11.4).
    UninstallMachinePlan,
    /// `uninstall --scope machine --yes`: the inverse of setup; the project's files are untouched.
    UninstallMachine,
}

impl CliCall {
    pub fn argv(&self) -> Vec<String> {
        let lang = |l: &OwnerLanguage| match l {
            OwnerLanguage::En => vec!["--lang".into(), "en".into()],
            OwnerLanguage::PtBr => vec!["--lang".into(), "pt-BR".into()],
        };
        match self {
            CliCall::GitInit => vec!["init".into()],
            CliCall::InitPlan(l) => ["init", "--plan", "--json"]
                .into_iter()
                .map(str::to_string)
                .chain(lang(l))
                .collect(),
            CliCall::InitApply(l) => ["init", "--yes", "--json"]
                .into_iter()
                .map(str::to_string)
                .chain(lang(l))
                .collect(),
            CliCall::SetupPlan => vec!["setup".into(), "--plan".into(), "--json".into()],
            CliCall::SetupApply => vec!["setup".into(), "--yes".into(), "--json".into()],
            CliCall::Rollback(txn) => vec!["rollback".into(), txn.0.clone(), "--yes".into(), "--json".into()],
            CliCall::Doctor => vec!["doctor".into(), "--json".into()],
            CliCall::GateInstallPlan => vec!["gate".into(), "install".into(), "--plan".into(), "--json".into()],
            CliCall::GateInstall => vec!["gate".into(), "install".into(), "--json".into()],
            CliCall::AllowExecutorPlan(n) => words(&["init", "--executor", n.as_str(), "--plan", "--json"]),
            CliCall::AllowExecutor(n) => words(&["init", "--executor", n.as_str(), "--yes", "--json"]),
            CliCall::ConfigureExecutorPlan(n) => words(&["setup", "--executor", n.as_str(), "--plan", "--json"]),
            CliCall::ConfigureExecutor(n) => words(&["setup", "--executor", n.as_str(), "--yes", "--json"]),
            CliCall::ExecutorClone(n) => words(&["executor", "clone", n.as_str(), "--json"]),
            CliCall::ExecutorInstallPlan(n) => words(&["executor", "install", n.as_str(), "--plan", "--json"]),
            CliCall::ExecutorInstall(n) => words(&["executor", "install", n.as_str(), "--yes", "--json"]),
            CliCall::ExecutorSmoke(n) => words(&["executor", "smoke", n.as_str(), "--json"]),
            CliCall::LoginStatus => words(&["doctor", "--check", "EXE002", "--json"]),
            CliCall::UninstallMachinePlan => words(&["uninstall", "--scope", "machine", "--plan", "--json"]),
            CliCall::UninstallMachine => words(&["uninstall", "--scope", "machine", "--yes", "--json"]),
        }
    }

    /// The whole argument list after the program: [`CliCall::argv`], then `--config <file>` when the app runs on a
    /// user config other than the default one (§11.5), so the CLI writes and reads the file the app watches. `git
    /// init` takes no caster flag.
    pub fn args(&self, config: Option<&Path>) -> Vec<String> {
        let mut args = self.argv();
        if let Some(file) = config.filter(|_| !matches!(self, CliCall::GitInit)) {
            args.push("--config".into());
            args.push(crate::paths::plain(file).to_string_lossy().into_owned());
        }
        args
    }

    fn timeout(&self) -> Duration {
        Duration::from_secs(match self {
            CliCall::GitInit => 30,
            CliCall::InitPlan(_) | CliCall::SetupPlan | CliCall::Rollback(_) => 60,
            CliCall::Doctor => 180,
            CliCall::InitApply(_) | CliCall::GateInstall => 120,
            CliCall::SetupApply => 300,
            CliCall::GateInstallPlan => 60,
            CliCall::AllowExecutorPlan(_)
            | CliCall::ConfigureExecutorPlan(_)
            | CliCall::ExecutorInstallPlan(_)
            | CliCall::LoginStatus => 60,
            CliCall::AllowExecutor(_) | CliCall::ExecutorInstall(_) | CliCall::ExecutorSmoke(_) => 120,
            CliCall::ConfigureExecutor(_) | CliCall::UninstallMachine => 300,
            CliCall::UninstallMachinePlan => 60,
            CliCall::ExecutorClone(_) => 900,
        })
    }
}

fn words(w: &[&str]) -> Vec<String> {
    w.iter().map(|s| (*s).to_string()).collect()
}

#[derive(Debug, Clone, Default)]
pub struct CliOutput {
    pub data: Value,
    pub error: Option<CasterError>,
    pub exit: Option<i32>,
}

impl CliOutput {
    pub fn data(data: Value) -> Self {
        Self {
            data,
            ..Self::default()
        }
    }

    pub fn error(error: CasterError) -> Self {
        Self {
            error: Some(error),
            ..Self::default()
        }
    }
}

pub trait CasterCli: Send + Sync {
    fn run(&self, call: CliCall, cwd: &Path) -> Result<CliOutput, CasterError>;

    /// Whether a CLI is there to run (the launcher hides Create and Open without one).
    fn available(&self) -> bool {
        true
    }
}

pub struct NativeCli {
    env: EnvFacts,
    exe: Option<PathBuf>,
    /// The user config the app runs on, when it is not the default one: every caster call gets `--config`.
    config: Option<PathBuf>,
    /// Variables added to the children's environment (the real-CLI test's isolated homes); empty in the app.
    child_env: Vec<(String, std::ffi::OsString)>,
    /// Variables taken out of the children's environment (the real-CLI test run from a git hook); empty in the app.
    child_remove: Vec<String>,
}

impl NativeCli {
    pub fn new(env: EnvFacts, exe: Option<PathBuf>) -> Self {
        Self {
            env,
            exe,
            config: None,
            child_env: Vec::new(),
            child_remove: Vec::new(),
        }
    }

    /// Passes `--config <file>` to every caster call.
    pub fn with_config(mut self, config: Option<PathBuf>) -> Self {
        self.config = config;
        self
    }

    /// Sets `vars` in every child's environment, after taking `remove` out of it.
    pub fn with_env(mut self, vars: Vec<(String, std::ffi::OsString)>, remove: &[&str]) -> Self {
        self.child_env = vars;
        self.child_remove = remove.iter().map(|k| (*k).to_string()).collect();
        self
    }
}

/// Variables that point git at another repository or inject config, as caster-exec's list. No child the app starts
/// inherits them: git exports an absolute `GIT_DIR` to a hook run in a linked worktree, and a `git init` started
/// under it (an app test inside the commit gate) re-initialises the hook's own repository instead of the folder.
pub(crate) const GIT_REDIRECTS: &[&str] = &[
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_NAMESPACE",
    "GIT_PREFIX",
    "GIT_CEILING_DIRECTORIES",
    "GIT_CONFIG",
    "GIT_CONFIG_PARAMETERS",
    "GIT_CONFIG_COUNT",
    "GIT_CONFIG_GLOBAL",
    "GIT_CONFIG_SYSTEM",
    "GIT_CONFIG_NOSYSTEM",
    "GIT_QUARANTINE_PATH",
];

/// The child's command: `program args` in `cwd`, without [`GIT_REDIRECTS`] and `remove`, then with `vars`.
fn child_command(
    program: &str,
    args: &[String],
    cwd: &Path,
    vars: &[(String, std::ffi::OsString)],
    remove: &[String],
) -> Command {
    let mut command = Command::new(program);
    command
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for k in GIT_REDIRECTS.iter().copied().chain(remove.iter().map(String::as_str)) {
        command.env_remove(k);
    }
    command.envs(vars.iter().map(|(k, v)| (k, v)));
    command
}

fn run_capped(
    program: &str,
    args: &[String],
    cwd: &Path,
    timeout: Duration,
    vars: &[(String, std::ffi::OsString)],
    remove: &[String],
) -> Result<caster_io::proc::Output, CasterError> {
    if !cwd.is_dir() {
        return Err(CasterError::new(
            ErrorCode::Io,
            format!("cannot start {program}: no directory {}", cwd.display()),
        ));
    }
    let mut command = child_command(program, args, cwd, vars, remove);
    caster_io::proc::hide_window(&mut command);
    let mut child = command
        .spawn()
        .map_err(|e| redact_error(CasterError::new(ErrorCode::Io, format!("cannot start {program}: {e}"))))?;
    let mut readers = Vec::new();
    let pipes: [Option<Box<dyn Read + Send>>; 2] = [
        child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>),
        child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>),
    ];
    for pipe in pipes {
        let (tx, rx) = mpsc::channel();
        let mut pipe = pipe.ok_or_else(|| CasterError::new(ErrorCode::Internal, "the CLI's output pipe is missing"))?;
        readers.push(rx);
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            let mut overflow = false;
            let mut buf = [0_u8; 8192];
            let result = loop {
                match pipe.read(&mut buf) {
                    Ok(0) => break Ok((bytes, overflow)),
                    Ok(n) => {
                        overflow |= bytes.len().saturating_add(n) > STDOUT_MAX;
                        let take = STDOUT_MAX.saturating_sub(bytes.len()).min(n);
                        bytes.extend_from_slice(&buf[..take]);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(e) => break Err(e),
                }
            };
            let _ = tx.send(result);
        });
    }
    let started = Instant::now();
    let code = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status.code(),
            Ok(None) => {}
            Err(e) => {
                return Err(redact_error(CasterError::new(
                    ErrorCode::Io,
                    format!("cannot wait for {program}: {e}"),
                )));
            }
        }
        if started.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            let mut out = caster_io::proc::Output {
                timed_out: true,
                ..Default::default()
            };
            for rx in readers {
                if let Ok(Ok((bytes, _))) = rx.recv_timeout(Duration::from_secs(2)) {
                    if out.stdout.is_empty() {
                        out.stdout = String::from_utf8_lossy(&bytes).into_owned();
                    } else {
                        out.stderr = String::from_utf8_lossy(&bytes).into_owned();
                    }
                }
            }
            return Ok(out);
        }
        std::thread::sleep(Duration::from_millis(10));
    };
    let mut text = Vec::new();
    for rx in readers {
        let (bytes, overflow) = rx
            .recv_timeout(Duration::from_secs(2))
            .map_err(|_| CasterError::new(ErrorCode::Io, "the CLI's output pipe did not close"))?
            .map_err(|e| redact_error(CasterError::new(ErrorCode::Io, format!("cannot read {program}: {e}"))))?;
        if overflow {
            return Err(CasterError::new(ErrorCode::Internal, "the CLI's stdout exceeded 8 MiB"));
        }
        text.push(String::from_utf8_lossy(&bytes).into_owned());
    }
    Ok(caster_io::proc::Output {
        code,
        stdout: text.remove(0),
        stderr: text.remove(0),
        timed_out: false,
    })
}

impl CasterCli for NativeCli {
    fn run(&self, call: CliCall, cwd: &Path) -> Result<CliOutput, CasterError> {
        let git = matches!(call, CliCall::GitInit);
        let program = if git {
            "git".to_string()
        } else {
            crate::version::find_caster(self.exe.as_deref(), crate::version::path_var(&self.env))
                .ok_or_else(|| CasterError::new(ErrorCode::NotFound, "no caster CLI beside the app or on PATH"))?
                .to_string_lossy()
                .into_owned()
        };
        let args = call.args(self.config.as_deref());
        let out = run_capped(
            &program,
            &args,
            cwd,
            call.timeout(),
            &self.child_env,
            &self.child_remove,
        )
        .map_err(redact_error)?;
        if out.timed_out {
            return Ok(CliOutput::error(CasterError::new(
                ErrorCode::Io,
                "the step timed out and may not have finished; run `caster rollback --list` in a terminal before retrying",
            )));
        }
        if git {
            return if out.success() {
                Ok(CliOutput::data(Value::Null))
            } else {
                Ok(CliOutput {
                    error: Some(CasterError::new(ErrorCode::GitFailed, redact(first_line(&out.stderr)))),
                    exit: out.code,
                    ..CliOutput::default()
                })
            };
        }
        let envelope: Value = serde_json::from_str(out.stdout.trim()).map_err(|_| {
            CasterError::new(
                ErrorCode::Internal,
                format!(
                    "the CLI did not return one JSON envelope: {}",
                    redact(first_line(&out.stderr))
                ),
            )
        })?;
        if envelope.get("contract").and_then(Value::as_str) != Some("caster/1") {
            return Err(CasterError::new(
                ErrorCode::Internal,
                "the CLI returned an unsupported envelope",
            ));
        }
        let error = envelope
            .get("error")
            .filter(|e| !e.is_null())
            .map(|e| serde_json::from_value(e.clone()))
            .transpose()
            .map_err(|_| CasterError::new(ErrorCode::Internal, "the CLI returned an invalid error"))?
            .map(redact_error);
        let data = envelope.get("data").cloned().unwrap_or(Value::Null);
        if error.is_none() && data.is_null() {
            return Err(CasterError::new(
                ErrorCode::Internal,
                format!("the CLI returned no data or error: {}", redact(first_line(&out.stderr))),
            ));
        }
        Ok(CliOutput {
            data,
            error,
            exit: out.code,
        })
    }

    fn available(&self) -> bool {
        crate::version::find_caster(self.exe.as_deref(), crate::version::path_var(&self.env)).is_some()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliRecord {
    pub call: CliCall,
    pub cwd: PathBuf,
}

#[derive(Default)]
pub struct FakeCli {
    answers: Mutex<VecDeque<Result<CliOutput, CasterError>>>,
    calls: Mutex<Vec<CliRecord>>,
}

impl FakeCli {
    pub fn new(answers: impl IntoIterator<Item = Result<CliOutput, CasterError>>) -> Self {
        Self {
            answers: Mutex::new(answers.into_iter().collect()),
            calls: Mutex::new(Vec::new()),
        }
    }

    pub fn push(&self, answer: Result<CliOutput, CasterError>) {
        lock(&self.answers).push_back(answer);
    }

    pub fn calls(&self) -> Vec<CliRecord> {
        lock(&self.calls).clone()
    }
}

impl CasterCli for FakeCli {
    fn run(&self, call: CliCall, cwd: &Path) -> Result<CliOutput, CasterError> {
        lock(&self.calls).push(CliRecord {
            call,
            cwd: cwd.to_path_buf(),
        });
        lock(&self.answers)
            .pop_front()
            .unwrap_or_else(|| Err(CasterError::new(ErrorCode::Internal, "FakeCli has no scripted answer")))
    }
}

/// One call at a time across the app, including fakes.
pub(crate) fn run(core: &AppCore, call: CliCall, cwd: &Path) -> Result<CliOutput, CasterError> {
    let _one = core
        .cli_call
        .try_lock()
        .map_err(|_| CasterError::new(ErrorCode::LockTimeout, "another step is running"))?;
    lock(&core.cli)
        .clone()
        .ok_or_else(|| CasterError::new(ErrorCode::NotFound, "no caster CLI is connected"))?
        .run(call, cwd)
}

fn first_line(text: &str) -> &str {
    text.lines().next().unwrap_or("no error output")
}

/// A CLI text as the screen shows it: secrets redacted, verbatim path prefixes taken out (§10.3, §11.5).
pub(crate) fn redact(text: &str) -> String {
    caster_formats::secrets::redact(&crate::paths::plain_text(text))
}

pub(crate) fn redact_error(mut error: CasterError) -> CasterError {
    error.message = redact(&error.message);
    if let Some(r) = &mut error.remediation {
        r.command = r.command.as_ref().map(|c| redact(c));
    }
    if let Some(r) = &mut error.recovery {
        match r {
            caster_contracts::Recovery::Run { command } => *command = redact(command),
            caster_contracts::Recovery::AskOwner { question } => *question = redact(question),
            caster_contracts::Recovery::RetryAfter { .. } => {}
            caster_contracts::Recovery::Resume { agent_id } => *agent_id = redact(agent_id),
            _ => {}
        }
    }
    error
}

/// The folder being set up (§11.3) and its steps. One folder at a time; its path stays in Rust.
pub struct Adoption {
    folder: PathBuf,
    project: Option<String>,
    git: AdoptStep,
    init: AdoptStep,
    setup: AdoptStep,
    checks: AdoptStep,
    /// The step on screen.
    current: AdoptStepKind,
    shown: Option<ShownPlan>,
    checks_view: Option<ChecksView>,
    init_txn: Option<TransactionId>,
    /// Set once setup's apply has been called for this folder, whatever its outcome: Undo init stays blocked even
    /// after a later setup plan resets the step.
    setup_ran: bool,
    lang: OwnerLanguage,
    busy: Option<String>,
    /// The folder is a listed project whose config loads (computed after the checks).
    ready: bool,
}

#[derive(Clone)]
struct ShownPlan {
    step: AdoptStepKind,
    lang: OwnerLanguage,
    raw: TxnPlan,
    view: PlanView,
}

impl Adoption {
    fn new(folder: PathBuf, project: Option<String>, lang: OwnerLanguage) -> Self {
        let step = |step| AdoptStep {
            step,
            ..AdoptStep::default()
        };
        Self {
            folder: crate::paths::plain(&folder),
            project,
            git: step(AdoptStepKind::Git),
            init: step(AdoptStepKind::Init),
            setup: step(AdoptStepKind::Setup),
            checks: step(AdoptStepKind::Checks),
            current: AdoptStepKind::Git,
            shown: None,
            checks_view: None,
            init_txn: None,
            setup_ran: false,
            lang,
            busy: None,
            ready: false,
        }
    }

    /// The folder this flow sets up.
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    fn folder_view(&self) -> FolderView {
        FolderView {
            name: self.folder.file_name().map_or_else(
                || self.folder.to_string_lossy().into_owned(),
                |n| n.to_string_lossy().into_owned(),
            ),
            shown: self.folder.to_string_lossy().into_owned(),
            project: self.project.clone(),
        }
    }

    fn view(&self) -> AdoptView {
        AdoptView {
            folder: Some(self.folder_view()),
            steps: vec![
                self.git.clone(),
                self.init.clone(),
                self.setup.clone(),
                self.checks.clone(),
            ],
            plan: self.shown.as_ref().map(|p| p.view.clone()),
            checks: self.checks_view.clone(),
            busy: self.busy.clone(),
            current: Some(self.current),
            lang: self.lang,
            ready: self.ready,
        }
    }

    fn step_mut(&mut self, step: AdoptStepKind) -> &mut AdoptStep {
        match step {
            AdoptStepKind::Git => &mut self.git,
            AdoptStepKind::Init => &mut self.init,
            AdoptStepKind::Setup => &mut self.setup,
            _ => &mut self.checks,
        }
    }

    /// Puts `step` on screen; when it is not the Check step, the last checks are dropped, so they run again after
    /// setup.
    fn go_to(&mut self, step: AdoptStepKind) {
        self.current = step;
        self.shown = None;
        if step != AdoptStepKind::Checks {
            self.checks_view = None;
            self.checks.state = AdoptStepState::Todo;
            self.checks.note.clear();
            self.checks.result = None;
            self.ready = false;
        }
    }
}

pub fn adopt_view(core: &AppCore) -> AdoptView {
    lock(&core.adoption)
        .as_ref()
        .map_or_else(AdoptView::default, Adoption::view)
}

/// The owner check for a folder that is not a project yet (`owner::setup_refusal`), with the CLI's version read
/// again: before every dialog and every CLI call of the launcher and the setup flow.
pub(crate) fn folder_check(core: &AppCore, folder: &Path) -> Result<(), CasterError> {
    let facts = core.recheck_owner();
    owner::setup_refusal(&facts, &core.env, folder, &core.user).map_or(Ok(()), |r| Err(owner::refused(&r)))
}

use crate::owner;

/// A step of a flow that "Back to projects" (or a switch to a project) closed meanwhile.
fn flow_closed() -> CasterError {
    CasterError::new(ErrorCode::Usage, "the setup flow was closed")
}

/// The repository that holds `folder` when it is not the folder's own (§11.2): the nearest folder above it with a
/// `.git`, while `folder` has none. `caster init` and `setup` walk up to that repository, so the folder needs its own
/// repository first; the Git step says so.
pub(crate) fn enclosing_repository(folder: &Path) -> Option<PathBuf> {
    if folder.join(".git").exists() {
        return None;
    }
    folder
        .ancestors()
        .skip(1)
        .find(|d| d.join(".git").exists())
        .map(crate::paths::plain)
}

/// The Git step's note for a folder inside another repository.
fn nested_note(outer: &Path) -> String {
    format!(
        "this folder is inside the repository at {}; caster needs its own repository here",
        outer.display()
    )
}

/// `USAGE` for a plan or an apply in a folder inside another repository: git comes first.
fn nested_refusal(outer: &Path) -> CasterError {
    CasterError::new(
        ErrorCode::Usage,
        format!("{}: initialise git in this folder first", nested_note(outer)),
    )
}

fn no_repository(error: &CasterError) -> bool {
    error.code == ErrorCode::NotFound
        && error.remediation.as_ref().and_then(|r| r.command.as_deref()) == Some("git init")
}

fn init_output(core: &AppCore, folder: &Path, lang: OwnerLanguage) -> Result<InitOutput, CasterError> {
    let out = run(core, CliCall::InitPlan(lang), folder)?;
    if let Some(e) = out.error {
        return Err(redact_error(e));
    }
    serde_json::from_value(out.data).map_err(|_| CasterError::new(ErrorCode::Internal, "invalid caster.init/1 data"))
}

fn setup_output(core: &AppCore, folder: &Path, apply: bool) -> Result<SetupOutput, CasterError> {
    let call = if apply { CliCall::SetupApply } else { CliCall::SetupPlan };
    let out = run(core, call, folder)?;
    if let Some(e) = out.error {
        return Err(redact_error(e));
    }
    serde_json::from_value(out.data).map_err(|_| CasterError::new(ErrorCode::Internal, "invalid caster.setup/1 data"))
}

fn init_apply_output(core: &AppCore, folder: &Path, lang: OwnerLanguage) -> Result<InitOutput, CasterError> {
    let out = run(core, CliCall::InitApply(lang), folder)?;
    if let Some(e) = out.error {
        return Err(redact_error(e));
    }
    serde_json::from_value(out.data).map_err(|_| CasterError::new(ErrorCode::Internal, "invalid caster.init/1 data"))
}

fn show_init(a: &mut Adoption, out: InitOutput, lang: OwnerLanguage) {
    a.lang = lang;
    if out.plan.steps.is_empty() {
        a.init.state = AdoptStepState::Skipped;
        a.init.note = "already adopted; setup comes next".into();
        a.setup.state = AdoptStepState::Todo;
        a.go_to(AdoptStepKind::Setup);
    } else {
        a.current = AdoptStepKind::Init;
        a.init.state = AdoptStepState::Todo;
        a.init.note = steps_note(out.plan.steps.len());
        a.shown = Some(ShownPlan {
            step: AdoptStepKind::Init,
            lang,
            view: plan_view("init", &out.plan, Some(&out.preset), &out.chained, out.lfs),
            raw: out.plan,
        });
    }
}

/// A plan's size on its step: "1 step", "3 steps".
fn steps_note(n: usize) -> String {
    format!("{n} step{} to apply", if n == 1 { "" } else { "s" })
}

fn show_setup(a: &mut Adoption, out: SetupOutput) {
    if out.plan.steps.is_empty() {
        a.setup.state = AdoptStepState::Skipped;
        a.setup.note = "already set up on this machine".into();
        a.go_to(AdoptStepKind::Checks);
    } else {
        a.current = AdoptStepKind::Setup;
        a.setup.state = AdoptStepState::Todo;
        a.setup.note = steps_note(out.plan.steps.len());
        a.shown = Some(ShownPlan {
            step: AdoptStepKind::Setup,
            lang: a.lang,
            view: plan_view("setup", &out.plan, None, &[], false),
            raw: out.plan,
        });
    }
}

/// The setup of the open project's folder from its Checks (D8b's "Review init…" and "Run setup…"): the step's plan,
/// read in the project's main root.
pub(crate) fn project_plan(
    core: &AppCore,
    folder: PathBuf,
    project: &str,
    step: AdoptStepKind,
) -> Result<AdoptView, CasterError> {
    let mut a = Adoption::new(folder, Some(project.to_string()), core.settings().owner_language);
    for step in [&mut a.git, &mut a.init, &mut a.setup, &mut a.checks] {
        step.state = AdoptStepState::Skipped;
        step.note = "already listed as a project".into();
    }
    a.step_mut(step).state = AdoptStepState::Todo;
    a.current = step;
    *lock(&core.adoption) = Some(a);
    adopt_plan(core, step, None)
}

/// Starts the setup flow of `folder` (§11.3) at the step the folder is at: a `caster.toml` there means "Set up on
/// this machine"; otherwise init's plan (which writes nothing) says Git or Adopt. `git` is the result of the `git
/// init` Create ran; a failure shows on the Git step. The caller ran the owner check.
pub(crate) fn begin(
    core: &AppCore,
    folder: PathBuf,
    git: Option<Result<CliOutput, CasterError>>,
) -> Result<AdoptView, CasterError> {
    let lang = core.settings().owner_language;
    let mut a = Adoption::new(folder, None, lang);
    let folder = a.folder.clone();
    let created = git.is_some();
    let git_failed = match git {
        Some(Err(e)) => Some(failure(e, None, false)),
        Some(Ok(out)) => out.error.map(|e| failure(e, out.exit, false)),
        None => None,
    };
    if let Some(result) = git_failed {
        a.git.state = AdoptStepState::Failed;
        a.git.note = "git init failed".into();
        a.git.result = Some(result);
        a.current = AdoptStepKind::Git;
        *lock(&core.adoption) = Some(a);
        core.mode_changed();
        return Ok(adopt_view(core));
    }
    if let Some(outer) = enclosing_repository(&folder) {
        // `caster init` would walk up and adopt the enclosing repository: the folder gets its own first.
        a.git.note = nested_note(&outer);
        a.init.note = "waits for git init".into();
        a.current = AdoptStepKind::Git;
        *lock(&core.adoption) = Some(a);
        core.mode_changed();
        return Ok(adopt_view(core));
    }
    if folder.join("caster.toml").is_file() {
        a.git.state = AdoptStepState::Skipped;
        a.git.note = "a git repository".into();
        a.init.state = AdoptStepState::Skipped;
        a.init.note = "caster.toml is there: the project is adopted".into();
        a.setup.state = AdoptStepState::Todo;
        a.go_to(AdoptStepKind::Setup);
        *lock(&core.adoption) = Some(a);
        core.mode_changed();
        return continue_flow(core, &folder);
    }
    a.git.note = "checking the repository".into();
    match init_output(core, &folder, lang) {
        Ok(out) => {
            if created {
                a.git.state = AdoptStepState::Done;
                a.git.note = "git init ran when the project was created".into();
            } else {
                a.git.state = AdoptStepState::Skipped;
                a.git.note = "already a git repository".into();
            }
            show_init(&mut a, out, lang);
        }
        Err(e) if no_repository(&e) => {
            a.git.note = "not a git repository yet".into();
            a.init.note = "waits for git init".into();
            a.current = AdoptStepKind::Git;
        }
        Err(e) => {
            a.git.state = AdoptStepState::Refused;
            a.git.result = Some(failure(e, None, false));
            a.git.note = "caster init refused this folder".into();
            a.current = AdoptStepKind::Git;
        }
    }
    *lock(&core.adoption) = Some(a);
    core.mode_changed();
    continue_flow(core, &folder)
}

/// Reads what the step on screen needs and writes nothing: init's or setup's plan when the step has none, and the
/// checks once setup is done or found done (doctor runs only after setup, §11.3). It stops at a step that waits for
/// the owner or failed.
fn continue_flow(core: &AppCore, folder: &Path) -> Result<AdoptView, CasterError> {
    for _ in 0..4 {
        let next = {
            let guard = lock(&core.adoption);
            let Some(a) = guard.as_ref().filter(|a| a.folder == folder) else {
                return Ok(adopt_view_locked(&guard));
            };
            match a.current {
                AdoptStepKind::Init if a.shown.is_none() && a.init.state == AdoptStepState::Todo => {
                    Some(AdoptStepKind::Init)
                }
                AdoptStepKind::Setup if a.shown.is_none() && a.setup.state == AdoptStepState::Todo => {
                    Some(AdoptStepKind::Setup)
                }
                AdoptStepKind::Checks if a.checks_view.is_none() && a.checks.result.is_none() => {
                    Some(AdoptStepKind::Checks)
                }
                _ => None,
            }
        };
        match next {
            Some(AdoptStepKind::Checks) => run_checks_after(core, folder),
            Some(step) => {
                adopt_plan(core, step, None)?;
            }
            None => break,
        }
    }
    Ok(adopt_view(core))
}

pub fn adopt_plan(core: &AppCore, step: AdoptStepKind, lang: Option<OwnerLanguage>) -> Result<AdoptView, CasterError> {
    if matches!(step, AdoptStepKind::Git | AdoptStepKind::Checks) {
        return Err(CasterError::new(ErrorCode::Usage, "adopt_plan's step is init or setup"));
    }
    let folder = lock(&core.adoption)
        .as_ref()
        .map(|a| a.folder.clone())
        .ok_or_else(|| CasterError::new(ErrorCode::Usage, "pick a folder first"))?;
    folder_check(core, &folder)?;
    if let Some(outer) = enclosing_repository(&folder) {
        return Err(nested_refusal(&outer));
    }
    // Marked busy under the lock, which is then released for the CLI call so `adopt_view` shows `busy`; the
    // one-call-at-a-time rule stays `run`'s global call lock, and a second plan while busy is refused here.
    let lang = {
        let mut guard = lock(&core.adoption);
        let a = guard
            .as_mut()
            .filter(|a| a.folder == folder)
            .ok_or_else(|| CasterError::new(ErrorCode::Usage, "pick a folder first"))?;
        if a.busy.is_some() {
            return Err(CasterError::new(ErrorCode::LockTimeout, "another step is running"));
        }
        a.busy = Some(
            if step == AdoptStepKind::Init {
                "running caster init --plan…"
            } else {
                "running caster setup --plan…"
            }
            .into(),
        );
        lang.unwrap_or(a.lang)
    };
    let init = (step == AdoptStepKind::Init).then(|| init_output(core, &folder, lang));
    let setup = (step == AdoptStepKind::Setup).then(|| setup_output(core, &folder, false));
    let follow = {
        let mut guard = lock(&core.adoption);
        // The flow may have been closed, or another folder picked, during the call: the result is then dropped.
        let Some(a) = guard.as_mut().filter(|a| a.folder == folder) else {
            return Ok(adopt_view_locked(&guard));
        };
        a.busy = None;
        a.current = step;
        match (init, setup) {
            (Some(Ok(out)), _) => show_init(a, out, lang),
            (Some(Err(e)), _) => {
                a.shown = None;
                a.init.state = AdoptStepState::Failed;
                a.init.result = Some(failure(e, None, false));
            }
            (_, Some(Ok(out))) => show_setup(a, out),
            (_, Some(Err(e))) => {
                a.shown = None;
                a.setup.state = AdoptStepState::Failed;
                a.setup.result = Some(failure(e, None, false));
            }
            (None, None) => {}
        }
        // A plan that came back empty moved the flow on: read what the next step needs.
        a.current != step
    };
    if follow {
        return continue_flow(core, &folder);
    }
    Ok(adopt_view(core))
}

fn adopt_view_locked(guard: &std::sync::MutexGuard<'_, Option<Adoption>>) -> AdoptView {
    guard.as_ref().map_or_else(AdoptView::default, Adoption::view)
}

pub(crate) fn same_plan(a: &TxnPlan, b: &TxnPlan) -> bool {
    a.steps.len() == b.steps.len()
        && a.steps
            .iter()
            .zip(&b.steps)
            .all(|(a, b)| a.path == b.path && a.action == b.action && a.diff == b.diff)
}

fn action(action: TxnAction) -> String {
    format!("{action:?}").to_lowercase()
}

fn line_kind(line: &str) -> LineKind {
    match line.as_bytes().first() {
        Some(b'+') => LineKind::Add,
        Some(b'-') => LineKind::Del,
        Some(b'@') => LineKind::Hunk,
        Some(b' ') | None => LineKind::Ctx,
        _ => LineKind::Meta,
    }
}

fn step_word(step: AdoptStepKind) -> &'static str {
    match step {
        AdoptStepKind::Init => "init",
        AdoptStepKind::Setup => "setup",
        _ => "step",
    }
}

/// A plan in one line: how many files it creates, changes and removes, and its git config values.
pub(crate) fn plan_summary(plan: &TxnPlan) -> String {
    let count = |f: &dyn Fn(TxnAction) -> bool| plan.steps.iter().filter(|s| f(s.action)).count();
    let created = count(&|a| matches!(a, TxnAction::Create));
    let deleted = count(&|a| matches!(a, TxnAction::Delete));
    let git = count(&|a| matches!(a, TxnAction::GitConfig));
    let changed = plan.steps.len().saturating_sub(created + deleted + git);
    let files = |n: usize| if n == 1 { "file" } else { "files" };
    let mut parts = Vec::new();
    if created > 0 {
        parts.push(format!("creates {created} {}", files(created)));
    }
    if changed > 0 {
        parts.push(format!("changes {changed} {}", files(changed)));
    }
    if deleted > 0 {
        parts.push(format!("removes {deleted} {}", files(deleted)));
    }
    if git > 0 {
        parts.push(format!(
            "sets {git} git config value{}",
            if git == 1 { "" } else { "s" }
        ));
    }
    if parts.is_empty() {
        return "changes nothing".into();
    }
    parts.join(", ")
}

/// A plan as the flow shows it: every path and diff line redacted, at most 400 lines a file and 4,000 a plan.
pub(crate) fn plan_view(step: &str, plan: &TxnPlan, preset: Option<&str>, chained: &[String], lfs: bool) -> PlanView {
    let mut remaining = PLAN_LINES;
    let mut total_hidden = 0_u32;
    let files = plan
        .steps
        .iter()
        .map(|s| {
            let all: Vec<&str> = s.diff.lines().collect();
            let file_hidden = all.len().saturating_sub(FILE_LINES);
            let take = all.len().min(FILE_LINES).min(remaining);
            remaining = remaining.saturating_sub(take);
            let hidden = all.len().saturating_sub(take);
            total_hidden = total_hidden.saturating_add(u32::try_from(hidden).unwrap_or(u32::MAX));
            PlanFile {
                path: redact(&s.path),
                action: action(s.action),
                lines: all
                    .into_iter()
                    .take(take)
                    .map(|line| DiffLine {
                        kind: line_kind(line),
                        text: redact(line),
                    })
                    .collect(),
                hidden_lines: u32::try_from(file_hidden).unwrap_or(u32::MAX),
            }
        })
        .collect();
    PlanView {
        step: step.into(),
        preset: preset.map(redact),
        chained: chained.iter().map(|s| redact(s)).collect(),
        lfs,
        files,
        hidden_lines: total_hidden,
        summary: plan_summary(plan),
    }
}

pub(crate) fn failure(error: CasterError, exit: Option<i32>, undo: bool) -> StepResult {
    let error = redact_error(error);
    let transaction = matches!(error.code, ErrorCode::TxnFailed | ErrorCode::TxnConflict);
    let mut note = if transaction {
        "nothing was changed".to_string()
    } else {
        "the step did not complete".to_string()
    };
    if let Some(command) = error.remediation.as_ref().and_then(|r| r.command.as_deref()) {
        note.push_str(&format!("; run `{command}` in a terminal"));
    }
    StepResult {
        ok: false,
        error: Some(error),
        exit,
        undo,
        note,
        ..StepResult::default()
    }
}

fn applied(result: &TxnResult, undo: bool) -> StepResult {
    StepResult {
        ok: true,
        txn: Some(redact(&result.id)),
        applied: result.applied.iter().map(|p| redact(p)).collect(),
        rolled_back: result.rolled_back,
        undo,
        note: if undo {
            "the app-applied init was rolled back".into()
        } else {
            "applied as one transaction".into()
        },
        ..StepResult::default()
    }
}

/// The confirm's line about a plan: what it does, as one transaction.
fn summary(plan: &TxnPlan) -> String {
    format!("It {}; one transaction, all or nothing.", plan_summary(plan))
}

pub(crate) fn confirm_run(core: &AppCore, title: &str, message: String, label: &str) -> Result<bool, CasterError> {
    let confirm = core.confirm()?;
    let _dialog = core.confirm_slot().take()?;
    Ok(confirm.ask(&ConfirmRequest::run(title, crate::paths::plain_text(&message), label)) == Choice::Run)
}

pub fn adopt_apply(core: &AppCore, step: AdoptStepKind, lang: Option<OwnerLanguage>) -> Result<AdoptView, CasterError> {
    if matches!(step, AdoptStepKind::Checks) {
        return Err(CasterError::new(
            ErrorCode::Usage,
            "adopt_apply's step is git, init or setup",
        ));
    }
    let folder = lock(&core.adoption)
        .as_ref()
        .map(|a| a.folder.clone())
        .ok_or_else(|| CasterError::new(ErrorCode::Usage, "pick a folder first"))?;
    folder_check(core, &folder)?;
    match step {
        AdoptStepKind::Git => apply_git(core, &folder),
        _ => apply_plan(core, step, lang),
    }
}

fn apply_git(core: &AppCore, folder: &Path) -> Result<AdoptView, CasterError> {
    let lang = lock(&core.adoption).as_ref().map_or(OwnerLanguage::En, |a| a.lang);
    // Inside another repository, init's plan would succeed there: the folder needs its own repository (§11.2).
    let outer = enclosing_repository(folder);
    if outer.is_none() {
        match init_output(core, folder, lang) {
            Ok(out) => {
                {
                    let mut guard = lock(&core.adoption);
                    let a = guard.as_mut().ok_or_else(flow_closed)?;
                    a.git.state = AdoptStepState::Skipped;
                    a.git.note = "the folder became a git repository".into();
                    show_init(a, out, lang);
                }
                return continue_flow(core, folder);
            }
            Err(e) if no_repository(&e) => {}
            Err(e) => return Err(e),
        }
    }
    let message = match &outer {
        Some(outer) => format!(
            "Runs `git init` in {}. This folder is inside the repository at {}; caster needs its own repository here, so the folder gets its own git metadata. Nothing in {} changes.",
            folder.display(),
            outer.display(),
            outer.display()
        ),
        None => format!("Runs `git init` in {}. Creates git's metadata only.", folder.display()),
    };
    if !confirm_run(core, "Initialise repository", message, "Initialise")? {
        return Ok(adopt_view(core));
    }
    folder_check(core, folder)?;
    let out = run(core, CliCall::GitInit, folder)?;
    {
        let mut guard = lock(&core.adoption);
        let a = guard.as_mut().ok_or_else(flow_closed)?;
        if let Some(e) = out.error {
            a.git.state = AdoptStepState::Failed;
            a.git.result = Some(failure(e, out.exit, false));
            return Ok(a.view());
        }
        a.git.state = AdoptStepState::Done;
        a.git.note = "initialised".into();
        a.git.result = Some(StepResult {
            ok: true,
            exit: out.exit,
            note: "git repository initialised".into(),
            ..StepResult::default()
        });
        // Adopt comes next; its plan is read below. No check runs before setup (§11.3).
        a.init.state = AdoptStepState::Todo;
        a.go_to(AdoptStepKind::Init);
    }
    continue_flow(core, folder)
}

fn apply_plan(core: &AppCore, step: AdoptStepKind, lang: Option<OwnerLanguage>) -> Result<AdoptView, CasterError> {
    let (folder, shown) = {
        let guard = lock(&core.adoption);
        let a = guard.as_ref().ok_or_else(flow_closed)?;
        (a.folder.clone(), a.shown.clone())
    };
    if let Some(outer) = enclosing_repository(&folder) {
        return Err(nested_refusal(&outer));
    }
    let Some(shown) = shown.filter(|p| p.step == step) else {
        return Err(CasterError::new(
            ErrorCode::Usage,
            "read the current plan before applying it",
        ));
    };
    let lang = lang.unwrap_or(shown.lang);
    let fresh = match step {
        AdoptStepKind::Init => init_output(core, &folder, lang).map(|o| o.plan),
        _ => setup_output(core, &folder, false).map(|o| o.plan),
    }?;
    if !same_plan(&shown.raw, &fresh) {
        let mut guard = lock(&core.adoption);
        let a = guard.as_mut().ok_or_else(flow_closed)?;
        a.shown = Some(ShownPlan {
            step,
            lang,
            view: plan_view(
                step_word(step),
                &fresh,
                shown.view.preset.as_deref(),
                &shown.view.chained,
                shown.view.lfs,
            ),
            raw: fresh,
        });
        let current = a.step_mut(step);
        current.state = AdoptStepState::Refused;
        current.note = "the folder changed since you read the plan; read it again".into();
        current.result = None;
        return Ok(a.view());
    }
    let (title, label) = match step {
        AdoptStepKind::Init => ("Apply caster init", "Apply init"),
        _ => ("Run caster setup", "Run setup"),
    };
    let message = format!(
        "Runs `caster {}` in {}. {}",
        if matches!(step, AdoptStepKind::Init) {
            "init --yes"
        } else {
            "setup --yes"
        },
        folder.display(),
        summary(&fresh)
    );
    if !confirm_run(core, title, message, label)? {
        return Ok(adopt_view(core));
    }
    folder_check(core, &folder)?;
    if step == AdoptStepKind::Setup
        && let Some(a) = lock(&core.adoption).as_mut()
    {
        a.setup_ran = true;
    }
    let answer = match step {
        AdoptStepKind::Init => init_apply_output(core, &folder, lang).map(|o| (o.plan, o.result)),
        _ => setup_output(core, &folder, true).map(|o| (o.plan, o.result)),
    };
    {
        let mut guard = lock(&core.adoption);
        let a = guard.as_mut().ok_or_else(flow_closed)?;
        match answer {
            Err(e) => {
                let current = a.step_mut(step);
                current.state = AdoptStepState::Failed;
                current.result = Some(failure(e, None, false));
                current.note = "apply failed".into();
                return Ok(a.view());
            }
            Ok((applied_plan, result)) => {
                let differs = !same_plan(&shown.raw, &applied_plan);
                let Some(result) = result else {
                    let current = a.step_mut(step);
                    current.state = AdoptStepState::Failed;
                    current.result = Some(failure(
                        CasterError::new(ErrorCode::Internal, "the apply returned no transaction result"),
                        None,
                        false,
                    ));
                    return Ok(a.view());
                };
                if step == AdoptStepKind::Init {
                    a.init_txn = Some(TransactionId::new(result.id.clone())?);
                }
                let mut view = applied(&result, false);
                if differs {
                    view.note = "applied, but the apply's plan differed from the plan shown; review the result".into();
                }
                let current = a.step_mut(step);
                current.state = AdoptStepState::Done;
                current.result = Some(view);
                current.note = if differs {
                    "applied with a changed-plan warning".into()
                } else {
                    "done".into()
                };
                // The next step comes on screen: setup's plan after init, the checks after setup.
                if step == AdoptStepKind::Init {
                    a.setup.state = AdoptStepState::Todo;
                    a.go_to(AdoptStepKind::Setup);
                } else {
                    a.go_to(AdoptStepKind::Checks);
                }
            }
        }
    }
    continue_flow(core, &folder)
}

pub fn adopt_undo(core: &AppCore) -> Result<AdoptView, CasterError> {
    let (folder, txn) = {
        let guard = lock(&core.adoption);
        let a = guard
            .as_ref()
            .ok_or_else(|| CasterError::new(ErrorCode::Usage, "pick a folder first"))?;
        if a.setup_ran || matches!(a.setup.state, AdoptStepState::Done | AdoptStepState::Failed) {
            return Err(CasterError::new(
                ErrorCode::Usage,
                "Undo init is unavailable after setup",
            ));
        }
        let txn = a
            .init_txn
            .clone()
            .ok_or_else(|| CasterError::new(ErrorCode::Usage, "the app has applied no init to undo"))?;
        (a.folder.clone(), txn)
    };
    folder_check(core, &folder)?;
    if !confirm_run(
        core,
        "Undo caster init",
        format!("Rolls back only transaction {} in {}.", txn.0, folder.display()),
        "Undo init",
    )? {
        return Ok(adopt_view(core));
    }
    folder_check(core, &folder)?;
    let out = run(core, CliCall::Rollback(txn), &folder)?;
    let mut guard = lock(&core.adoption);
    let a = guard.as_mut().ok_or_else(flow_closed)?;
    if let Some(e) = out.error {
        a.init.state = AdoptStepState::Failed;
        a.init.result = Some(failure(e, out.exit, true));
        return Ok(a.view());
    }
    let rollback: RollbackOutput = serde_json::from_value(out.data)
        .map_err(|_| CasterError::new(ErrorCode::Internal, "invalid caster.rollback/1 data"))?;
    let result = rollback
        .result
        .ok_or_else(|| CasterError::new(ErrorCode::Internal, "the rollback returned no result"))?;
    a.go_to(AdoptStepKind::Init);
    a.init.state = AdoptStepState::Todo;
    a.init.result = Some(applied(&result, true));
    a.init.note = "undone; read init's plan again to reapply".into();
    a.init_txn = None;
    a.setup.state = AdoptStepState::Todo;
    a.setup.result = None;
    a.setup.note.clear();
    Ok(a.view())
}

/// "Back to projects" (§11.3): forgets the flow. Nothing on disk changes; the folder stays in the launcher's list as
/// "needs setup".
pub fn adopt_close(core: &AppCore) -> AdoptView {
    *lock(&core.adoption) = None;
    core.mode_changed();
    AdoptView::default()
}

/// Doctor in the folder, after setup: the Check step's list, and whether the project can open.
fn run_checks_after(core: &AppCore, folder: &Path) {
    {
        let mut guard = lock(&core.adoption);
        if let Some(a) = guard.as_mut().filter(|a| a.folder == folder) {
            a.busy = Some("running caster doctor…".into());
        }
    }
    let result = folder_check(core, folder).and_then(|()| crate::checks::doctor(core, folder));
    let ready = ready_to_open(core, folder);
    let mut guard = lock(&core.adoption);
    let Some(a) = guard.as_mut().filter(|a| a.folder == folder) else {
        return;
    };
    a.busy = None;
    a.ready = ready;
    match result {
        Ok(mut checks) => {
            // A fix wired to the folder (§11.3): an executor's steps live in the open project, so they stay text here.
            for c in &mut checks.checks {
                if c.button.as_deref() == Some("Executors") {
                    c.button = None;
                }
            }
            let failing = checks
                .checks
                .iter()
                .filter(|c| c.check.status == caster_contracts::adopt::CheckStatus::Fail)
                .count();
            a.checks.state = if failing > 0 {
                AdoptStepState::Failed
            } else {
                AdoptStepState::Done
            };
            a.checks.note = if failing > 0 {
                format!("{failing} of {} checks fail", checks.checks.len())
            } else {
                format!("{} checks, none fails", checks.checks.len())
            };
            a.checks.result = None;
            a.checks_view = Some(checks);
        }
        Err(e) => {
            a.checks.state = AdoptStepState::Failed;
            a.checks.result = Some(failure(e, None, false));
            a.checks.note = "checks did not run".into();
            a.checks_view = None;
        }
    }
}

/// Whether the folder is a listed project whose config loads, so "Open project" can open it.
fn ready_to_open(core: &AppCore, folder: &Path) -> bool {
    let Ok((user, _)) = crate::launcher::fresh_user(core) else {
        return false;
    };
    crate::launcher::listed_for(core, &user, folder)
        .is_some_and(|(_, repo)| crate::launcher::classify(&repo, true).state == crate::ipc::types::RowState::Ready)
}

/// The folder of the flow, or `USAGE`.
fn flow_folder(core: &AppCore) -> Result<PathBuf, CasterError> {
    lock(&core.adoption)
        .as_ref()
        .map(|a| a.folder.clone())
        .ok_or_else(|| CasterError::new(ErrorCode::Usage, "no folder is being set up"))
}

/// `setup_checks`: doctor in the folder again ("Run checks again", or Try again on the Check step), only once setup
/// is done or was found done.
pub fn setup_checks(core: &AppCore) -> Result<AdoptView, CasterError> {
    let folder = flow_folder(core)?;
    {
        let mut guard = lock(&core.adoption);
        let a = guard
            .as_mut()
            .ok_or_else(|| CasterError::new(ErrorCode::Usage, "no folder is being set up"))?;
        if !matches!(a.setup.state, AdoptStepState::Done | AdoptStepState::Skipped) {
            return Err(CasterError::new(ErrorCode::Usage, "the checks run after setup"));
        }
        a.go_to(AdoptStepKind::Checks);
        a.checks_view = None;
        a.checks.result = None;
    }
    run_checks_after(core, &folder);
    Ok(adopt_view(core))
}

/// `setup_fix`: a failing check's fix button on the Check step (§11.3), wired to the folder being set up. Review
/// init and Run setup go back to that step and read its plan; Install the hooks plans, confirms and installs in the
/// folder; Attest records the owner act for the project the folder now is. Then doctor runs again.
pub fn setup_fix(core: &AppCore, check: &str) -> Result<AdoptView, CasterError> {
    let folder = flow_folder(core)?;
    let fix = lock(&core.adoption)
        .as_ref()
        .and_then(|a| a.checks_view.as_ref())
        .and_then(|v| v.checks.iter().find(|c| c.check.id == check))
        .filter(|c| c.button.is_some())
        .and_then(|c| c.check.fix.clone())
        .ok_or_else(|| CasterError::new(ErrorCode::Usage, "this check has no fix button in the last run"))?;
    folder_check(core, &folder)?;
    match crate::checks::fix_kind(&fix) {
        Some(crate::checks::FixKind::Init) => {
            if let Some(a) = lock(&core.adoption).as_mut() {
                a.init.state = AdoptStepState::Todo;
                a.go_to(AdoptStepKind::Init);
            }
            continue_flow(core, &folder)
        }
        Some(crate::checks::FixKind::Setup) => {
            if let Some(a) = lock(&core.adoption).as_mut() {
                a.setup.state = AdoptStepState::Todo;
                a.go_to(AdoptStepKind::Setup);
            }
            continue_flow(core, &folder)
        }
        Some(crate::checks::FixKind::Gate) => {
            if crate::checks::gate_fix(core, &folder, &|| folder_check(core, &folder))? {
                setup_checks(core)
            } else {
                Ok(adopt_view(core))
            }
        }
        Some(crate::checks::FixKind::Attest) => {
            let ctx = crate::checks::folder_ctx(core, &folder)?;
            if crate::checks::attest_fix(core, &ctx, &folder)? {
                setup_checks(core)
            } else {
                Ok(adopt_view(core))
            }
        }
        _ => Err(CasterError::new(
            ErrorCode::Usage,
            "this fix has no button in the setup flow",
        )),
    }
}

/// `setup_open` ("Open project"): the folder, now a listed project whose config loads, becomes the open project.
pub fn setup_open(core: &AppCore) -> Result<crate::ipc::types::AppMode, CasterError> {
    let folder = flow_folder(core)?;
    let (user, _) = crate::launcher::fresh_user(core)?;
    let (id, repo) = crate::launcher::listed_for(core, &user, &folder).ok_or_else(|| {
        CasterError::new(
            ErrorCode::Usage,
            "the folder is not set up on this machine yet: run setup first",
        )
    })?;
    crate::launcher::open_project(core, &user, &id, &repo)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn child_command_drops_git_redirects() {
        let vars = [("CASTER_X".to_string(), std::ffi::OsString::from("1"))];
        let cmd = child_command("git", &["init".into()], Path::new("."), &vars, &["EXTRA".into()]);
        let envs: Vec<(String, Option<String>)> = cmd
            .get_envs()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.map(|v| v.to_string_lossy().into_owned()),
                )
            })
            .collect();
        for k in GIT_REDIRECTS.iter().copied().chain(["EXTRA"]) {
            assert!(envs.contains(&(k.to_string(), None)), "{k} is not removed: {envs:?}");
        }
        assert!(envs.contains(&("CASTER_X".to_string(), Some("1".to_string()))));
    }
}
