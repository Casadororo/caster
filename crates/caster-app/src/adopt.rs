//! Adoption through fixed CLI argument lists (docs/design/app.md §10.3 to §10.5). The picked folder and the init
//! transaction ID stay in Rust; every CLI string is redacted when converted to an IPC view.
//!
//! E5a (docs/design/engine.md §10) adds three owner acts to the setup flow: Adopt with the owner's gate command
//! ([`GateCommand`], one argv element `--verify=<text>`), Commit the adoption (`caster adopt commit`), and the
//! optional Private origin (`git remote add -- <git.remote> <address>` of a checked [`RemoteAddress`], then Attest…).
//! Each runs the owner check before its native confirm and again after it.

use crate::confirm::{Choice, ConfirmRequest};
use crate::ipc::types::{
    AdoptStep, AdoptStepKind, AdoptStepState, AdoptView, ChecksView, CommitView, DiffLine, FolderView, LineKind,
    OriginView, OwnerLanguage, PlanFile, PlanView, StepResult,
};
use crate::projects::lock;
use crate::state::AppCore;
use caster_contracts::adopt::{
    AdoptCommitOutput, InitOutput, RollbackOutput, SetupOutput, TxnAction, TxnPlan, TxnResult,
};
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

/// The gate command the owner typed for `gate.verify` on the Adopt step (E5a, app.md §3.4 input rules): one line of 1
/// to [`GateCommand::MAX`] characters with no control, invisible or bidi character ([`invisible`]), not starting with
/// `-`, and no secret. It reaches the CLI as one argv element, `--verify=<text>`, and the confirm shows it verbatim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GateCommand(String);

/// A character that hides or reorders what a dialog shows: a control character, the zero-width and direction marks
/// (U+200B-U+200F), the line and paragraph separators and the bidi embeddings and overrides (U+2028-U+202E), the
/// word joiner, invisible operators and bidi isolates (U+2060-U+2069), and the byte order mark (U+FEFF).
pub fn invisible(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{200B}'..='\u{200F}' | '\u{2028}'..='\u{202E}' | '\u{2060}'..='\u{2069}' | '\u{FEFF}')
}

impl GateCommand {
    /// The longest gate command.
    pub const MAX: usize = 1000;

    /// The owner's text, trimmed and checked; `USAGE` (or `SECRET_DETECTED`) naming the problem.
    pub fn new(text: &str) -> Result<Self, CasterError> {
        let t = text.trim();
        let refuse = |why: &str| Err(CasterError::new(ErrorCode::Usage, format!("the gate command {why}")));
        if t.is_empty() {
            return refuse("is empty");
        }
        if t.chars().count() > Self::MAX {
            return refuse("is longer than 1000 characters");
        }
        if t.chars().any(invisible) {
            return refuse("must be one line, with no control, invisible or direction character");
        }
        if t.starts_with('-') {
            return refuse("starts with '-'");
        }
        caster_formats::secrets::guard(t)?;
        Ok(Self(t.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The private origin's address the owner typed on the Private origin step (E5a, app.md §3.4 input rules): 1 to
/// [`RemoteAddress::MAX`] printable ASCII characters (no space), not starting with `-`, in one of three forms:
/// `https://host[:port]/path` (no user part, so no token lands in `.git/config`), `ssh://[user@]host[:port]/path` or
/// the scp-like `user@host:path`. No password (`user:pass@`), no `file:` URL or local path, and never `::` anywhere:
/// git's transport helpers (`ext::`) run commands. No secret either. Git gets it after `--`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteAddress(String);

/// A host name: letters, digits, `.` and `-`, starting with a letter or digit.
fn host_ok(h: &str) -> bool {
    h.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && h.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
}

/// A user name of an address: letters, digits, `.`, `_` and `-`, starting with a letter, a digit or `_`.
fn user_ok(u: &str) -> bool {
    u.chars().next().is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
        && u.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// The part of a URL after its scheme: `[user@]host[:port]/path`, the user only when `user` is allowed.
fn url_rest_ok(rest: &str, user: bool) -> bool {
    let Some((authority, path)) = rest.split_once('/') else {
        return false;
    };
    let host_port = match authority.rsplit_once('@') {
        Some((u, h)) => {
            if !user || !user_ok(u) {
                return false;
            }
            h
        }
        None => authority,
    };
    let host = match host_port.split_once(':') {
        Some((h, port)) => {
            if port.is_empty() || port.len() > 5 || !port.chars().all(|c| c.is_ascii_digit()) {
                return false;
            }
            h
        }
        None => host_port,
    };
    host_ok(host) && !path.is_empty()
}

impl RemoteAddress {
    /// The longest address.
    pub const MAX: usize = 300;

    /// The owner's text, trimmed and checked; `USAGE` (or `SECRET_DETECTED`) naming the problem.
    pub fn new(text: &str) -> Result<Self, CasterError> {
        let t = text.trim();
        let refuse = |why: &str| Err(CasterError::new(ErrorCode::Usage, format!("the remote address {why}")));
        if t.is_empty() {
            return refuse("is empty");
        }
        if t.chars().count() > Self::MAX {
            return refuse("is longer than 300 characters");
        }
        if t.starts_with('-') {
            return refuse("starts with '-'");
        }
        if t.contains("::") {
            return refuse("holds '::': git's transport helpers (such as ext::) run commands");
        }
        if !t.chars().all(|c| c.is_ascii_graphic()) {
            return refuse("holds a space, a control character or a character outside printable ASCII");
        }
        let lower = t.to_ascii_lowercase();
        if lower.starts_with("file:") {
            return refuse("is a local file URL: give the address of a private remote");
        }
        let local = t.starts_with(['/', '\\', '.', '~'])
            || t.as_bytes().get(1) == Some(&b':') && t.as_bytes()[0].is_ascii_alphabetic();
        if local {
            return refuse("is a local path: give the address of a private remote");
        }
        let (scheme_form, rest) = match lower.split_once("://") {
            Some((scheme, _)) => (Some(scheme.to_string()), &t[scheme.len() + 3..]),
            None => (None, t),
        };
        let userinfo = rest.split('/').next().unwrap_or_default();
        if userinfo.rsplit_once('@').is_some_and(|(u, _)| u.contains(':')) {
            return refuse("holds a password (user:password@): use a credential helper or an SSH key instead");
        }
        let ok = match scheme_form.as_deref() {
            // No user part: a user (or a token in its place) would be written to `.git/config`.
            Some("https") => url_rest_ok(rest, false),
            Some("ssh") => url_rest_ok(rest, true),
            Some(_) => false,
            // scp-like `user@host:path`.
            None => match rest.split_once(':') {
                Some((left, path)) => {
                    !path.is_empty()
                        && !left.contains('/')
                        && left.split_once('@').is_some_and(|(u, h)| user_ok(u) && host_ok(h))
                }
                None => false,
            },
        };
        if !ok {
            return refuse("is not https://host/path (no user part), ssh://[user@]host[:port]/path or user@host:path");
        }
        caster_formats::secrets::guard(t)?;
        Ok(Self(t.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A remote's name as `git.remote` holds it, checked before it reaches git: letters, digits, `.`, `_` and `-`, at
/// most 64, not starting with `-` or `.`.
pub fn remote_name(name: &str) -> Result<String, CasterError> {
    let n = name.trim();
    let ok = !n.is_empty()
        && n.len() <= 64
        && !n.starts_with(['-', '.'])
        && n.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    if ok {
        Ok(n.to_string())
    } else {
        Err(CasterError::new(
            ErrorCode::ConfigInvalid,
            "git.remote in caster.toml is not a plain remote name",
        ))
    }
}

/// Every process call the app's adoption and check fixes can make. No webview string becomes a free argument: the
/// owner's gate command and remote address are checked texts ([`GateCommand`], [`RemoteAddress`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CliCall {
    GitInit,
    /// `init --plan`, with the owner's gate command when they typed one.
    InitPlan(OwnerLanguage, Option<GateCommand>),
    /// `init --yes`, with the owner's gate command when they typed one.
    InitApply(OwnerLanguage, Option<GateCommand>),
    SetupPlan,
    SetupApply,
    Rollback(TransactionId),
    Doctor,
    GateInstallPlan,
    GateInstall,
    /// `uninstall --scope machine --plan`: what Remove from list takes away (§11.4).
    UninstallMachinePlan,
    /// `uninstall --scope machine --yes`: the inverse of setup; the project's files are untouched.
    UninstallMachine,
    /// `adopt commit --plan`: the paths and the subject of the adoption's commit (E5a).
    AdoptCommitPlan,
    /// `adopt commit`: the adoption's one commit on the integration branch, through the gate (E5a).
    AdoptCommit,
    /// `git remote add -- <remote> <address>`: the private origin (E5a). The remote's name is the folder's
    /// `git.remote`, read in Rust.
    RemoteAdd {
        remote: String,
        address: RemoteAddress,
    },
}

impl CliCall {
    pub fn argv(&self) -> Vec<String> {
        let lang = |l: &OwnerLanguage| match l {
            OwnerLanguage::En => vec!["--lang".into(), "en".into()],
            OwnerLanguage::PtBr => vec!["--lang".into(), "pt-BR".into()],
        };
        // The owner's gate command is one argv element, never split.
        let verify = |v: &Option<GateCommand>| v.iter().map(|v| format!("--verify={}", v.0)).collect::<Vec<_>>();
        match self {
            CliCall::GitInit => vec!["init".into()],
            CliCall::InitPlan(l, v) => ["init", "--plan", "--json"]
                .into_iter()
                .map(str::to_string)
                .chain(lang(l))
                .chain(verify(v))
                .collect(),
            CliCall::InitApply(l, v) => ["init", "--yes", "--json"]
                .into_iter()
                .map(str::to_string)
                .chain(lang(l))
                .chain(verify(v))
                .collect(),
            CliCall::SetupPlan => vec!["setup".into(), "--plan".into(), "--json".into()],
            CliCall::SetupApply => vec!["setup".into(), "--yes".into(), "--json".into()],
            CliCall::Rollback(txn) => vec!["rollback".into(), txn.0.clone(), "--yes".into(), "--json".into()],
            CliCall::Doctor => vec!["doctor".into(), "--json".into()],
            CliCall::GateInstallPlan => vec!["gate".into(), "install".into(), "--plan".into(), "--json".into()],
            CliCall::GateInstall => vec!["gate".into(), "install".into(), "--json".into()],
            CliCall::UninstallMachinePlan => words(&["uninstall", "--scope", "machine", "--plan", "--json"]),
            CliCall::UninstallMachine => words(&["uninstall", "--scope", "machine", "--yes", "--json"]),
            CliCall::AdoptCommitPlan => words(&["adopt", "commit", "--plan", "--json"]),
            CliCall::AdoptCommit => words(&["adopt", "commit", "--json"]),
            CliCall::RemoteAdd { remote, address } => vec![
                "remote".into(),
                "add".into(),
                "--".into(),
                remote.clone(),
                address.0.clone(),
            ],
        }
    }

    /// Whether the call runs `git` rather than `caster`.
    pub fn is_git(&self) -> bool {
        matches!(self, CliCall::GitInit | CliCall::RemoteAdd { .. })
    }

    /// The whole argument list after the program: [`CliCall::argv`], then `--config <file>` when the app runs on a
    /// user config other than the default one (§11.5), so the CLI writes and reads the file the app watches. A git
    /// call takes no caster flag.
    pub fn args(&self, config: Option<&Path>) -> Vec<String> {
        let mut args = self.argv();
        if let Some(file) = config.filter(|_| !self.is_git()) {
            args.push("--config".into());
            args.push(crate::paths::plain(file).to_string_lossy().into_owned());
        }
        args
    }

    fn timeout(&self) -> Duration {
        Duration::from_secs(match self {
            CliCall::GitInit | CliCall::RemoteAdd { .. } => 30,
            CliCall::InitPlan(..) | CliCall::SetupPlan | CliCall::Rollback(_) => 60,
            CliCall::Doctor => 180,
            CliCall::InitApply(..) | CliCall::GateInstall => 120,
            CliCall::SetupApply => 300,
            CliCall::GateInstallPlan | CliCall::UninstallMachinePlan | CliCall::AdoptCommitPlan => 60,
            CliCall::UninstallMachine => 300,
            // The commit runs the project's gate, which may build and test the project.
            CliCall::AdoptCommit => 45 * 60,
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

/// Variables that point git at another repository or inject config. No child the app starts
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
        let git = call.is_git();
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
    /// "Commit the adoption" (E5a).
    commit: AdoptStep,
    /// "Private origin" (E5a, optional).
    origin: AdoptStep,
    /// The step on screen.
    current: AdoptStepKind,
    shown: Option<ShownPlan>,
    checks_view: Option<ChecksView>,
    /// The gate command the owner typed on the Adopt step; init's plans are read with it (E5a).
    verify: Option<GateCommand>,
    /// The commit's plan, or the commit made.
    commit_view: Option<CommitView>,
    /// The folder's remote, read when the Private origin step comes on screen.
    origin_view: Option<OriginView>,
    /// The folder is a listed project whose config loads (computed after the checks).
    listed: bool,
    init_txn: Option<TransactionId>,
    /// Set once setup's apply has been called for this folder, whatever its outcome: Undo init stays blocked even
    /// after a later setup plan resets the step.
    setup_ran: bool,
    lang: OwnerLanguage,
    busy: Option<String>,
    /// "Open project" is offered: [`Adoption::listed`], and the commit is done or had nothing to commit.
    ready: bool,
}

#[derive(Clone)]
struct ShownPlan {
    step: AdoptStepKind,
    lang: OwnerLanguage,
    /// The owner's gate command the plan was read with (init only).
    verify: Option<GateCommand>,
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
            commit: step(AdoptStepKind::Commit),
            origin: step(AdoptStepKind::Origin),
            current: AdoptStepKind::Git,
            shown: None,
            checks_view: None,
            verify: None,
            commit_view: None,
            origin_view: None,
            listed: false,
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
                self.commit.clone(),
                self.origin.clone(),
            ],
            plan: self.shown.as_ref().map(|p| p.view.clone()),
            checks: self.checks_view.clone(),
            busy: self.busy.clone(),
            current: Some(self.current),
            lang: self.lang,
            ready: self.ready,
            listed: self.listed,
            commit: self.commit_view.clone(),
            origin: self.origin_view.clone(),
        }
    }

    fn step_mut(&mut self, step: AdoptStepKind) -> &mut AdoptStep {
        match step {
            AdoptStepKind::Git => &mut self.git,
            AdoptStepKind::Init => &mut self.init,
            AdoptStepKind::Setup => &mut self.setup,
            AdoptStepKind::Commit => &mut self.commit,
            AdoptStepKind::Origin => &mut self.origin,
            _ => &mut self.checks,
        }
    }

    /// Puts `step` on screen. Going back to a step before the checks drops the last checks (they run again after
    /// setup) and the commit's plan; the Commit and Private origin steps keep them.
    fn go_to(&mut self, step: AdoptStepKind) {
        self.current = step;
        self.shown = None;
        if matches!(step, AdoptStepKind::Git | AdoptStepKind::Init | AdoptStepKind::Setup) {
            self.checks_view = None;
            self.checks.state = AdoptStepState::Todo;
            self.checks.note.clear();
            self.checks.result = None;
            self.listed = false;
            self.ready = false;
            self.commit_view = None;
        }
    }

    /// Whether the adoption's commit is done or had nothing to commit (E5a).
    fn committed(&self) -> bool {
        matches!(self.commit.state, AdoptStepState::Done | AdoptStepState::Skipped)
    }

    /// "Open project" waits for the commit (E5a); Private origin is optional.
    fn refresh_ready(&mut self) {
        self.ready = self.listed && self.committed();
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

fn init_output(
    core: &AppCore,
    folder: &Path,
    lang: OwnerLanguage,
    verify: Option<GateCommand>,
) -> Result<InitOutput, CasterError> {
    let out = run(core, CliCall::InitPlan(lang, verify), folder)?;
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

fn init_apply_output(
    core: &AppCore,
    folder: &Path,
    lang: OwnerLanguage,
    verify: Option<GateCommand>,
) -> Result<InitOutput, CasterError> {
    let out = run(core, CliCall::InitApply(lang, verify), folder)?;
    if let Some(e) = out.error {
        return Err(redact_error(e));
    }
    serde_json::from_value(out.data).map_err(|_| CasterError::new(ErrorCode::Internal, "invalid caster.init/1 data"))
}

/// Init's plan as the Adopt step shows it: the plan, with the gate command it writes.
fn init_view(out: &InitOutput, typed: Option<&GateCommand>) -> PlanView {
    let mut view = plan_view("init", &out.plan, Some(&out.preset), &out.chained, out.lfs);
    view.verify = shown_verify(out, typed);
    view.bootstrap = out.bootstrap;
    view
}

/// The gate command init's plan shows: the owner's as typed (checked, with no secret), else the CLI's (the preset's
/// or the bootstrap), redacted like every CLI text.
fn shown_verify(out: &InitOutput, typed: Option<&GateCommand>) -> Option<String> {
    match typed {
        Some(t) => Some(t.as_str().to_string()),
        None => Some(redact(&out.verify)).filter(|v| !v.is_empty()),
    }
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
            verify: a.verify.clone(),
            view: init_view(&out, a.verify.as_ref()),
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
            verify: None,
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
    for step in [
        &mut a.git,
        &mut a.init,
        &mut a.setup,
        &mut a.checks,
        &mut a.commit,
        &mut a.origin,
    ] {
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
    match init_output(core, &folder, lang, None) {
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
                AdoptStepKind::Commit if a.commit_view.is_none() && a.commit.state == AdoptStepState::Todo => {
                    Some(AdoptStepKind::Commit)
                }
                AdoptStepKind::Origin if a.origin_view.is_none() => Some(AdoptStepKind::Origin),
                _ => None,
            }
        };
        match next {
            Some(AdoptStepKind::Checks) => run_checks_after(core, folder),
            Some(AdoptStepKind::Origin) => read_origin(core, folder),
            Some(step) => {
                adopt_plan(core, step, None)?;
            }
            None => break,
        }
    }
    Ok(adopt_view(core))
}

pub fn adopt_plan(core: &AppCore, step: AdoptStepKind, lang: Option<OwnerLanguage>) -> Result<AdoptView, CasterError> {
    adopt_plan_with(core, step, lang, None)
}

/// `adopt_plan`: reads the init, setup or commit plan without writing. `verify` is the owner's gate command, for the
/// Adopt step only: init's plan is read with it, and so are the later ones of this flow.
pub fn adopt_plan_with(
    core: &AppCore,
    step: AdoptStepKind,
    lang: Option<OwnerLanguage>,
    verify: Option<&str>,
) -> Result<AdoptView, CasterError> {
    if matches!(step, AdoptStepKind::Git | AdoptStepKind::Checks | AdoptStepKind::Origin) {
        return Err(CasterError::new(
            ErrorCode::Usage,
            "adopt_plan's step is init, setup or commit",
        ));
    }
    if verify.is_some() && step != AdoptStepKind::Init {
        return Err(CasterError::new(
            ErrorCode::Usage,
            "a gate command goes with the Adopt step only",
        ));
    }
    let verify = verify.map(GateCommand::new).transpose()?;
    let folder = lock(&core.adoption)
        .as_ref()
        .map(|a| a.folder.clone())
        .ok_or_else(|| CasterError::new(ErrorCode::Usage, "pick a folder first"))?;
    folder_check(core, &folder)?;
    if let Some(outer) = enclosing_repository(&folder) {
        return Err(nested_refusal(&outer));
    }
    if step == AdoptStepKind::Commit {
        return plan_commit(core, &folder);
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
        if step == AdoptStepKind::Init && verify.is_some() {
            a.verify = verify;
        }
        (lang.unwrap_or(a.lang), a.verify.clone())
    };
    let (lang, verify) = lang;
    let init = (step == AdoptStepKind::Init).then(|| init_output(core, &folder, lang, verify));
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
        AdoptStepKind::Commit => "commit",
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
        verify: None,
        bootstrap: false,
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
    confirm_typed(core, title, message, "", label)
}

/// A run confirm whose `typed` tail is the owner's own text (a gate command or an address), shown exactly as typed:
/// only the app's own part, which names paths, goes through [`crate::paths::plain_text`].
fn confirm_typed(core: &AppCore, title: &str, message: String, typed: &str, label: &str) -> Result<bool, CasterError> {
    let confirm = core.confirm()?;
    let _dialog = core.confirm_slot().take()?;
    let text = format!("{}{typed}", crate::paths::plain_text(&message));
    Ok(confirm.ask(&ConfirmRequest::run(title, text, label)) == Choice::Run)
}

pub fn adopt_apply(core: &AppCore, step: AdoptStepKind, lang: Option<OwnerLanguage>) -> Result<AdoptView, CasterError> {
    adopt_apply_with(core, step, lang, None, None)
}

/// `adopt_apply`: the step on screen, after the owner check and a native confirm. `verify` (the owner's gate command)
/// goes with the Adopt step only and `origin` (the private origin's address) with the Private origin step only; each
/// is checked before anything else runs.
pub fn adopt_apply_with(
    core: &AppCore,
    step: AdoptStepKind,
    lang: Option<OwnerLanguage>,
    verify: Option<&str>,
    origin: Option<&str>,
) -> Result<AdoptView, CasterError> {
    if matches!(step, AdoptStepKind::Checks) {
        return Err(CasterError::new(
            ErrorCode::Usage,
            "adopt_apply's step is git, init, setup, commit or origin",
        ));
    }
    if verify.is_some() && step != AdoptStepKind::Init {
        return Err(CasterError::new(
            ErrorCode::Usage,
            "a gate command goes with the Adopt step only",
        ));
    }
    if origin.is_some() && step != AdoptStepKind::Origin {
        return Err(CasterError::new(
            ErrorCode::Usage,
            "a remote address goes with the Private origin step only",
        ));
    }
    let verify = verify.map(GateCommand::new).transpose()?;
    let origin = origin.map(RemoteAddress::new).transpose()?;
    let folder = lock(&core.adoption)
        .as_ref()
        .map(|a| a.folder.clone())
        .ok_or_else(|| CasterError::new(ErrorCode::Usage, "pick a folder first"))?;
    folder_check(core, &folder)?;
    match step {
        AdoptStepKind::Git => apply_git(core, &folder),
        AdoptStepKind::Commit => apply_commit(core, &folder),
        AdoptStepKind::Origin => apply_origin(core, &folder, origin),
        _ => apply_plan(core, step, lang, verify),
    }
}

fn apply_git(core: &AppCore, folder: &Path) -> Result<AdoptView, CasterError> {
    let lang = lock(&core.adoption).as_ref().map_or(OwnerLanguage::En, |a| a.lang);
    // Inside another repository, init's plan would succeed there: the folder needs its own repository (§11.2).
    let outer = enclosing_repository(folder);
    if outer.is_none() {
        match init_output(core, folder, lang, None) {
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

fn apply_plan(
    core: &AppCore,
    step: AdoptStepKind,
    lang: Option<OwnerLanguage>,
    verify: Option<GateCommand>,
) -> Result<AdoptView, CasterError> {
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
    // The gate command of the plan the owner read, or the one they typed since: init's plan is read again with it.
    let verify = if step == AdoptStepKind::Init {
        verify.or_else(|| shown.verify.clone())
    } else {
        None
    };
    let new_verify = verify != shown.verify;
    // The fresh plan keeps the preset, chain and LFS lines the owner read; init's carries its gate command.
    let (fresh, fresh_verify) = match step {
        AdoptStepKind::Init => init_output(core, &folder, lang, verify.clone()).map(|o| {
            let shown = shown_verify(&o, verify.as_ref());
            (o.plan, Some((shown, o.bootstrap)))
        }),
        _ => setup_output(core, &folder, false).map(|o| (o.plan, None)),
    }?;
    if new_verify || !same_plan(&shown.raw, &fresh) {
        let mut guard = lock(&core.adoption);
        let a = guard.as_mut().ok_or_else(flow_closed)?;
        let mut view = plan_view(
            step_word(step),
            &fresh,
            shown.view.preset.as_deref(),
            &shown.view.chained,
            shown.view.lfs,
        );
        if let Some((verify, bootstrap)) = fresh_verify {
            view.verify = verify;
            view.bootstrap = bootstrap;
        }
        if new_verify {
            a.verify = verify.clone();
        }
        a.shown = Some(ShownPlan {
            step,
            lang,
            verify,
            view,
            raw: fresh,
        });
        let current = a.step_mut(step);
        if new_verify {
            current.state = AdoptStepState::Todo;
            current.note = "the plan with your gate command: read it, then Apply… again".into();
        } else {
            current.state = AdoptStepState::Refused;
            current.note = "the folder changed since you read the plan; read it again".into();
        }
        current.result = None;
        return Ok(a.view());
    }
    let (title, label) = match step {
        AdoptStepKind::Init => ("Apply caster init", "Apply init"),
        _ => ("Run caster setup", "Run setup"),
    };
    let mut message = format!(
        "Runs `caster {}` in {}. {}",
        if matches!(step, AdoptStepKind::Init) {
            "init --yes"
        } else {
            "setup --yes"
        },
        folder.display(),
        summary(&fresh)
    );
    // The gate command, verbatim when the owner typed it: every commit runs it through the pre-commit hook.
    let mut typed = "";
    if step == AdoptStepKind::Init {
        match (&verify, shown.view.verify.as_deref()) {
            (Some(v), _) => {
                message.push_str("\n\nThe gate command you typed, written to gate.verify:\n");
                typed = v.as_str();
            }
            (None, Some(v)) if shown.view.bootstrap => message.push_str(&format!(
                "\n\nThe gate command is the bootstrap, which passes until you set gate.verify in caster.toml:\n{v}"
            )),
            (None, Some(v)) => message.push_str(&format!("\n\nThe gate command (gate.verify):\n{v}")),
            (None, None) => {}
        }
    }
    if !confirm_typed(core, title, message, typed, label)? {
        return Ok(adopt_view(core));
    }
    folder_check(core, &folder)?;
    if step == AdoptStepKind::Setup
        && let Some(a) = lock(&core.adoption).as_mut()
    {
        a.setup_ran = true;
    }
    let answer = match step {
        AdoptStepKind::Init => init_apply_output(core, &folder, lang, verify).map(|o| (o.plan, o.result)),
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
                // The next step comes on screen: setup's plan after init, the checks after setup. A fresh init has
                // files to commit again.
                if step == AdoptStepKind::Init {
                    a.setup.state = AdoptStepState::Todo;
                    if a.project.is_none() {
                        a.commit.state = AdoptStepState::Todo;
                        a.commit.note.clear();
                        a.commit.result = None;
                    }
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
    let listed = listed_and_loads(core, folder);
    let mut guard = lock(&core.adoption);
    let Some(a) = guard.as_mut().filter(|a| a.folder == folder) else {
        return;
    };
    a.busy = None;
    a.listed = listed;
    a.refresh_ready();
    match result {
        Ok(checks) => {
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

/// Whether the folder is a listed project whose config loads: the steps after the checks can run, and "Open project"
/// can open it once the adoption's commit is done or had nothing to commit ([`Adoption::refresh_ready`]).
fn listed_and_loads(core: &AppCore, folder: &Path) -> bool {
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
    // The engine refuses to start on a branch with no commits: Open project waits for the adoption's commit (E5a).
    let committed = lock(&core.adoption).as_ref().is_some_and(Adoption::committed);
    if !committed {
        return Err(CasterError::new(
            ErrorCode::Usage,
            "commit the adoption first: Open project waits for its commit",
        ));
    }
    let (user, _) = crate::launcher::fresh_user(core)?;
    let (id, repo) = crate::launcher::listed_for(core, &user, &folder).ok_or_else(|| {
        CasterError::new(
            ErrorCode::Usage,
            "the folder is not set up on this machine yet: run setup first",
        )
    })?;
    crate::launcher::open_project(core, &user, &id, &repo)
}

// ---------------------------------------------------------------------------------------------------------------
// E5a: Commit the adoption and Private origin (docs/design/engine.md §10).

/// The owner check of an act on the folder the setup flow made a project (`owner::act_refusal` on the app's
/// context there, as `acts::run` does): before the native confirm, and again after it. `OWNER_ONLY` with the reasons.
fn owner_gate(core: &AppCore, folder: &Path) -> Result<caster_op::Ctx, CasterError> {
    let ctx = crate::checks::folder_ctx(core, folder)?;
    let facts = core.recheck_owner();
    match owner::act_refusal(&facts, &ctx) {
        Some(why) => Err(owner::refused(&why)),
        None => Ok(ctx),
    }
}

/// `caster adopt commit [--plan]` in the folder.
fn commit_output(core: &AppCore, folder: &Path, apply: bool) -> Result<AdoptCommitOutput, CasterError> {
    let call = if apply {
        CliCall::AdoptCommit
    } else {
        CliCall::AdoptCommitPlan
    };
    let out = run(core, call, folder)?;
    if let Some(e) = out.error {
        return Err(redact_error(e));
    }
    serde_json::from_value(out.data)
        .map_err(|_| CasterError::new(ErrorCode::Internal, "invalid caster.adopt.commit/1 data"))
}

/// The commit as the Commit step shows it: every CLI text redacted.
fn commit_view(out: &AdoptCommitOutput) -> CommitView {
    CommitView {
        branch: redact(&out.branch),
        subject: redact(&out.subject),
        paths: out.paths.iter().map(|p| redact(p)).collect(),
        sha: Some(out.sha.chars().take(7).collect::<String>()).filter(|s| !s.is_empty()),
    }
}

/// The Commit step found nothing to commit: it is skipped and the Private origin step comes next.
fn nothing_to_commit(a: &mut Adoption) {
    skip_commit(a, "nothing to commit: the adoption's files are committed");
}

/// The Commit step is skipped for `why`, and the Private origin step comes next.
fn skip_commit(a: &mut Adoption, why: &str) {
    a.commit.state = AdoptStepState::Skipped;
    a.commit.note = why.into();
    a.commit.result = None;
    a.commit_view = None;
    a.refresh_ready();
    a.origin_view = None;
    a.go_to(AdoptStepKind::Origin);
}

/// `adopt commit`'s answer when this machine has no record of `caster init` for the folder: `NOT_FOUND` with the
/// `caster init` remedy.
fn no_init_record(e: &CasterError) -> bool {
    e.code == ErrorCode::NotFound
        && e.remediation
            .as_ref()
            .and_then(|r| r.command.as_deref())
            .is_some_and(|c| c.trim() == "caster init")
}

/// The Commit step's plan (`caster adopt commit --plan`): its paths and subject, read after the checks found the
/// folder a listed project. Nothing to commit skips the step, and so does a folder init never ran in here.
fn plan_commit(core: &AppCore, folder: &Path) -> Result<AdoptView, CasterError> {
    {
        let mut guard = lock(&core.adoption);
        let a = guard.as_mut().filter(|a| a.folder == folder).ok_or_else(flow_closed)?;
        if !a.listed {
            return Err(CasterError::new(
                ErrorCode::Usage,
                "the commit comes after the checks: the folder is not set up on this machine yet",
            ));
        }
        if a.busy.is_some() {
            return Err(CasterError::new(ErrorCode::LockTimeout, "another step is running"));
        }
        a.busy = Some("running caster adopt commit --plan…".into());
    }
    let out = commit_output(core, folder, false);
    let follow = {
        let mut guard = lock(&core.adoption);
        let Some(a) = guard.as_mut().filter(|a| a.folder == folder) else {
            return Ok(adopt_view_locked(&guard));
        };
        a.busy = None;
        a.current = AdoptStepKind::Commit;
        a.shown = None;
        match out {
            Ok(o) if o.paths.is_empty() => nothing_to_commit(a),
            // A project cloned with its caster.toml has no init record on this machine: init wrote nothing here, so
            // there is nothing to commit, and Open project does not wait on it.
            Err(e) if no_init_record(&e) => skip_commit(
                a,
                "nothing to commit: caster init did not run on this machine (the project came with its caster.toml)",
            ),
            Ok(o) => {
                a.commit.state = AdoptStepState::Todo;
                a.commit.note = format!(
                    "{} file{} to commit",
                    o.paths.len(),
                    if o.paths.len() == 1 { "" } else { "s" }
                );
                a.commit.result = None;
                a.commit_view = Some(commit_view(&o));
            }
            Err(e) => {
                a.commit.state = AdoptStepState::Failed;
                a.commit.result = Some(failure(e, None, false));
                a.commit_view = None;
            }
        }
        a.current != AdoptStepKind::Commit
    };
    if follow {
        return continue_flow(core, folder);
    }
    Ok(adopt_view(core))
}

/// "Commit…": the owner check, the plan read again and compared, a native confirm, the owner check again, then
/// `caster adopt commit`, which commits through the project's gate.
fn apply_commit(core: &AppCore, folder: &Path) -> Result<AdoptView, CasterError> {
    let shown = {
        let guard = lock(&core.adoption);
        let a = guard.as_ref().ok_or_else(flow_closed)?;
        if !a.listed {
            return Err(CasterError::new(
                ErrorCode::Usage,
                "the commit comes after the checks: the folder is not set up on this machine yet",
            ));
        }
        a.commit_view
            .clone()
            .filter(|_| a.current == AdoptStepKind::Commit)
            .ok_or_else(|| CasterError::new(ErrorCode::Usage, "read the commit's plan before committing"))?
    };
    let ctx = owner_gate(core, folder)?;
    // The project's gate as caster.toml holds it: verbatim, except that a secret in it is redacted.
    let gate = caster_formats::secrets::redact(&caster_adopt::verify_command(&ctx.project()?.config.gate.verify));
    let fresh = commit_output(core, folder, false)?;
    let fresh_view = commit_view(&fresh);
    {
        let mut guard = lock(&core.adoption);
        let a = guard.as_mut().ok_or_else(flow_closed)?;
        if fresh.paths.is_empty() {
            nothing_to_commit(a);
            drop(guard);
            return continue_flow(core, folder);
        }
        if fresh_view.paths != shown.paths || fresh_view.subject != shown.subject {
            a.commit_view = Some(fresh_view);
            a.commit.state = AdoptStepState::Refused;
            a.commit.note = "the folder changed since you read the plan; read it again".into();
            a.commit.result = None;
            return Ok(a.view());
        }
    }
    let n = fresh_view.paths.len();
    let message = format!(
        "Runs `caster adopt commit` in {}: one commit on {}, \"{}\", of the {n} file{} caster init wrote. The pre-commit \
         hook runs the project's gate first; a failing gate refuses the commit. Nothing is pushed.\n\nThe gate command \
         that runs (gate.verify):\n",
        folder.display(),
        fresh_view.branch,
        fresh_view.subject,
        if n == 1 { "" } else { "s" },
    );
    if !confirm_typed(core, "Commit the adoption", message, &gate, "Commit")? {
        return Ok(adopt_view(core));
    }
    owner_gate(core, folder)?;
    let answer = commit_output(core, folder, true);
    {
        let mut guard = lock(&core.adoption);
        let a = guard.as_mut().ok_or_else(flow_closed)?;
        match answer {
            Ok(o) if o.committed => {
                let view = commit_view(&o);
                a.commit.state = AdoptStepState::Done;
                a.commit.note = format!("committed {} on {}", view.sha.clone().unwrap_or_default(), view.branch);
                a.commit.result = Some(StepResult {
                    ok: true,
                    applied: view.paths.clone(),
                    note: "one commit on the integration branch, through the gate".into(),
                    ..StepResult::default()
                });
                a.commit_view = Some(view);
                a.refresh_ready();
                a.origin_view = None;
                a.go_to(AdoptStepKind::Origin);
            }
            Ok(_) => nothing_to_commit(a),
            Err(e) => {
                a.commit.state = AdoptStepState::Failed;
                a.commit.note = "the commit did not complete".into();
                a.commit.result = Some(failure(e, None, false));
                return Ok(a.view());
            }
        }
    }
    continue_flow(core, folder)
}

/// The folder's remote for the Private origin step: its name is the folder's `git.remote` (read in Rust), its URL
/// git's, scrubbed of credentials and redacted. No URL while the remote does not exist.
fn origin_of(core: &AppCore, folder: &Path) -> OriginView {
    let remote = crate::checks::folder_ctx(core, folder)
        .ok()
        .and_then(|ctx| ctx.project().ok().map(|p| p.config.git.remote.clone()))
        .unwrap_or_else(|| "origin".into());
    let url = remote_name(&remote)
        .ok()
        .and_then(|r| caster_io::gitx::Git::open(folder).ok()?.remote_url(&r, false).ok())
        .map(|u| redact(&caster_io::gitx::scrub_urls(u.trim())));
    OriginView {
        remote: redact(remote.trim()),
        url,
    }
}

/// Reads the folder's remote onto the Private origin step.
fn read_origin(core: &AppCore, folder: &Path) {
    let view = origin_of(core, folder);
    let mut guard = lock(&core.adoption);
    if let Some(a) = guard.as_mut().filter(|a| a.folder == folder) {
        if a.origin.state == AdoptStepState::Todo && a.origin.note.is_empty() {
            a.origin.note = if view.url.is_some() {
                format!("{} is there: Attest… records that it is private", view.remote)
            } else {
                "optional: no push until a private origin is attested".into()
            };
        }
        a.origin_view = Some(view);
    }
}

/// The Private origin step (optional): with an address and no remote yet, the owner check, a native confirm that
/// shows the address, the owner check again, then `git remote add -- <git.remote> <address>`; then, or for a remote
/// that is already there, Attest… records `attest-private` (its own confirm and owner check). A remote that exists is
/// shown, never replaced. Nothing is pushed: a first push stays the owner's.
fn apply_origin(core: &AppCore, folder: &Path, address: Option<RemoteAddress>) -> Result<AdoptView, CasterError> {
    {
        let guard = lock(&core.adoption);
        let a = guard.as_ref().ok_or_else(flow_closed)?;
        if !a.committed() {
            return Err(CasterError::new(
                ErrorCode::Usage,
                "Private origin comes after the adoption's commit",
            ));
        }
    }
    let ctx = owner_gate(core, folder)?;
    let remote = remote_name(&ctx.project()?.config.git.remote)?;
    let existing = caster_io::gitx::Git::open(folder)
        .ok()
        .and_then(|g| g.remote_url(&remote, false).ok());
    let added = address.is_some();
    match (address, existing) {
        (Some(_), Some(_)) => {
            return Err(CasterError::new(
                ErrorCode::Usage,
                format!("the remote {remote} exists: it is shown, never replaced; Attest… records that it is private"),
            ));
        }
        (None, None) => {
            return Err(CasterError::new(
                ErrorCode::Usage,
                format!("type the address of the private remote {remote} first"),
            ));
        }
        (Some(address), None) => {
            let message = format!(
                "Runs `git remote add -- {remote} <address>` in {}. Attest… comes next: it records that this remote \
                 is private, so caster may push to it. Nothing is pushed: a first push stays yours.\n\nThe address \
                 you typed:\n",
                folder.display()
            );
            if !confirm_typed(core, "Add the private origin", message, address.as_str(), "Add origin")? {
                return Ok(adopt_view(core));
            }
            owner_gate(core, folder)?;
            let out = run(core, CliCall::RemoteAdd { remote, address }, folder)?;
            if let Some(e) = out.error {
                let view = origin_of(core, folder);
                let mut guard = lock(&core.adoption);
                let a = guard.as_mut().ok_or_else(flow_closed)?;
                a.origin.state = AdoptStepState::Failed;
                a.origin.note = "git remote add failed".into();
                a.origin.result = Some(failure(e, out.exit, false));
                a.origin_view = Some(view);
                return Ok(a.view());
            }
        }
        (None, Some(_)) => {}
    }
    let attested =
        crate::checks::folder_ctx(core, folder).and_then(|ctx| crate::checks::attest_fix(core, &ctx, folder));
    let view = origin_of(core, folder);
    let mut guard = lock(&core.adoption);
    let a = guard.as_mut().ok_or_else(flow_closed)?;
    a.origin_view = Some(view);
    match attested {
        Ok(true) => {
            a.origin.state = AdoptStepState::Done;
            a.origin.note = if added {
                "added and attested private".into()
            } else {
                "attested private".into()
            };
            a.origin.result = Some(StepResult {
                ok: true,
                note: "attest-private recorded (provenance: app)".into(),
                ..StepResult::default()
            });
        }
        Ok(false) => {
            a.origin.state = AdoptStepState::Todo;
            a.origin.note = "the remote is there: Attest… records that it is private".into();
            a.origin.result = None;
        }
        Err(e) => {
            a.origin.state = AdoptStepState::Failed;
            a.origin.note = "the attestation did not complete".into();
            a.origin.result = Some(failure(e, None, false));
        }
    }
    Ok(a.view())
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
