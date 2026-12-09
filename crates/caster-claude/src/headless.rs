//! Short `claude -p` sessions for engine steps (docs/design/engine.md §4): the command, the environment, the
//! spawn with the prompt on stdin, the stream written straight to the step's JSONL, and the final `result`
//! message.
//!
//! The child's stdout is the JSONL file itself, not a pipe: a step outlives an engine that ends, and the next
//! engine follows it by its pid and reads its `result` line from the JSONL ([`final_result`], engine §8).

use crate::cli::{self, Call};
use caster_contracts::config::UserConfig;
use caster_contracts::economy::TokenUsage;
use caster_contracts::ledger::Role;
use caster_contracts::{CasterError, ErrorCode};
use caster_op::EnvFacts;
use serde_json::Value;
use std::borrow::Borrow;
use std::collections::BTreeMap;
use std::io::{ErrorKind, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const DRAIN_AFTER_EXIT: Duration = Duration::from_secs(2);
const STDERR_TAIL: usize = 8192;
const POLL: Duration = Duration::from_millis(10);

/// Variables a step never inherits from the engine's environment: the up token and the sandbox marker would make
/// it something else than its role, and the others are set per step (§4.2, §4.4).
const NOT_INHERITED: &[&str] = &[
    "CASTER_UP_TOKEN",
    "CASTER_ENGINE_TOKEN",
    "CASTER_SANDBOX",
    "CASTER_STEP_TOKEN",
    "CASTER_ROLE",
    "CASTER_ENGINE_STEP",
    "CARGO_BUILD_JOBS",
    "CLAUDE_CODE_RESUME_INTERRUPTED_TURN",
];

/// The API credentials a step loses unless `[engine] claude_auth = "inherit"` (§4.2).
const AUTH_VARS: &[&str] = &["ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN"];

/// The settings files every step loads (`--setting-sources`, §4.1): the project's `.claude/settings.json` and
/// `.claude/settings.local.json`, never the user's `~/.claude/settings.json`. A step runs the project's caster
/// plugin and hooks, not the plugins and hooks the machine's owner set up for their own sessions, which would
/// cost tokens, change the agents' behaviour and run inside a lane. Confirmed live on a start on Claude Code 2.1.341
/// (engine §14, `fixtures/claude-code-facts/ACC-SETTING-SOURCES.toml`; a resume carries the same flag): the login
/// still works; the user settings' hooks and enabled plugins and the claude.ai-synced plugins no longer load;
/// project and local hooks and env, a `--plugin-dir` plugin, and, in the checkout it was installed in, a plugin
/// installed at local scope from a marketplace declared in the user settings (what `caster setup --plugin local`
/// does) still do. Managed settings, managed plugins, Claude Code's built-in plugins and the account's claude.ai
/// connectors are not settings sources and still load.
pub const SETTING_SOURCES: &str = "project,local";

/// One engine step to run in a headless Claude session.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct StepSpec {
    /// The `claude` program; empty means `claude`.
    pub cli: String,
    pub role: Role,
    pub model: String,
    pub session_id: String,
    pub cwd: PathBuf,
    /// The prompt, sent on stdin.
    pub prompt: String,
    /// `--max-turns`, at least 1.
    pub max_turns: u32,
    pub timeout: Duration,
    /// The JSON Schema of the structured output (`--json-schema`), as JSON text. It goes on the command line
    /// inline, on one line and without a root `$schema` ([`cli_schema`]): the CLI takes the schema itself, not a
    /// file.
    pub json_schema: Option<String>,
    /// The contract appended to the system prompt (`--append-system-prompt-file`).
    pub contract: Option<PathBuf>,
    /// `--allowedTools`; a step without tools is refused.
    pub allowed_tools: Vec<String>,
    /// `--plugin-dir`, on the start and on every resume: the user config's `[claude] plugin_dir` ([`plugin_dir`]).
    /// An absolute path to a directory; any other is refused before the spawn.
    pub plugin_dir: Option<PathBuf>,
    /// Where the stream goes: created for a start, appended to for a resume.
    pub jsonl: PathBuf,
    /// The environment the step starts from: the engine's ([`StepSpec::from_env`]). The child gets exactly
    /// [`environment`], never this process's environment by inheritance.
    pub env: BTreeMap<String, String>,
    pub step: String,
    /// The one-time step token (§5). Every run carries a fresh one: a start's names the session it starts, a
    /// resume's the session it resumes.
    pub step_token: String,
    pub cargo_jobs: u32,
    pub inherit_auth: bool,
    /// Set for a follow-up message to the session ([`StepSpec::resumed`]).
    pub resume: Option<Resume>,
}

impl Default for StepSpec {
    fn default() -> Self {
        Self {
            cli: "claude".into(),
            role: Role::Lane,
            model: String::new(),
            session_id: String::new(),
            cwd: PathBuf::new(),
            prompt: String::new(),
            max_turns: 0,
            timeout: Duration::from_secs(120 * 60),
            json_schema: None,
            contract: None,
            allowed_tools: Vec::new(),
            plugin_dir: None,
            jsonl: PathBuf::from("step.jsonl"),
            env: BTreeMap::new(),
            step: String::new(),
            step_token: String::new(),
            cargo_jobs: 2,
            inherit_auth: false,
            resume: None,
        }
    }
}

impl StepSpec {
    /// A step whose environment starts from the engine's (§4.2): every variable of `env`, which the engine
    /// captures once with `EnvFacts::detect` (the only reader of the process environment, architecture §2).
    pub fn from_env(env: &EnvFacts) -> Self {
        Self {
            env: env.vars.clone(),
            ..Self::default()
        }
    }

    /// The same step resumed with `message` (`claude -p --resume`, §4.4). The start's step token is dropped: the
    /// caller writes a fresh one for the resume (§5) and sets it; `interrupted_turn` marks a resume after the
    /// engine cut a turn.
    pub fn resumed(&self, message: impl Into<String>, interrupted_turn: bool) -> Self {
        let mut spec = self.clone();
        spec.step_token.clear();
        spec.resume = Some(Resume {
            message: message.into(),
            interrupted_turn,
        });
        spec
    }
}

/// A follow-up message to a step's session.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Resume {
    /// The message, sent on stdin: a Windows `.cmd` shim breaks a multi-line argument.
    pub message: String,
    /// The resume continues a turn the engine cut (a stall): the child gets
    /// `CLAUDE_CODE_RESUME_INTERRUPTED_TURN=1`.
    pub interrupted_turn: bool,
}

/// The engine's handle on a running step (§4.4): its process, when its last stream line came, and a way to stop
/// it. Clones share the handle.
#[derive(Debug, Clone, Default)]
pub struct StepControl {
    /// Set it to stop the step: its process tree is killed and [`spawn`] returns [`StepOutcome::Cancelled`].
    pub cancel: Arc<AtomicBool>,
    /// Unix milliseconds of the last stdout line, or of the start before the first line; 0 before the start.
    pub last_line_ms: Arc<AtomicU64>,
    /// The child's pid once it started; 0 before.
    pub pid: Arc<AtomicU32>,
    /// The child's start time in Unix seconds, read right after the spawn while this process still holds the
    /// child (so the pid cannot be another process's yet); 0 before, or when the process table cannot be read.
    pub pid_started: Arc<AtomicU64>,
    /// The stream lines of the current run read so far: complete JSON lines, a hook's event lines aside (the
    /// SessionStart hook may still run while they come).
    pub lines: Arc<AtomicU64>,
}

impl StepControl {
    pub fn new() -> Self {
        Self::default()
    }

    /// Asks the running step to stop.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    pub fn last_line_ms(&self) -> u64 {
        self.last_line_ms.load(Ordering::SeqCst)
    }

    /// The child's pid, once it started.
    pub fn pid(&self) -> Option<u32> {
        Some(self.pid.load(Ordering::SeqCst)).filter(|p| *p != 0)
    }

    /// The child's start time (Unix seconds), once it started and could be read.
    pub fn pid_started(&self) -> Option<u64> {
        Some(self.pid_started.load(Ordering::SeqCst)).filter(|p| *p != 0)
    }

    /// The stream lines of the current run read so far, a hook's event lines aside: once one came, the session's
    /// SessionStart hook has run (engine §5).
    pub fn lines(&self) -> u64 {
        self.lines.load(Ordering::SeqCst)
    }
}

/// How a spawned step ended.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum StepOutcome {
    /// The step ended with a `result` message, which may still report a failure: see [`StepResult::ok`].
    Finished(Box<StepResult>),
    /// The step ran past its timeout and its process tree was killed (§4.3): the step fails.
    TimedOut,
    /// [`StepControl::cancel`] was set and the process tree was killed (a stall, §4.4, or a stop).
    Cancelled,
}

impl StepOutcome {
    /// The result message, when the step finished.
    pub fn result(&self) -> Option<&StepResult> {
        match self {
            Self::Finished(r) => Some(r),
            _ => None,
        }
    }
}

/// The final `result` message of a headless step.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct StepResult {
    pub session_id: String,
    pub subtype: String,
    pub is_error: bool,
    pub num_turns: u64,
    pub total_cost_usd: f64,
    pub usage: Option<TokenUsage>,
    pub result: String,
    pub structured_output: Option<Value>,
    pub exit_code: Option<i32>,
}

impl StepResult {
    /// Whether the step succeeded: subtype `success`, not `is_error`, and exit code 0. The engine checks this
    /// before it uses `result` or `structured_output`; any other result fails the step (or cuts it, for a usage
    /// limit, §4.4).
    pub fn ok(&self) -> bool {
        self.subtype == "success" && !self.is_error && self.exit_code == Some(0)
    }
}

/// The full command of `spec`, including the CLI program: [`resume_argv`] for a resume, else the start of §4.1.
pub fn argv(spec: &StepSpec) -> Vec<String> {
    if spec.resume.is_some() {
        return resume_argv(spec);
    }
    let mut out = vec![program(&spec.cli), "-p".into()];
    push_loads(&mut out, spec);
    out.extend([
        "--output-format".into(),
        "stream-json".into(),
        "--verbose".into(),
        "--session-id".into(),
        spec.session_id.clone(),
        "--agent".into(),
        format!("caster:{}", spec.role.agent_name().unwrap_or(spec.role.as_str())),
        "--model".into(),
        spec.model.clone(),
        "--permission-mode".into(),
        "dontAsk".into(),
        "--allowedTools".into(),
        spec.allowed_tools.join(","),
        "--max-turns".into(),
        spec.max_turns.to_string(),
    ]);
    if let Some(schema) = &spec.json_schema {
        out.push("--json-schema".into());
        out.push(cli_schema(schema));
    }
    if let Some(path) = &spec.contract {
        out.push("--append-system-prompt-file".into());
        out.push(path.to_string_lossy().into_owned());
    }
    out
}

/// The full resume command of the step's session (§4.4), including the CLI program. The message is not in it: it
/// goes on stdin. The model, the JSON schema, the plugin dir and the setting sources are given again (the CLI does
/// not document that a resume keeps them, a resume without the plugin dir would run without the plugin's hooks,
/// and one without the setting sources would load the user's); the contract is not, since the session recorded
/// its system prompt.
pub fn resume_argv(spec: &StepSpec) -> Vec<String> {
    let mut out = vec![program(&spec.cli), "-p".into()];
    push_loads(&mut out, spec);
    out.extend([
        "--resume".into(),
        spec.session_id.clone(),
        "--output-format".into(),
        "stream-json".into(),
        "--verbose".into(),
    ]);
    if !spec.model.trim().is_empty() {
        out.push("--model".into());
        out.push(spec.model.clone());
    }
    out.extend([
        "--permission-mode".into(),
        "dontAsk".into(),
        "--allowedTools".into(),
        spec.allowed_tools.join(","),
        "--max-turns".into(),
        spec.max_turns.to_string(),
    ]);
    if let Some(schema) = &spec.json_schema {
        out.push("--json-schema".into());
        out.push(cli_schema(schema));
    }
    out
}

/// What every run of a step loads, right after `-p`: `--plugin-dir <dir>` when the step has a plugin dir, the form
/// `xtask real` confirmed live with `--agent`, then `--setting-sources` [`SETTING_SOURCES`], the form confirmed
/// live after it (engine §14).
fn push_loads(out: &mut Vec<String>, spec: &StepSpec) {
    if let Some(dir) = &spec.plugin_dir {
        out.push("--plugin-dir".into());
        out.push(dir.to_string_lossy().into_owned());
    }
    out.push("--setting-sources".into());
    out.push(SETTING_SOURCES.into());
}

/// The plugin dir of every engine step (engine §4.1): the user config's `[claude] plugin_dir`, `~` expanded against
/// the user's home (`env`'s, else the system's). `None` when it is empty. A path that is not absolute is refused
/// (`CONFIG_INVALID`): it would resolve against the step's cwd, a worktree its lane writes. Only the user config
/// carries the key; a project's `caster.toml` cannot (`CONFIG_SCOPE`).
pub fn plugin_dir(user: &UserConfig, env: &EnvFacts) -> Result<Option<PathBuf>, CasterError> {
    let raw = user.claude.plugin_dir.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    let home = env.home().or_else(dirs::home_dir);
    match caster_op::expand_home(raw, home.as_deref()) {
        Some(dir) => Ok(Some(dir)),
        None => Err(error(
            ErrorCode::ConfigInvalid,
            format!("claude.plugin_dir: {raw:?} is not an absolute path; give the plugin directory's full path"),
        )
        .with_run("caster config explain claude.plugin_dir")),
    }
}

/// The `--json-schema` argument: the schema on one line, without its root `$schema`. Claude Code compiles the
/// schema with a validator that knows draft-07's meta-schema but not draft 2020-12's, and refuses a schema that
/// names one it does not know before the session starts: the 2020-12 `$schema` schemars writes failed every review
/// step with "--json-schema is not a valid JSON Schema: no schema with key or ref" (engine §14, confirmed live on
/// Claude Code 2.1.337, `fixtures/claude-code-facts/ACC-JSON-SCHEMA.toml`). Without one the schema is read in the
/// validator's default draft, which resolves and enforces a `#/$defs/` ref and takes the rest of what the schemas
/// use (`const`, `oneOf`, `anyOf`, a `format` it does not know), so every kind's schema keeps its meaning. Only the
/// root's goes: a property named `$schema` is data. A text that does not parse goes as it is, and [`check`]
/// refuses it before a spawn.
fn cli_schema(text: &str) -> String {
    match serde_json::from_str::<Value>(text) {
        Ok(mut schema) => {
            if let Some(root) = schema.as_object_mut() {
                root.remove("$schema");
            }
            schema.to_string()
        }
        Err(_) => text.trim().to_string(),
    }
}

/// The exact child environment (§4.2): the step's starting environment without the variables of
/// [`NOT_INHERITED`] and, unless inheritance was requested, the API credentials; then the step's own variables.
/// On Windows names compare without case, as the OS compares them.
pub fn environment(spec: &StepSpec) -> BTreeMap<String, String> {
    let mut env = inherited(spec);
    env.insert("CASTER_ROLE".into(), spec.role.as_str().into());
    env.insert("CASTER_ENGINE_STEP".into(), spec.step.clone());
    if !spec.step_token.trim().is_empty() {
        env.insert("CASTER_STEP_TOKEN".into(), spec.step_token.clone());
    }
    env.insert(
        "CARGO_BUILD_JOBS".into(),
        if spec.cargo_jobs == 0 { 2 } else { spec.cargo_jobs }.to_string(),
    );
    if spec.resume.as_ref().is_some_and(|r| r.interrupted_turn) {
        env.insert("CLAUDE_CODE_RESUME_INTERRUPTED_TURN".into(), "1".into());
    }
    env
}

/// The step's starting environment without the variables of [`NOT_INHERITED`] and, unless inheritance was
/// requested, the API credentials.
fn inherited(spec: &StepSpec) -> BTreeMap<String, String> {
    let mut env = spec.env.clone();
    env.retain(|name, _| {
        !NOT_INHERITED.iter().any(|d| same_name(name, d))
            && (spec.inherit_auth || !AUTH_VARS.iter().any(|d| same_name(name, d)))
    });
    env
}

/// How long `claude --version` may take.
pub const VERSION_TIMEOUT: Duration = Duration::from_secs(15);

/// The version of the Claude Code a step of `spec` would run on (specialists §9.2, the contract nonce):
/// `<cli> --version`, which starts no session and spends no quota, run as a step's program is (the same CLI and
/// its Windows `.cmd` fallback, the step's environment without its own variables, its cwd when it exists), and
/// read by [`parse_version`]. `None` when it cannot be started, fails, runs past `timeout`, or prints no version:
/// the caller then takes the version as unknown. What the command prints is fact `ClaudeVersion` of
/// `fixtures/claude-code-facts/SP2.toml`, unverified.
pub fn version(spec: &StepSpec, timeout: Duration) -> Option<String> {
    let cli = if spec.cli.trim().is_empty() {
        "claude"
    } else {
        spec.cli.trim()
    };
    let env = inherited(spec);
    let cwd = Some(spec.cwd.as_path()).filter(|d| d.is_dir());
    for candidate in cli::candidates(cli) {
        let call = Call::new(&["--version"]).cwd(cwd);
        let mut cmd = cli::command(&candidate, &call);
        cmd.env_clear().envs(&env);
        match crate::proc::run(cmd, timeout) {
            Ok(done) if done.success => return parse_version(&done.stdout_text()),
            Ok(_) => return None,
            Err(crate::proc::RunError::Spawn) => continue,
            Err(crate::proc::RunError::Timeout) => return None,
        }
    }
    None
}

/// The version in what `claude --version` printed: the first word of its first non-empty line (`2.1.325` of
/// `2.1.325 (Claude Code)`), a leading `v` dropped, when it starts with a digit, holds a dot, and has only ASCII
/// letters, digits, `.`, `-` and `+`, in at most 64 characters. Anything else is `None`: not a version.
pub fn parse_version(stdout: &str) -> Option<String> {
    let line = stdout.lines().map(str::trim).find(|l| !l.is_empty())?;
    let word = line.split_whitespace().next()?;
    let word = word.strip_prefix('v').unwrap_or(word);
    let ok = word.len() <= 64
        && word.starts_with(|c: char| c.is_ascii_digit())
        && word.contains('.')
        && word
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+'));
    ok.then(|| word.to_string())
}

/// Spawns a step (or its resume) with its stdout on its JSONL, and returns how it ended. The prompt (or the resume
/// message) is written on stdin by a thread of its own, so the timeout holds even for a child that never reads it.
/// A thread follows the JSONL while the child writes it: each new line stamps `control.last_line_ms`, and the last
/// `result` message is the outcome. The timeout and `control.cancel` kill the whole process tree.
pub fn spawn(spec: impl Borrow<StepSpec>, control: &StepControl) -> Result<StepOutcome, CasterError> {
    let spec = spec.borrow();
    check(spec)?;
    if control.is_cancelled() {
        return Ok(StepOutcome::Cancelled);
    }
    let file = open_jsonl(&spec.jsonl, spec.resume.is_some())?;
    // A resume appends: only the lines after the stream's current end are this run's.
    let from = file.metadata().map_or(0, |m| m.len());
    let mut child = start(spec, &file)?;
    drop(file);
    // The start time first: a reader that sees the pid sees its start time too.
    let started = crate::proc::process_started(child.id()).unwrap_or(0);
    control.pid_started.store(started, Ordering::SeqCst);
    control.pid.store(child.id(), Ordering::SeqCst);
    let deadline = Instant::now() + spec.timeout;
    control.last_line_ms.store(unix_ms(), Ordering::SeqCst);
    let input = match &spec.resume {
        Some(r) => r.message.clone(),
        None => spec.prompt.clone(),
    };
    let input_failed = child.stdin.take().map(|stdin| feed(stdin, input.into_bytes()));

    let final_result = Arc::new(Mutex::new(None::<Value>));
    let exited = Arc::new(AtomicBool::new(false));
    let out_done = follow_stream(
        spec.jsonl.clone(),
        from,
        Arc::clone(&final_result),
        (Arc::clone(&control.last_line_ms), Arc::clone(&control.lines)),
        Arc::clone(&exited),
    );
    let stderr = Arc::new(Mutex::new(Vec::<u8>::new()));
    let err_done = match child.stderr.take() {
        Some(pipe) => keep_tail(pipe, Arc::clone(&stderr)),
        None => done_now(),
    };

    let ended = loop {
        if let Some(e) = input_failed.as_ref().and_then(|rx| rx.try_recv().ok()) {
            stop(&mut child);
            exited.store(true, Ordering::SeqCst);
            return Err(error(
                ErrorCode::Io,
                format!("headless step: cannot write the prompt: {e}"),
            ));
        }
        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) if control.is_cancelled() => {
                stop(&mut child);
                break Err(StepOutcome::Cancelled);
            }
            Ok(None) if Instant::now() >= deadline => {
                stop(&mut child);
                break Err(StepOutcome::TimedOut);
            }
            Ok(None) => std::thread::sleep(POLL),
            Err(e) => {
                stop(&mut child);
                exited.store(true, Ordering::SeqCst);
                return Err(error(
                    ErrorCode::Internal,
                    format!("headless step: cannot wait for claude: {e}"),
                ));
            }
        }
    };
    exited.store(true, Ordering::SeqCst);
    let _ = out_done.recv_timeout(DRAIN_AFTER_EXIT);
    let _ = err_done.recv_timeout(DRAIN_AFTER_EXIT);
    let status = match ended {
        Ok(status) => status,
        Err(outcome) => return Ok(outcome),
    };
    let value = final_result
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .take()
        .ok_or_else(|| {
            let tail = stderr.lock().unwrap_or_else(|p| p.into_inner());
            let detail = crate::util::one_line(String::from_utf8_lossy(&tail).trim(), 200);
            error(
                ErrorCode::ExecutorFailed,
                if detail.is_empty() {
                    "headless step ended without a result message".into()
                } else {
                    format!("headless step ended without a result message: {detail}")
                },
            )
        })?;
    let mut result = parse_result(&value).ok_or_else(|| {
        error(
            ErrorCode::ExecutorFailed,
            "headless step ended with an invalid result message",
        )
    })?;
    result.exit_code = status.code();
    Ok(StepOutcome::Finished(Box::new(result)))
}

/// The line [`mark_resume`] appends: a run boundary of the engine's, not Claude's.
const RESUME_MARK: &str = r#"{"type":"caster","subtype":"resume"}"#;

/// Appends a run boundary to a step's JSONL before a resume of its session (engine §8): [`final_result`] then
/// reads nothing of the earlier runs, even when the resume ends before its own first line.
pub fn mark_resume(jsonl: &Path) -> Result<(), CasterError> {
    use std::io::Write;
    let mut file = open_jsonl(jsonl, true)?;
    // A stream cut in the middle of a line still gets the mark on a line of its own.
    let cut = std::fs::read(jsonl).is_ok_and(|t| !t.is_empty() && !t.ends_with(b"\n"));
    let line = format!("{}{RESUME_MARK}\n", if cut { "\n" } else { "" });
    file.write_all(line.as_bytes())
        .map_err(|e| error(ErrorCode::Io, format!("cannot write {}: {}", jsonl.display(), e.kind())))
}

/// The result of the last run in a step's JSONL: the last `result` message after the last run boundary (a
/// `system`/`init` line, with which each run starts, or a [`mark_resume`] line), or after none when there is no
/// boundary; `None` when the last run has not ended with a result (it still runs, or was cut). This is how the
/// engine reads a step it did not spawn (engine §8). The exit code of such a run is unknown: the result is taken
/// as the run's end, with exit code 0.
pub fn final_result(jsonl: &Path) -> Option<StepResult> {
    let text = std::fs::read(jsonl).ok()?;
    let mut last = None;
    for line in String::from_utf8_lossy(&text).lines() {
        let Ok(v) = serde_json::from_str::<Value>(line.trim()) else {
            continue;
        };
        match v.get("type").and_then(Value::as_str) {
            Some("system") if v.get("subtype").and_then(Value::as_str) == Some("init") => last = None,
            Some("caster") if v.get("subtype").and_then(Value::as_str) == Some("resume") => last = None,
            Some("result") => last = Some(v),
            _ => {}
        }
    }
    let mut result = parse_result(&last?)?;
    result.exit_code = Some(0);
    Some(result)
}

pub use crate::proc::{ProcessWatch, process_started};

/// Kills a step's process tree by pid: a step that an earlier engine process started (engine §8). The caller has
/// checked the pid with its recorded start time ([`ProcessWatch`]): a pid alone may be another process's.
pub fn kill_tree(pid: u32) {
    crate::proc::kill_pid_tree(pid);
}

/// Kills what a step's run left running after its process ended by itself, by the run's pid and recorded start
/// time (docs/design/specialists.md §7.4), best effort: its descendants on Windows, its process group on Unix, never
/// a process of a later holder of the pid. Nothing while the run's process still runs.
pub fn kill_left_tree(pid: u32, started: u64) {
    crate::proc::kill_left_tree(pid, started);
}

/// Parses one final `result` stream message.
pub fn parse_result(v: &Value) -> Option<StepResult> {
    if v.get("type").and_then(Value::as_str) != Some("result") {
        return None;
    }
    Some(StepResult {
        session_id: v.get("session_id").and_then(Value::as_str).unwrap_or_default().into(),
        subtype: v.get("subtype").and_then(Value::as_str).unwrap_or_default().into(),
        is_error: v.get("is_error").and_then(Value::as_bool).unwrap_or(false),
        num_turns: v.get("num_turns").and_then(Value::as_u64).unwrap_or(0),
        total_cost_usd: v.get("total_cost_usd").and_then(Value::as_f64).unwrap_or(0.0),
        usage: v.get("usage").and_then(TokenUsage::from_value),
        result: v.get("result").and_then(Value::as_str).unwrap_or_default().into(),
        structured_output: v.get("structured_output").cloned(),
        exit_code: None,
    })
}

/// Refuses a step that cannot run as designed, before anything starts.
fn check(spec: &StepSpec) -> Result<(), CasterError> {
    if spec.allowed_tools.iter().all(|t| t.trim().is_empty()) {
        return Err(error(
            ErrorCode::Usage,
            "headless step: no allowed tools (--allowedTools would be empty); give the role's tools",
        ));
    }
    if spec.max_turns == 0 {
        return Err(error(ErrorCode::Usage, "headless step: max_turns must be at least 1"));
    }
    if spec.resume.is_some() && spec.session_id.trim().is_empty() {
        return Err(error(ErrorCode::Usage, "headless resume: no session ID to resume"));
    }
    if spec
        .json_schema
        .as_deref()
        .is_some_and(|s| !serde_json::from_str::<Value>(s).is_ok_and(|v| v.is_object()))
    {
        return Err(error(
            ErrorCode::Usage,
            "headless step: the JSON schema is not a JSON object",
        ));
    }
    if !spec.cwd.is_dir() {
        return Err(error(
            ErrorCode::NotFound,
            "headless step: the working directory does not exist",
        ));
    }
    if let Some(dir) = &spec.plugin_dir {
        if !dir.is_absolute() {
            return Err(error(
                ErrorCode::ConfigInvalid,
                format!(
                    "headless step: the plugin dir {} is not an absolute path",
                    dir.display()
                ),
            ));
        }
        if !dir.is_dir() {
            return Err(error(
                ErrorCode::NotFound,
                format!(
                    "headless step: the plugin dir {} ([claude] plugin_dir) is not a directory",
                    dir.display()
                ),
            ));
        }
    }
    Ok(())
}

/// The step's JSONL: created for a start, appended to for a resume (the stream of the same session).
fn open_jsonl(path: &Path, append: bool) -> Result<std::fs::File, CasterError> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|e| {
            error(
                ErrorCode::Io,
                format!("cannot create {}: {}", parent.display(), e.kind()),
            )
        })?;
    }
    let mut options = std::fs::OpenOptions::new();
    if append {
        options.create(true).append(true);
    } else {
        options.create(true).write(true).truncate(true);
    }
    options
        .open(path)
        .map_err(|e| error(ErrorCode::Io, format!("cannot write {}: {}", path.display(), e.kind())))
}

/// Starts the child with exactly [`environment`], its stdout on the step's JSONL, in a process group of its own on
/// Unix.
fn start(spec: &StepSpec, jsonl: &std::fs::File) -> Result<Child, CasterError> {
    let full = argv(spec);
    let args: Vec<&str> = full[1..].iter().map(String::as_str).collect();
    let env = environment(spec);
    for candidate in cli::candidates(&full[0]) {
        let call = Call::new(&args).cwd(Some(&spec.cwd));
        let out = jsonl.try_clone().map_err(|e| {
            error(
                ErrorCode::Io,
                format!("cannot write {}: {}", spec.jsonl.display(), e.kind()),
            )
        })?;
        let mut cmd = cli::command(&candidate, &call);
        cmd.env_clear()
            .envs(&env)
            .stdin(Stdio::piped())
            .stdout(Stdio::from(out))
            .stderr(Stdio::piped());
        crate::proc::hide_window(&mut cmd);
        crate::proc::own_process_group(&mut cmd);
        match cmd.spawn() {
            Ok(child) => return Ok(child),
            Err(e) if e.kind() == ErrorKind::NotFound => continue,
            Err(e) => {
                return Err(error(
                    ErrorCode::ProviderUnavailable,
                    format!("headless step: claude could not be started: {e}"),
                ));
            }
        }
    }
    Err(error(
        ErrorCode::ProviderUnavailable,
        "headless step: the claude CLI could not be started (is it installed and on PATH?)",
    ))
}

/// Writes `input` to the child's stdin on a thread and closes it. A broken pipe (the child exited or closed its
/// stdin) is the child's choice and is ignored; any other write error is sent on the returned channel.
fn feed(mut stdin: ChildStdin, input: Vec<u8>) -> mpsc::Receiver<std::io::Error> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        if let Err(e) = stdin.write_all(&input).and_then(|()| stdin.flush())
            && e.kind() != ErrorKind::BrokenPipe
        {
            let _ = tx.send(e);
        }
    });
    rx
}

/// Follows the JSONL from byte `from` while the child writes it: every read that brings bytes stamps
/// `last_line_ms`, every complete JSON line but a hook's event line counts in `lines`, and the last `result`
/// message among the complete lines is kept. Once `exited` is set it reads what is left (a last line without its
/// newline included) and ends.
fn follow_stream(
    path: PathBuf,
    from: u64,
    result: Arc<Mutex<Option<Value>>>,
    (last_line_ms, lines): (Arc<AtomicU64>, Arc<AtomicU64>),
    exited: Arc<AtomicBool>,
) -> mpsc::Receiver<()> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let keep = |line: &[u8]| {
            let Ok(v) = serde_json::from_slice::<Value>(line) else {
                return;
            };
            if !hook_event(&v) {
                lines.fetch_add(1, Ordering::SeqCst);
            }
            if v.get("type").and_then(Value::as_str) == Some("result") {
                *result.lock().unwrap_or_else(|p| p.into_inner()) = Some(v);
            }
        };
        let mut pending: Vec<u8> = Vec::new();
        let mut file = None;
        loop {
            let last = exited.load(Ordering::SeqCst);
            if file.is_none()
                && let Ok(mut f) = std::fs::File::open(&path)
                && f.seek(SeekFrom::Start(from)).is_ok()
            {
                file = Some(f);
            }
            if let Some(f) = file.as_mut() {
                let mut chunk = Vec::new();
                if f.read_to_end(&mut chunk).is_ok() && !chunk.is_empty() {
                    last_line_ms.store(unix_ms(), Ordering::SeqCst);
                    pending.extend_from_slice(&chunk);
                    while let Some(at) = pending.iter().position(|b| *b == b'\n') {
                        let line: Vec<u8> = pending.drain(..=at).collect();
                        keep(&line);
                    }
                }
            }
            if last {
                break;
            }
            std::thread::sleep(POLL);
        }
        if !pending.is_empty() {
            keep(&pending);
        }
        let _ = tx.send(());
    });
    rx
}

/// Whether a stream line is a hook's event (`{"type":"system","subtype":"hook_..."}`), which the CLI may write
/// while the hook still runs.
fn hook_event(v: &Value) -> bool {
    v.get("type").and_then(Value::as_str) == Some("system")
        && v.get("subtype")
            .and_then(Value::as_str)
            .is_some_and(|s| s.starts_with("hook_"))
}

/// Keeps the last [`STDERR_TAIL`] bytes of stderr.
fn keep_tail(mut pipe: impl Read + Send + 'static, tail: Arc<Mutex<Vec<u8>>>) -> mpsc::Receiver<()> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut chunk = [0u8; 4096];
        loop {
            match pipe.read(&mut chunk) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    let mut tail = tail.lock().unwrap_or_else(|p| p.into_inner());
                    tail.extend_from_slice(&chunk[..n]);
                    let excess = tail.len().saturating_sub(STDERR_TAIL);
                    tail.drain(..excess);
                }
            }
        }
        let _ = tx.send(());
    });
    rx
}

fn done_now() -> mpsc::Receiver<()> {
    let (tx, rx) = mpsc::channel();
    let _ = tx.send(());
    rx
}

/// Kills the child's process tree and reaps the child.
fn stop(child: &mut Child) {
    crate::proc::kill_tree(child);
    let _ = child.wait();
}

fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

fn same_name(a: &str, b: &str) -> bool {
    if cfg!(windows) {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

fn program(cli: &str) -> String {
    let cli = cli.trim();
    if cli.is_empty() { "claude".into() } else { cli.into() }
}

fn error(code: ErrorCode, message: impl Into<String>) -> CasterError {
    CasterError::new(code, message)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn spec() -> StepSpec {
        StepSpec {
            role: Role::Reviewer,
            model: "sonnet".into(),
            session_id: "11111111-1111-1111-1111-111111111111".into(),
            cwd: PathBuf::from("worktree"),
            max_turns: 60,
            json_schema: Some(
                "{
  \"type\": \"object\"
}"
                .into(),
            ),
            contract: Some(PathBuf::from("contract.md")),
            allowed_tools: vec!["Read".into(), "Bash".into()],
            ..StepSpec::default()
        }
    }

    #[test]
    fn headless_argv_is_the_designed_command() {
        let args = argv(&spec());
        assert_eq!(
            args,
            [
                "claude",
                "-p",
                "--setting-sources",
                "project,local",
                "--output-format",
                "stream-json",
                "--verbose",
                "--session-id",
                "11111111-1111-1111-1111-111111111111",
                "--agent",
                "caster:reviewer",
                "--model",
                "sonnet",
                "--permission-mode",
                "dontAsk",
                "--allowedTools",
                "Read,Bash",
                "--max-turns",
                "60",
                "--json-schema",
                r#"{"type":"object"}"#,
                "--append-system-prompt-file",
                "contract.md",
            ]
        );
        let lane = argv(&StepSpec {
            role: Role::Lane,
            json_schema: None,
            contract: None,
            ..spec()
        });
        assert!(!lane.iter().any(|a| a == "--json-schema"));
        assert!(lane.contains(&"caster:lane".into()));
    }

    /// Engine §14, confirmed live on 2.1.337: `--json-schema` refuses a schema whose `$schema` names draft 2020-12,
    /// so the start and every resume pass the schema without its root `$schema`, the rest as it is.
    #[test]
    fn headless_json_schema_goes_without_its_meta_schema() {
        let mut spec = spec();
        spec.json_schema = Some(
            json!({
                "$schema": "https://json-schema.org/draft/2020-12/schema",
                "type": "object",
                "properties": {"$schema": {"type": "string"}, "kind": {"$ref": "#/$defs/Kind"}},
                "required": ["kind"],
                "$defs": {"Kind": {"type": "string", "enum": ["a", "b"]}}
            })
            .to_string(),
        );
        let want = json!({
            "type": "object",
            "properties": {"$schema": {"type": "string"}, "kind": {"$ref": "#/$defs/Kind"}},
            "required": ["kind"],
            "$defs": {"Kind": {"type": "string", "enum": ["a", "b"]}}
        });
        for args in [argv(&spec), resume_argv(&spec.resumed("Go on.", false))] {
            let at = args.iter().position(|a| a == "--json-schema").expect("a schema");
            let passed: Value = serde_json::from_str(&args[at + 1]).unwrap();
            assert_eq!(passed, want, "only the root's $schema goes: {args:?}");
        }
        spec.json_schema = Some(r#"{"$schema": "http://json-schema.org/draft-07/schema#", "type": "object"}"#.into());
        assert!(argv(&spec).contains(&r#"{"type":"object"}"#.to_string()));
    }

    #[test]
    fn headless_env_drops_api_keys_unless_inherit() {
        let mut spec = spec();
        for (k, v) in [
            ("ANTHROPIC_API_KEY", "one"),
            ("ANTHROPIC_AUTH_TOKEN", "two"),
            ("PATH", "bin"),
            ("CASTER_UP_TOKEN", "up-nonce"),
            ("CASTER_ENGINE_TOKEN", "start-nonce"),
            ("CASTER_SANDBOX", "1"),
            ("CASTER_STEP_TOKEN", "inherited-nonce"),
            ("CLAUDE_CODE_RESUME_INTERRUPTED_TURN", "1"),
        ] {
            spec.env.insert(k.into(), v.into());
        }
        spec.step = "review".into();
        spec.step_token = "nonce".into();
        let env = environment(&spec);
        for gone in [
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_AUTH_TOKEN",
            "CASTER_UP_TOKEN",
            "CASTER_ENGINE_TOKEN",
            "CASTER_SANDBOX",
            "CLAUDE_CODE_RESUME_INTERRUPTED_TURN",
        ] {
            assert!(!env.contains_key(gone), "{gone}");
        }
        assert_eq!(env.get("PATH").map(String::as_str), Some("bin"));
        assert_eq!(env.get("CASTER_ROLE").map(String::as_str), Some("reviewer"));
        assert_eq!(env.get("CASTER_ENGINE_STEP").map(String::as_str), Some("review"));
        assert_eq!(env.get("CASTER_STEP_TOKEN").map(String::as_str), Some("nonce"));
        assert_eq!(env.get("CARGO_BUILD_JOBS").map(String::as_str), Some("2"));
        spec.inherit_auth = true;
        let env = environment(&spec);
        assert_eq!(env.get("ANTHROPIC_API_KEY").map(String::as_str), Some("one"));
        assert_eq!(env.get("ANTHROPIC_AUTH_TOKEN").map(String::as_str), Some("two"));
        assert!(!env.contains_key("CASTER_UP_TOKEN"), "inherit is for credentials only");
        spec.step_token.clear();
        assert!(
            !environment(&spec).contains_key("CASTER_STEP_TOKEN"),
            "no token: none inherited"
        );
    }

    #[test]
    fn headless_resume_argv_carries_the_session_and_message() {
        let message = "Continue after the stall.\nThe build was half done.";
        let resumed = spec().resumed(message, true);
        let args = resume_argv(&resumed);
        assert_eq!(
            args,
            [
                "claude",
                "-p",
                "--setting-sources",
                "project,local",
                "--resume",
                "11111111-1111-1111-1111-111111111111",
                "--output-format",
                "stream-json",
                "--verbose",
                "--model",
                "sonnet",
                "--permission-mode",
                "dontAsk",
                "--allowedTools",
                "Read,Bash",
                "--max-turns",
                "60",
                "--json-schema",
                r#"{"type":"object"}"#,
            ]
        );
        assert_eq!(argv(&resumed), args, "the spawn of a resume uses resume_argv");
        assert!(!args.iter().any(|a| a.contains("stall")), "the message goes on stdin");
        assert_eq!(resumed.resume.as_ref().map(|r| r.message.as_str()), Some(message));
        let env = environment(&resumed);
        assert_eq!(
            env.get("CLAUDE_CODE_RESUME_INTERRUPTED_TURN").map(String::as_str),
            Some("1")
        );
        assert!(
            !env.contains_key("CASTER_STEP_TOKEN"),
            "a resume drops the start's token: the engine sets a fresh one"
        );
        let answered = spec().resumed("Here is the answer.", false);
        assert!(!environment(&answered).contains_key("CLAUDE_CODE_RESUME_INTERRUPTED_TURN"));
    }

    #[test]
    fn headless_spawn_refuses_a_step_without_tools_or_turns() {
        let dir = tempfile::tempdir().unwrap();
        let mut spec = spec();
        spec.cwd = dir.path().to_path_buf();
        spec.jsonl = dir.path().join("step.jsonl");
        spec.allowed_tools = Vec::new();
        let err = spawn(&spec, &StepControl::new()).unwrap_err();
        assert_eq!(err.code, ErrorCode::Usage);
        assert!(err.message.contains("allowed tools"), "{}", err.message);
        spec.allowed_tools = vec![" ".into()];
        assert_eq!(spawn(&spec, &StepControl::new()).unwrap_err().code, ErrorCode::Usage);
        spec.allowed_tools = vec!["Read".into()];
        spec.max_turns = 0;
        let err = spawn(&spec, &StepControl::new()).unwrap_err();
        assert!(err.message.contains("max_turns"), "{}", err.message);
        spec.max_turns = 1;
        spec.json_schema = Some("schema.json".into());
        let err = spawn(&spec, &StepControl::new()).unwrap_err();
        assert!(err.message.contains("JSON schema"), "{}", err.message);
    }

    #[test]
    fn headless_plugin_dir_goes_on_the_start_and_every_resume() {
        let dir = tempfile::tempdir().unwrap();
        let plugin = dir.path().join("plugin");
        let shown = plugin.to_string_lossy().into_owned();
        let with = StepSpec {
            plugin_dir: Some(plugin.clone()),
            ..spec()
        };
        // Right after `-p`, as `xtask real` ran `--agent` from `--plugin-dir` (engine §14); the rest is unchanged.
        let start = argv(&with);
        assert_eq!(start[..4], ["claude", "-p", "--plugin-dir", shown.as_str()]);
        let mut without = start.clone();
        without.drain(2..4);
        assert_eq!(without, argv(&spec()));
        // A resume, after a stall or with an answer, loads it again: without it the session would lose the
        // plugin's hooks.
        for resumed in [with.resumed("Continue.", true), with.resumed("The answer.", false)] {
            let args = argv(&resumed);
            assert_eq!(args[..4], ["claude", "-p", "--plugin-dir", shown.as_str()]);
            assert_eq!(
                args[4..8],
                [
                    "--setting-sources",
                    "project,local",
                    "--resume",
                    "11111111-1111-1111-1111-111111111111"
                ]
            );
            let mut without = args.clone();
            without.drain(2..4);
            assert_eq!(without, resume_argv(&spec().resumed("Continue.", true)));
        }
        assert!(
            !argv(&spec()).iter().any(|a| a == "--plugin-dir"),
            "no plugin dir: the installed plugins"
        );
    }

    /// Engine §14, confirmed live on 2.1.341: a step loads the project's and the local settings, never the user's
    /// (their hooks and plugins), on the start and on every resume, with or without a plugin dir.
    #[test]
    fn headless_steps_load_only_the_project_and_local_settings() {
        let dir = tempfile::tempdir().unwrap();
        let with = StepSpec {
            plugin_dir: Some(dir.path().join("plugin")),
            ..spec()
        };
        for base in [spec(), with] {
            let after = if base.plugin_dir.is_some() { 4 } else { 2 };
            for args in [
                argv(&base),
                argv(&base.resumed("Continue.", true)),
                argv(&base.resumed("The answer.", false)),
            ] {
                let at: Vec<usize> = (0..args.len()).filter(|i| args[*i] == "--setting-sources").collect();
                assert_eq!(at, [after], "once, before the step's own options: {args:?}");
                assert_eq!(args[after + 1], "project,local", "no `user`: {args:?}");
            }
        }
    }

    #[test]
    fn headless_plugin_dir_is_the_user_configs_absolute_path() {
        let home = tempfile::tempdir().unwrap();
        let env = EnvFacts::from_vars(
            BTreeMap::from([
                ("HOME".to_string(), home.path().display().to_string()),
                ("USERPROFILE".to_string(), home.path().display().to_string()),
            ]),
            false,
            false,
        );
        let mut user = UserConfig::default();
        assert_eq!(plugin_dir(&user, &env).unwrap(), None, "none by default");
        user.claude.plugin_dir = "  ".into();
        assert_eq!(plugin_dir(&user, &env).unwrap(), None);
        let absolute = home.path().join("plugins").join("caster");
        user.claude.plugin_dir = absolute.display().to_string();
        assert_eq!(plugin_dir(&user, &env).unwrap(), Some(absolute.clone()));
        user.claude.plugin_dir = "~/plugins/caster".into();
        assert_eq!(plugin_dir(&user, &env).unwrap(), Some(absolute));
        // A relative path would resolve against the step's cwd, a worktree its lane writes.
        for relative in ["plugin", "./plugin", "../plugin"] {
            user.claude.plugin_dir = relative.into();
            let err = plugin_dir(&user, &env).unwrap_err();
            assert_eq!(err.code, ErrorCode::ConfigInvalid, "{relative}");
            assert!(err.message.starts_with("claude.plugin_dir: "), "{}", err.message);
        }
    }

    #[test]
    fn headless_spawn_refuses_a_relative_or_missing_plugin_dir() {
        let dir = tempfile::tempdir().unwrap();
        let mut spec = spec();
        // Never the real CLI, even if a check let the step through.
        spec.cli = "caster-test-no-claude".into();
        spec.cwd = dir.path().to_path_buf();
        spec.jsonl = dir.path().join("step.jsonl");
        spec.plugin_dir = Some(PathBuf::from("plugin"));
        std::fs::create_dir_all(dir.path().join("plugin")).unwrap();
        let err = spawn(&spec, &StepControl::new()).unwrap_err();
        assert_eq!(err.code, ErrorCode::ConfigInvalid, "{}", err.message);
        assert!(err.message.contains("not an absolute path"), "{}", err.message);
        spec.plugin_dir = Some(dir.path().join("missing"));
        let err = spawn(&spec, &StepControl::new()).unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound, "{}", err.message);
        assert!(err.message.contains("not a directory"), "{}", err.message);
        assert!(!spec.jsonl.exists(), "refused before anything starts");
    }

    #[test]
    fn headless_final_result_is_the_last_runs_result() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("step.jsonl");
        let init = json!({"type": "system", "subtype": "init", "session_id": "s"}).to_string();
        let result = |text: &str| {
            json!({"type": "result", "subtype": "success", "is_error": false, "session_id": "s", "result": text})
                .to_string()
        };
        assert!(final_result(&path).is_none(), "no stream yet");
        std::fs::write(&path, format!("{init}\n{}\n", result("first"))).unwrap();
        let r = final_result(&path).unwrap();
        assert_eq!((r.result.as_str(), r.exit_code), ("first", Some(0)));
        // A resumed run that has not ended yet has no result: the first run's does not count for it.
        std::fs::write(&path, format!("{init}\n{}\n{init}\nnot json\n", result("first"))).unwrap();
        assert!(final_result(&path).is_none());
        std::fs::write(
            &path,
            format!("{init}\n{}\n{init}\n{}", result("first"), result("second")),
        )
        .unwrap();
        assert_eq!(final_result(&path).unwrap().result, "second");
        std::fs::write(&path, result("no init")).unwrap();
        assert_eq!(final_result(&path).unwrap().result, "no init");
        // A resume the engine marked has no result before its own: even when it never wrote a line.
        std::fs::write(&path, format!("{init}\n{}", result("first"))).unwrap();
        mark_resume(&path).unwrap();
        assert!(final_result(&path).is_none(), "the mark is a run boundary");
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            text.ends_with("\n{\"type\":\"caster\",\"subtype\":\"resume\"}\n"),
            "{text}"
        );
        std::fs::write(&path, format!("{text}{}\n", result("resumed"))).unwrap();
        assert_eq!(final_result(&path).unwrap().result, "resumed");
    }

    #[test]
    fn step_result_ok_needs_success_no_error_and_exit_zero() {
        let mut v = json!({"type": "result", "subtype": "success", "is_error": false, "session_id": "s"});
        let mut r = parse_result(&v).unwrap();
        assert!(!r.ok(), "no exit code yet");
        r.exit_code = Some(0);
        assert!(r.ok());
        r.exit_code = Some(1);
        assert!(!r.ok());
        v["is_error"] = json!(true);
        let mut r = parse_result(&v).unwrap();
        r.exit_code = Some(0);
        assert!(!r.ok());
        v["is_error"] = json!(false);
        v["subtype"] = json!("error_max_turns");
        let mut r = parse_result(&v).unwrap();
        r.exit_code = Some(0);
        assert!(!r.ok());
    }

    #[test]
    fn headless_version_is_the_first_dotted_word_or_none() {
        for (out, want) in [
            ("2.1.325 (Claude Code)\n", Some("2.1.325")),
            ("\n  v2.0.1-beta+3 \nmore\n", Some("2.0.1-beta+3")),
            ("1.0\r\n", Some("1.0")),
            ("Claude Code 2.1.325\n", None),
            ("{\"type\":\"system\"}\n", None),
            ("2\n", None),
            ("2.1;rm\n", None),
            ("", None),
        ] {
            assert_eq!(parse_version(out).as_deref(), want, "{out:?}");
        }
        assert_eq!(parse_version(&format!("1.{}", "0".repeat(70))), None, "too long");
        let mut s = spec();
        s.cli = "no-such-claude-cli-for-the-version".into();
        assert_eq!(version(&s, Duration::from_secs(5)), None, "a CLI that does not start");
    }
}
