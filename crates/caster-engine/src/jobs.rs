//! Jobs (docs/design/specialists.md §7.3, docs/design/engine.md §3.4): programs the engine runs outside its tick.
//!
//! A job step's work is a list of items, each one program with its arguments, working directory, environment
//! policy and timeout. The engine writes them to `@ops/engine/jobs/<step>/job.json` ([`create`]) with a one-time
//! token, and starts the worker `caster-engine job --dir <that dir>` detached ([`ProcessJobs`]); the worker
//! ([`work`]) consumes the token, checks `job.json` against the digest the token names, and runs, in turn, each item
//! that has no `results/<n>.json` yet: it kills the item's process tree at its timeout and publishes its result
//! create-new; an item an earlier worker started and never finished fails instead of running twice. It stops at the
//! first failed item unless the job says `keep_going`. The engine tracks the worker by
//! pid and start time ([`StepJob`]), reads the results each time it polls ([`observe`]) and decides the outcome
//! itself: a result counts only when its code is 0 and it did not time out, and a missing, extra or malformed
//! result file is a failure, never a pass.
//!
//! The token, the digest and the pid-plus-start-time check keep an agent from starting a worker for the engine's
//! job or feeding it results by accident, not against lane code, which runs with the owner's rights (specialists
//! §7.9).
//!
//! The tick (SP11.b) records a job step with its job ([`planned`]) before it starts the worker, polls its running
//! job steps beside its agent steps, and starts a new worker ([`Jobs::restart`], a fresh token for the same
//! `job.json`: [`rearm`]) for a job whose worker is gone with items left, once; the new worker runs only the items
//! with no result. Its first job is a launch's `[lane] setup` commands.

use crate::agents::{process_matches, process_started};
use caster_contracts::engine::{StepJob, StepKind, StepRecord};
use caster_contracts::{CasterError, ErrorCode};
use caster_io::proc::{EnvPolicy, RunOpts};
use caster_op::{Ctx, EnvFacts};
use caster_state::engine::{self as files, JobToken};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// The variable that carries a job's token nonce to its worker. No item ever gets it.
pub const JOB_TOKEN_VAR: &str = "CASTER_JOB_TOKEN";

/// The version of `job.json`.
pub const JOB_FILES_VERSION: u32 = 1;

/// The items one job may have.
pub const MAX_ITEMS: usize = 256;

/// The longest timeout an item may have: seven days.
pub const MAX_TIMEOUT_SECS: u64 = 7 * 24 * 3600;

/// The worker's own output (`caster-engine job`'s stdout and stderr), in the job's directory.
pub const WORKER_LOG: &str = "worker.log";

/// Where the worker writes a result before it publishes it, and each item's output.
const TMP_DIR: &str = "tmp";
const LOGS_DIR: &str = "logs";
/// `started/<n>`: written create-new before item `n` starts. A worker that finds it with no result knows an earlier
/// worker stopped while the item ran, and fails the item instead of running it again.
const STARTED_DIR: &str = "started";

/// The error of an item an earlier worker started and never finished.
pub const INTERRUPTED: &str = "interrupted: the worker stopped while this item ran; it is not run again";

/// The largest `job.json` and result file the engine and the worker read; a larger one is malformed.
const MAX_JOB_BYTES: u64 = 1024 * 1024;
const MAX_RESULT_BYTES: u64 = 64 * 1024;

/// A result's tail: the last lines of the item's output, read from its last bytes, capped in characters.
const TAIL_LINES: usize = 20;
const TAIL_READ_BYTES: u64 = 16 * 1024;
const TAIL_MAX_CHARS: usize = 4000;

/// Variables a worker and its items never take from the engine's environment: the tokens of one session, step or
/// job, and any other `CASTER_*TOKEN*` name ([`never_passed`]). An item's policy cannot keep or set them either.
const NEVER_PASSED: &[&str] = &[
    JOB_TOKEN_VAR,
    caster::engine::ENGINE_TOKEN_VAR,
    "CASTER_UP_TOKEN",
    "CASTER_STEP_TOKEN",
];

/// An item's environment. Every variable comes from the worker's environment (the engine's, as `EnvFacts` read
/// it) or from `set`; [`NEVER_PASSED`] never reaches an item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "policy", rename_all = "snake_case", deny_unknown_fields)]
pub enum JobEnv {
    /// Only the variables named in `keep` (when the worker has them), plus `set`. The default.
    Clear {
        #[serde(default)]
        keep: Vec<String>,
        #[serde(default)]
        set: BTreeMap<String, String>,
    },
    /// The worker's environment without `remove`, plus `set`: how `lane setup` runs its commands today.
    Overlay {
        #[serde(default)]
        set: BTreeMap<String, String>,
        #[serde(default)]
        remove: Vec<String>,
    },
}

impl Default for JobEnv {
    fn default() -> Self {
        Self::Clear {
            keep: Vec::new(),
            set: BTreeMap::new(),
        }
    }
}

/// One item of a job: a program the engine chose, never a command a model wrote.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobItem {
    /// What the item is, in one line (a setup command, a proof item's name).
    pub name: String,
    /// The program: an absolute path, or a bare name, which the platform resolves against the item's own `PATH`
    /// (keep or set it) and its default places.
    pub program: String,
    #[serde(default)]
    pub argv: Vec<String>,
    /// The working directory: an absolute path with no `..`.
    pub cwd: String,
    #[serde(default)]
    pub env: JobEnv,
    /// At this many seconds the worker kills the item's process tree, and the item fails.
    pub timeout_secs: u64,
    /// A proof job's run ([`crate::proof`]): the worker runs it in-process (a proof tree prepared, the instrument
    /// run, its evidence kept), never `program`, which is then empty, as are `argv` and `cwd`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<crate::proof::ProofRun>,
}

impl JobItem {
    pub fn new(name: impl Into<String>, program: impl Into<String>, cwd: impl Into<String>, timeout_secs: u64) -> Self {
        Self {
            name: name.into(),
            program: program.into(),
            cwd: cwd.into(),
            timeout_secs,
            ..Self::default()
        }
    }
}

/// `job.json`: what the engine asked the worker to run.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobSpec {
    pub v: u32,
    /// The step the job serves, also the job directory's name.
    pub step: String,
    pub items: Vec<JobItem>,
    /// Run every item even after one failed (proof items). Without it the worker stops at the first failed item
    /// and runs nothing more, also when it is started again (setup commands).
    #[serde(default)]
    pub keep_going: bool,
    /// A proof job's own part (specialists §7.3): what every run reads, as the engine decided it at the step's
    /// start. Its items are all proof runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proof: Option<crate::proof::ProofJob>,
}

/// `results/<n>.json`: one finished item, as its worker saw it. The engine judges it ([`ItemResult::ok`]); nothing
/// in the file says pass.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ItemResult {
    /// The item's number, from 1: it must be the file's.
    pub n: u32,
    /// The item's name: it must be the item's.
    pub name: String,
    /// The exit code; none when the item was killed, timed out or never started.
    pub code: Option<i32>,
    pub timed_out: bool,
    /// Why the item did not run to an exit code (it could not start, or could not be waited for).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub started_at: Option<DateTime<Utc>>,
    pub ended_at: Option<DateTime<Utc>>,
    /// The last lines of its output, secrets redacted and control characters dropped.
    #[serde(default)]
    pub tail: String,
    /// A proof run's end as the runner read it (specialists §7.3): its value, never a pass; the engine compares the
    /// value with the threshold itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proof: Option<crate::proof::ProofResult>,
}

impl ItemResult {
    /// Exit code 0 within the timeout.
    pub fn ok(&self) -> bool {
        self.code == Some(0) && !self.timed_out && self.error.is_none()
    }

    /// How it ended, for a message: `exit 3`, `timed out`, `killed` or the error.
    pub fn status_word(&self) -> String {
        if let Some(e) = &self.error {
            return e.clone();
        }
        if self.timed_out {
            return "timed out".into();
        }
        match self.code {
            Some(c) => format!("exit {c}"),
            None => "killed".into(),
        }
    }
}

/// `running.json`: the item the worker runs now. On Unix an item leads its own process group, which a kill of the
/// worker's group misses, so [`Jobs::cancel`] kills this one too, when its pid still started at `pid_started`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RunningItem {
    pub n: u32,
    pub pid: Option<u32>,
    pub pid_started: Option<u64>,
}

/// What a job step is asked to run.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct JobTask {
    /// The step ID (`<date>-<seq>-<kind>-<slice>`), also the job directory's name.
    pub step: String,
    pub kind: StepKind,
    pub slice: Option<String>,
    pub items: Vec<JobItem>,
    /// [`JobSpec::keep_going`].
    pub keep_going: bool,
    /// [`JobSpec::proof`].
    pub proof: Option<crate::proof::ProofJob>,
}

impl JobTask {
    /// The `job.json` of this task.
    pub fn spec(&self) -> JobSpec {
        JobSpec {
            v: JOB_FILES_VERSION,
            step: self.step.clone(),
            items: self.items.clone(),
            keep_going: self.keep_going,
            proof: self.proof.clone(),
        }
    }
}

/// How a job is doing.
#[derive(Debug, Clone, PartialEq)]
pub enum JobPoll {
    /// The worker runs; the step's `job.done` counts the items with a result so far.
    Running,
    /// The worker is gone and items are left with no result, none of them decisive: a new worker would run only
    /// those, and the engine starts one once ([`Jobs::restart`]).
    Lost,
    Ended(JobEnd),
}

/// How a job ended, as the engine judged its results.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct JobEnd {
    /// Every item has a result, and every result is [`ItemResult::ok`].
    pub ok: bool,
    /// The results read, in item order.
    pub results: Vec<ItemResult>,
    /// Why it failed: the first failed item, with its output's tail, or what was wrong with the job's files.
    pub error: Option<String>,
}

impl JobEnd {
    pub fn failed(error: impl Into<String>) -> Self {
        Self {
            ok: false,
            results: Vec::new(),
            error: Some(error.into()),
        }
    }
}

/// The job side of the engine: start, poll and cancel a job step's worker. Calls come from the engine's loop
/// thread. A worker outlives the engine process that started it, so [`Jobs::poll`] works from the step record and
/// the job's directory, not from what this process started.
pub trait Jobs: Send {
    /// Makes the job's directory and starts its worker; returns the step's job record.
    fn start(&mut self, ctx: &Ctx, task: &JobTask) -> Result<StepJob, CasterError>;

    /// How the job is doing; [`JobPoll::Ended`] once, after which the engine stops polling it. It updates the
    /// record's `job.done`.
    fn poll(&mut self, ctx: &Ctx, step: &mut StepRecord) -> JobPoll;

    /// Kills the worker's process tree and the item it runs.
    fn cancel(&mut self, step: &mut StepRecord);

    /// Starts a new worker for the job the step records, whose worker is gone (or never started): a fresh one-time
    /// token for the same `job.json` (the record's digest), in the same directory, so the new worker runs only the
    /// items with no result and fails one an earlier worker started. Returns the step's job record with the new
    /// worker.
    fn restart(&mut self, ctx: &Ctx, step: &StepRecord) -> Result<StepJob, CasterError>;

    /// Whether the job's recorded worker is still alive: its pid runs and started when it was recorded.
    fn alive(&self, job: &StepJob) -> bool {
        process_matches(job.pid, job.pid_started)
    }
}

/// The jobs of an engine that runs none: every start fails. The default of [`crate::Engine::new`]; the binary runs
/// [`ProcessJobs`].
#[derive(Debug, Clone, Copy, Default)]
pub struct NoJobs;

/// The error of [`NoJobs`].
fn no_jobs() -> CasterError {
    CasterError::new(ErrorCode::ProviderUnavailable, "this engine runs no jobs")
}

impl Jobs for NoJobs {
    fn start(&mut self, _ctx: &Ctx, _task: &JobTask) -> Result<StepJob, CasterError> {
        Err(no_jobs())
    }

    fn poll(&mut self, _ctx: &Ctx, _step: &mut StepRecord) -> JobPoll {
        JobPoll::Ended(JobEnd::failed(no_jobs().message))
    }

    fn cancel(&mut self, _step: &mut StepRecord) {}

    fn restart(&mut self, _ctx: &Ctx, _step: &StepRecord) -> Result<StepJob, CasterError> {
        Err(no_jobs())
    }

    fn alive(&self, _job: &StepJob) -> bool {
        false
    }
}

/// The jobs of a real engine: each worker is `<program> job --dir <job dir>`, the engine's own binary.
#[derive(Debug, Clone)]
pub struct ProcessJobs {
    program: PathBuf,
}

impl ProcessJobs {
    /// Workers run `program` (a `caster-engine` binary).
    pub fn new(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
        }
    }

    /// Workers run this executable: the engine starts its own binary's `job` command.
    pub fn current() -> Result<Self, CasterError> {
        std::env::current_exe().map(Self::new).map_err(|e| {
            CasterError::new(
                ErrorCode::Io,
                format!("cannot find the engine's own executable: {}", e.kind()),
            )
        })
    }
}

impl Jobs for ProcessJobs {
    fn start(&mut self, ctx: &Ctx, task: &JobTask) -> Result<StepJob, CasterError> {
        let ops = ctx.project()?.ops_dir.clone();
        let (mut job, nonce) = create(&ops, task, ctx.now())?;
        let dir = files::job_dir(&ops, &task.step);
        let (pid, started) = spawn_worker(&self.program, &dir, &nonce, &ctx.env).inspect_err(|_| {
            let _ = std::fs::remove_file(dir.join(files::JOB_TOKEN_FILE));
        })?;
        job.pid = Some(pid);
        job.pid_started = started;
        Ok(job)
    }

    fn poll(&mut self, ctx: &Ctx, step: &mut StepRecord) -> JobPoll {
        let ops = match ctx.project() {
            Ok(p) => p.ops_dir.clone(),
            Err(e) => return JobPoll::Ended(JobEnd::failed(e.message)),
        };
        let name = step.step.clone();
        let Some(job) = step.job.as_mut() else {
            return JobPoll::Ended(JobEnd::failed("the step records no job"));
        };
        observe(&ops, &name, job, &|j| process_matches(j.pid, j.pid_started))
    }

    fn cancel(&mut self, step: &mut StepRecord) {
        let Some(job) = step.job.as_ref() else {
            return;
        };
        kill_job(&step.step, job);
    }

    fn restart(&mut self, ctx: &Ctx, step: &StepRecord) -> Result<StepJob, CasterError> {
        let ops = ctx.project()?.ops_dir.clone();
        let Some(job) = step.job.as_ref() else {
            return Err(usage("the step records no job"));
        };
        let nonce = rearm(&ops, &step.step, job, ctx.now())?;
        let dir = files::job_dir(&ops, &step.step);
        let (pid, started) = spawn_worker(&self.program, &dir, &nonce, &ctx.env).inspect_err(|_| {
            let _ = std::fs::remove_file(dir.join(files::JOB_TOKEN_FILE));
        })?;
        let mut job = job.clone();
        job.pid = Some(pid);
        job.pid_started = started;
        Ok(job)
    }
}

/// Kills a job's worker, then the item it ran, each only when its pid still started when it was recorded: the
/// worker first, so it starts no other item. On Windows `taskkill /T` already took the item with the worker; on Unix
/// the item leads its own process group. A process that left its tree (Windows) or its group (Unix) is missed
/// (no Job Object: it needs `unsafe` or a crate).
pub fn kill_job(step: &str, job: &StepJob) {
    if let Some(pid) = job.pid.filter(|_| process_matches(job.pid, job.pid_started)) {
        caster_claude::headless::kill_tree(pid);
    }
    let dir = PathBuf::from(&job.dir);
    if dir.file_name().and_then(|n| n.to_str()) != Some(step) {
        return;
    }
    let running: Option<RunningItem> = caster_io::opsfs::read_json(&dir.join(files::JOB_RUNNING_FILE));
    if let Some(r) = running
        && let Some(pid) = r.pid.filter(|_| process_matches(r.pid, r.pid_started))
    {
        caster_claude::headless::kill_tree(pid);
    }
}

fn io_err(what: &str, p: &Path, e: &std::io::Error) -> CasterError {
    CasterError::new(ErrorCode::Io, format!("cannot {what} {}: {}", slash(p), e.kind()))
}

fn usage(msg: impl Into<String>) -> CasterError {
    CasterError::new(ErrorCode::Usage, msg)
}

/// A path with forward slashes.
fn slash(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// A link: a symbolic link, or on Windows any reparse point (a junction, a mount point).
fn is_link(m: &std::fs::Metadata) -> bool {
    if m.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    false
}

/// A real directory (not a link to one).
fn real_dir(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && !is_link(&m))
}

/// A step ID as one plain path component.
fn step_ok(step: &str) -> bool {
    !step.is_empty()
        && step.len() <= 200
        && step != "."
        && step != ".."
        && step
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

fn one_line(s: &str) -> bool {
    !s.chars().any(char::is_control)
}

fn var_name_ok(k: &str) -> bool {
    !k.is_empty() && !k.contains('=') && !k.contains('\0')
}

/// A variable no worker or item gets: one of [`NEVER_PASSED`], or any caster token (`CASTER_` and `TOKEN` in its name,
/// in any case), so a token added later is covered too.
fn never_passed(k: &str) -> bool {
    let upper = k.to_ascii_uppercase();
    NEVER_PASSED.iter().any(|n| n.eq_ignore_ascii_case(k)) || (upper.starts_with("CASTER_") && upper.contains("TOKEN"))
}

/// Refuses a job the worker must not run: its version, its step, and each item's name, program, arguments,
/// working directory, environment and timeout.
pub fn check(spec: &JobSpec) -> Result<(), CasterError> {
    if spec.v != JOB_FILES_VERSION {
        return Err(usage(format!(
            "job.json is version {}, this engine reads {JOB_FILES_VERSION}",
            spec.v
        )));
    }
    if !step_ok(&spec.step) {
        return Err(usage("a job's step must be one plain path component"));
    }
    if spec.items.is_empty() || spec.items.len() > MAX_ITEMS {
        return Err(usage(format!("a job has 1 to {MAX_ITEMS} items")));
    }
    if let Some(job) = &spec.proof {
        crate::proof::check_job(job).map_err(|why| usage(format!("job.json: {why}")))?;
    }
    let mut names = BTreeSet::new();
    for (i, item) in spec.items.iter().enumerate() {
        let n = i + 1;
        let bad = |why: &str| usage(format!("job item {n}: {why}"));
        let name = item.name.trim();
        if name.is_empty() || name.chars().count() > 200 || !one_line(&item.name) {
            return Err(bad("its name must be one line of 1 to 200 characters"));
        }
        if !names.insert(name.to_string()) {
            return Err(bad("its name is another item's"));
        }
        if item.timeout_secs == 0 || item.timeout_secs > MAX_TIMEOUT_SECS {
            return Err(bad(&format!("its timeout must be 1 to {MAX_TIMEOUT_SECS} seconds")));
        }
        match (&spec.proof, &item.run) {
            (Some(_), Some(run)) => {
                if !item.program.is_empty() || !item.argv.is_empty() || !item.cwd.is_empty() {
                    return Err(bad("a proof run names no program, argument or directory"));
                }
                crate::proof::check_run(u32::try_from(i + 1).unwrap_or(u32::MAX), name, run)
                    .map_err(|why| bad(&why))?;
                // A judge reads a source run on the same commit: the integration head's for a base run.
                let source = run
                    .from
                    .and_then(|f| (f as usize).checked_sub(1))
                    .and_then(|k| spec.items.get(k));
                if source.is_some_and(|s| s.run.as_ref().is_none_or(|s| s.base != run.base)) {
                    return Err(bad("its source runs on another commit"));
                }
                continue;
            }
            (None, None) => {}
            _ => return Err(bad("a proof job's items are proof runs, and only a proof job's")),
        }
        let program = Path::new(&item.program);
        let bare = !item.program.contains(['/', '\\']);
        if item.program.trim().is_empty() || !one_line(&item.program) || !(program.is_absolute() || bare) {
            return Err(bad("its program must be one line: an absolute path, or a bare name"));
        }
        if item.argv.iter().any(|a| a.contains('\0')) {
            return Err(bad("an argument holds a NUL"));
        }
        let cwd = Path::new(&item.cwd);
        if !cwd.is_absolute() || !one_line(&item.cwd) || cwd.components().any(|c| c == Component::ParentDir) {
            return Err(bad("its working directory must be an absolute path with no `..`"));
        }
        let (named, set): (Vec<&String>, &BTreeMap<String, String>) = match &item.env {
            JobEnv::Clear { keep, set } => (keep.iter().collect(), set),
            JobEnv::Overlay { set, remove } => (remove.iter().collect(), set),
        };
        for k in named.into_iter().chain(set.keys()) {
            if !var_name_ok(k) {
                return Err(bad(&format!("`{k}` is not a variable name")));
            }
            if never_passed(k) {
                return Err(bad(&format!("`{k}` never reaches an item")));
            }
        }
        if set.values().any(|v| v.contains('\0')) {
            return Err(bad("a variable's value holds a NUL"));
        }
    }
    Ok(())
}

/// `job.json` as the engine writes it (pretty JSON and a newline), and its SHA-256.
fn spec_bytes(spec: &JobSpec) -> Result<(Vec<u8>, String), CasterError> {
    let mut bytes = serde_json::to_vec_pretty(spec)
        .map_err(|_| CasterError::new(ErrorCode::Internal, "cannot serialise job.json"))?;
    bytes.push(b'\n');
    let digest = caster_io::fsx::sha256_hex(&bytes);
    Ok((bytes, digest))
}

/// The job record a step holds before its worker starts: the directory [`create`] makes for the task, the digest of
/// the `job.json` it writes, and the item count; no worker. Nothing is written. The engine records it first, so a
/// recovery after a crash during the start finds the job's directory ([`rearm`]) instead of a step that names none.
pub fn planned(ops: &Path, task: &JobTask) -> Result<StepJob, CasterError> {
    let spec = task.spec();
    check(&spec)?;
    let (_, digest) = spec_bytes(&spec)?;
    let mut job = StepJob::default();
    job.dir = slash(&files::job_dir(ops, &task.step));
    job.digest = digest;
    job.items = u32::try_from(spec.items.len()).unwrap_or(u32::MAX);
    Ok(job)
}

/// A fresh one-time token for the job a step records, whose worker is gone: the directory must be
/// `@ops/engine/jobs/<step>`, the record's and a real directory, and its `job.json` the one the record's digest names.
/// Returns the nonce. A token left from before is replaced.
pub fn rearm(ops: &Path, step: &str, job: &StepJob, now: DateTime<Utc>) -> Result<String, CasterError> {
    let dir = files::job_dir(ops, step);
    let denied = |why: String| CasterError::new(ErrorCode::PolicyDenied, why);
    if !step_ok(step) || job.dir.replace('\\', "/") != slash(&dir) || !real_dir(&dir) {
        return Err(denied(
            "the step's job directory is not one the engine made for it".into(),
        ));
    }
    load_spec(&dir, &job.digest).map_err(denied)?;
    let nonce = caster_adopt::try_nonce()?;
    files::write_job_token(&dir, &JobToken::new(nonce.clone(), job.digest.clone(), now))?;
    Ok(nonce)
}

/// Makes a new job's directory `@ops/engine/jobs/<step>/` (refused when it exists: the engine reads results only
/// from a directory it made), writes `job.json` create-new and the worker's one-time token. Returns the step's job
/// record (no worker yet) and the token's nonce.
pub fn create(ops: &Path, task: &JobTask, now: DateTime<Utc>) -> Result<(StepJob, String), CasterError> {
    let spec = task.spec();
    check(&spec)?;
    let jobs = files::jobs_dir(ops);
    std::fs::create_dir_all(&jobs).map_err(|e| io_err("create", &jobs, &e))?;
    let dir = files::job_dir(ops, &task.step);
    match std::fs::create_dir(&dir) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(CasterError::new(
                ErrorCode::TxnConflict,
                format!(
                    "a job directory for step {} already exists; the engine starts a job only in a directory it makes",
                    task.step
                ),
            ));
        }
        Err(e) => return Err(io_err("create", &dir, &e)),
    }
    let (bytes, digest) = spec_bytes(&spec)?;
    let path = dir.join(files::JOB_FILE);
    write_new(&path, &bytes).map_err(|e| io_err("write", &path, &e))?;
    let nonce = caster_adopt::try_nonce()?;
    files::write_job_token(&dir, &JobToken::new(nonce.clone(), digest.clone(), now))?;
    let mut job = StepJob::default();
    job.dir = slash(&dir);
    job.digest = digest;
    job.items = u32::try_from(spec.items.len()).unwrap_or(u32::MAX);
    Ok((job, nonce))
}

/// Writes a file that must not exist yet, and syncs it.
fn write_new(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut f = OpenOptions::new().write(true).create_new(true).open(path)?;
    f.write_all(bytes)?;
    f.sync_all()
}

/// The worker's environment: the engine's (as `env` read it) without [`NEVER_PASSED`], plus the job's nonce.
pub fn worker_env(env: &EnvFacts, nonce: &str) -> Vec<(String, String)> {
    let mut vars: Vec<(String, String)> = env
        .vars
        .iter()
        .filter(|(k, _)| !never_passed(k))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect();
    vars.push((JOB_TOKEN_VAR.into(), nonce.into()));
    vars
}

/// Starts `<program> job --dir <dir>` detached, in the job's directory, its output on `worker.log`; returns its
/// pid and start time.
fn spawn_worker(program: &Path, dir: &Path, nonce: &str, env: &EnvFacts) -> Result<(u32, Option<u64>), CasterError> {
    let opts = RunOpts {
        cwd: Some(dir.to_path_buf()),
        timeout: None,
        env: EnvPolicy::Clear {
            keep: Vec::new(),
            set: worker_env(env, nonce),
        },
        stdin: None,
    };
    let dir_arg = dir.to_string_lossy().into_owned();
    let pid = caster_io::proc::spawn_detached(
        &program.to_string_lossy(),
        &["job", "--dir", &dir_arg],
        &opts,
        &dir.join(WORKER_LOG),
    )?;
    Ok((pid, process_started(pid)))
}

/// Reads and checks a job's `job.json`: a real file of at most 1 MiB whose SHA-256 is `digest`, which parses
/// strictly and passes [`check`].
pub fn load_spec(dir: &Path, digest: &str) -> Result<JobSpec, String> {
    let path = dir.join(files::JOB_FILE);
    let meta = std::fs::symlink_metadata(&path).map_err(|_| "the job has no job.json".to_string())?;
    if !meta.is_file() || is_link(&meta) || meta.len() > MAX_JOB_BYTES {
        return Err("the job's job.json is not a file the engine wrote".into());
    }
    let bytes = std::fs::read(&path).map_err(|e| format!("cannot read the job's job.json: {}", e.kind()))?;
    if digest.is_empty() || caster_io::fsx::sha256_hex(&bytes) != digest {
        return Err("the job's job.json changed since the engine wrote it".into());
    }
    let spec: JobSpec = serde_json::from_slice(&bytes).map_err(|e| format!("the job's job.json is invalid: {e}"))?;
    check(&spec).map_err(|e| e.message)?;
    Ok(spec)
}

/// A finished job's `job.json` (checked against `digest`) and the result of every item, in item order: what the
/// engine reads back after the step ended (the environment's re-measure, accepted later). `Err` when the spec does
/// not read or an item has no readable result.
pub(crate) fn finished(dir: &Path, digest: &str) -> Result<(JobSpec, Vec<ItemResult>), String> {
    let spec = load_spec(dir, digest)?;
    let r = read_results(dir, &spec)?;
    if !r.unreadable.is_empty() || r.by_item.iter().any(Option::is_none) {
        return Err("the job's results are not all there".into());
    }
    let results = r.by_item.into_iter().flatten().collect();
    Ok((spec, results))
}

/// The results of a job's directory, by item.
#[derive(Debug, Default)]
struct Results {
    by_item: Vec<Option<ItemResult>>,
    /// Items whose result file does not parse: a result being written, or a malformed one once the worker is gone.
    unreadable: Vec<u32>,
}

/// Reads `results/`: every entry must be a regular file `<n>.json` (canonical `n`, 1 to the item count) of at most
/// 64 KiB, and a result that parses must name its own item's number and name. `Err` for anything else: the job fails
/// whatever its worker does next.
fn read_results(dir: &Path, spec: &JobSpec) -> Result<Results, String> {
    let mut out = Results {
        by_item: vec![None; spec.items.len()],
        unreadable: Vec::new(),
    };
    let rdir = dir.join(files::JOB_RESULTS_DIR);
    match std::fs::symlink_metadata(&rdir) {
        Err(_) => return Ok(out),
        Ok(m) if !m.is_dir() || is_link(&m) => return Err("the job's results are not a directory".into()),
        Ok(_) => {}
    }
    let rd = std::fs::read_dir(&rdir).map_err(|e| format!("cannot read the job's results: {}", e.kind()))?;
    for entry in rd {
        let entry = entry.map_err(|e| format!("cannot read the job's results: {}", e.kind()))?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let extra = || format!("results/{name} is not a result of this job");
        let n: u32 = name
            .strip_suffix(".json")
            .and_then(|s| s.parse().ok())
            .filter(|n: &u32| name == format!("{n}.json"))
            .filter(|n| *n >= 1 && (*n as usize) <= spec.items.len())
            .ok_or_else(extra)?;
        let meta = std::fs::symlink_metadata(entry.path()).map_err(|_| extra())?;
        if !meta.is_file() || is_link(&meta) || meta.len() > MAX_RESULT_BYTES {
            return Err(extra());
        }
        let item = &spec.items[n as usize - 1];
        let parsed = std::fs::read(entry.path())
            .ok()
            .and_then(|b| serde_json::from_slice::<ItemResult>(&b).ok());
        match parsed {
            None => out.unreadable.push(n),
            Some(r) if r.n != n || r.name != item.name => {
                return Err(format!("results/{name} is not item {n}'s result"));
            }
            Some(r) => out.by_item[n as usize - 1] = Some(r),
        }
    }
    out.unreadable.sort_unstable();
    Ok(out)
}

/// What the results decide: an end, or nothing yet.
fn decide(spec: &JobSpec, r: &Results) -> Option<JobEnd> {
    let total = spec.items.len();
    let failed = r.by_item.iter().flatten().find(|x| !x.ok());
    let complete = r.unreadable.is_empty() && r.by_item.iter().all(Option::is_some);
    if !(complete || failed.is_some_and(|_| !spec.keep_going)) {
        return None;
    }
    let results: Vec<ItemResult> = r.by_item.iter().flatten().cloned().collect();
    let error = failed.map(|f| {
        let mut msg = format!("job item {} of {total} ({}) failed ({})", f.n, f.name, f.status_word());
        if !f.tail.trim().is_empty() {
            msg.push('\n');
            msg.push_str(f.tail.trim_end());
        }
        msg
    });
    Some(JobEnd {
        ok: error.is_none(),
        results,
        error,
    })
}

/// How a job is doing, from its directory: the engine's own reading of a job step (any [`Jobs`] implementation that
/// runs `caster-engine job` workers). The directory must be `@ops/engine/jobs/<step>`, the record's, a real
/// directory, and its `job.json` the one the record's digest names. Results decide first (a failed item without
/// `keep_going`, or every item done); else the worker running means [`JobPoll::Running`]; once it is gone, the
/// results are read again (it may have published its last one meanwhile), an unreadable result is a failure, and
/// items left with no result are [`JobPoll::Lost`]. `alive` checks the worker. Sets `job.done`.
pub fn observe(ops: &Path, step: &str, job: &mut StepJob, alive: &dyn Fn(&StepJob) -> bool) -> JobPoll {
    let dir = files::job_dir(ops, step);
    if !step_ok(step) || job.dir.replace('\\', "/") != slash(&dir) || !real_dir(&dir) {
        return JobPoll::Ended(JobEnd::failed(
            "the step's job directory is not one the engine made for it",
        ));
    }
    let spec = match load_spec(&dir, &job.digest) {
        Ok(s) => s,
        Err(why) => return JobPoll::Ended(JobEnd::failed(why)),
    };
    let read = |job: &mut StepJob| -> Result<Results, JobEnd> {
        let r = read_results(&dir, &spec).map_err(JobEnd::failed)?;
        job.done = u32::try_from(r.by_item.iter().flatten().count()).unwrap_or(u32::MAX);
        Ok(r)
    };
    match read(job) {
        Err(end) => return JobPoll::Ended(end),
        Ok(r) => {
            if let Some(end) = decide(&spec, &r) {
                return JobPoll::Ended(end);
            }
        }
    }
    if alive(job) {
        return JobPoll::Running;
    }
    let r = match read(job) {
        Err(end) => return JobPoll::Ended(end),
        Ok(r) => r,
    };
    if let Some(end) = decide(&spec, &r) {
        return JobPoll::Ended(end);
    }
    if let Some(n) = r.unreadable.first() {
        return JobPoll::Ended(JobEnd::failed(format!("results/{n}.json is malformed")));
    }
    JobPoll::Lost
}

/// What one run of the worker did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkReport {
    /// The items it ran, by number.
    pub ran: Vec<u32>,
    /// The items it found a result for, and left as they were.
    pub skipped: Vec<u32>,
    /// The items an earlier worker started and never finished, which it failed without running them.
    pub interrupted: Vec<u32>,
    /// The failed item it stopped at, without `keep_going`.
    pub stopped_at: Option<u32>,
}

/// `caster-engine job --dir <dir>`: the worker. It consumes the job's token with the nonce in `CASTER_JOB_TOKEN`
/// (refused without the engine's token: `POLICY_DENIED`), checks `job.json` against the token's digest, kills an item
/// a dead worker left running, then runs each item that has no result, in order, and publishes each result
/// create-new. An item that has a result is never run again, nor one an earlier worker started (`started/<n>`) and
/// never finished: it gets a failed result ([`INTERRUPTED`]). Without `keep_going`, a failed or malformed result,
/// found or written, stops the job.
pub fn work(dir: &Path, env: &EnvFacts, now: DateTime<Utc>) -> Result<WorkReport, CasterError> {
    let nonce = env.get(JOB_TOKEN_VAR).unwrap_or_default();
    let token = files::consume_job_token(dir, nonce, now)?;
    let denied = |why: String| CasterError::new(ErrorCode::PolicyDenied, why);
    let spec = load_spec(dir, &token.digest).map_err(denied)?;
    if dir.file_name().and_then(|n| n.to_str()) != Some(spec.step.as_str()) {
        return Err(denied("the job's directory is not its step's".into()));
    }
    for sub in [files::JOB_RESULTS_DIR, TMP_DIR, LOGS_DIR, STARTED_DIR] {
        let d = dir.join(sub);
        std::fs::create_dir_all(&d).map_err(|e| io_err("create", &d, &e))?;
    }
    // An item a dead worker left running (on Unix it leads its own process group) is killed first, when its pid
    // still started at its recorded time.
    let running_path = dir.join(files::JOB_RUNNING_FILE);
    let left: Option<RunningItem> = caster_io::opsfs::read_json(&running_path);
    if let Some(r) = left
        && let Some(pid) = r.pid.filter(|_| process_matches(r.pid, r.pid_started))
    {
        caster_claude::headless::kill_tree(pid);
    }
    let _ = std::fs::remove_file(&running_path);
    let mut report = WorkReport::default();
    for (i, item) in spec.items.iter().enumerate() {
        let n = u32::try_from(i + 1).unwrap_or(u32::MAX);
        let path = files::job_result_path(dir, n);
        if std::fs::symlink_metadata(&path).is_ok() {
            report.skipped.push(n);
            let ok = std::fs::read(&path)
                .ok()
                .and_then(|b| serde_json::from_slice::<ItemResult>(&b).ok())
                .is_some_and(|r| r.n == n && r.name == item.name && r.ok());
            if !ok && !spec.keep_going {
                report.stopped_at = Some(n);
                break;
            }
            continue;
        }
        let started = dir.join(STARTED_DIR).join(n.to_string());
        let result = match write_new(&started, b"") {
            Ok(()) => {
                report.ran.push(n);
                match (&spec.proof, &item.run) {
                    (Some(job), Some(run)) => crate::proof::work_run(dir, &spec, job, n, item, run, env),
                    _ => run_item(dir, n, item, env),
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                report.interrupted.push(n);
                ItemResult {
                    n,
                    name: item.name.clone(),
                    error: Some(INTERRUPTED.into()),
                    ended_at: Some(Utc::now()),
                    ..ItemResult::default()
                }
            }
            Err(e) => return Err(io_err("write", &started, &e)),
        };
        publish(dir, n, &result)?;
        if !result.ok() && !spec.keep_going {
            report.stopped_at = Some(n);
            break;
        }
    }
    Ok(report)
}

/// Builds an item's environment on `cmd` from the worker's `env`: always from nothing, never with [`NEVER_PASSED`].
fn apply_env(cmd: &mut Command, policy: &JobEnv, env: &EnvFacts) {
    cmd.env_clear();
    let named = |list: &[String], k: &str| list.iter().any(|x| x.eq_ignore_ascii_case(k));
    let (inherit, set): (Vec<(&String, &String)>, &BTreeMap<String, String>) = match policy {
        JobEnv::Clear { keep, set } => (env.vars.iter().filter(|(k, _)| named(keep, k)).collect(), set),
        JobEnv::Overlay { set, remove } => (env.vars.iter().filter(|(k, _)| !named(remove, k)).collect(), set),
    };
    for (k, v) in inherit.into_iter().chain(set) {
        if !never_passed(k) && var_name_ok(k) {
            cmd.env(k, v);
        }
    }
}

/// On Unix, the item leads a process group of its own, so its timeout kills the group (everything it started that
/// stayed in it) and not the worker. Windows needs nothing: `taskkill /T` follows the parent links.
fn own_process_group(cmd: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(not(unix))]
    let _ = cmd;
}

/// Names item `n`'s process in the job's `running.json` while it runs ([`RunningItem`]), so a kill of the worker,
/// or the next worker, ends it too.
pub(crate) fn note_running(dir: &Path, n: u32, pid: u32) {
    let running = RunningItem {
        n,
        pid: Some(pid),
        pid_started: process_started(pid),
    };
    let _ = caster_io::opsfs::write_json(&dir.join(files::JOB_RUNNING_FILE), &running);
}

/// Removes the job's `running.json`: no item process runs.
pub(crate) fn clear_running(dir: &Path) {
    let _ = std::fs::remove_file(dir.join(files::JOB_RUNNING_FILE));
}

/// Runs one item to its end or its timeout, its output on `logs/<n>.log`, and returns its result. While it runs,
/// `running.json` names it.
fn run_item(dir: &Path, n: u32, item: &JobItem, env: &EnvFacts) -> ItemResult {
    let mut r = ItemResult {
        n,
        name: item.name.clone(),
        started_at: Some(Utc::now()),
        ..ItemResult::default()
    };
    let log_path = dir.join(LOGS_DIR).join(format!("{n}.log"));
    let streams = File::create(&log_path).and_then(|f| f.try_clone().map(|g| (f, g)));
    let Ok((out, errs)) = streams else {
        r.error = Some("cannot write the item's log".into());
        r.ended_at = Some(Utc::now());
        return r;
    };
    if !Path::new(&item.cwd).is_dir() {
        r.error = Some(format!("no directory {}", item.cwd.replace('\\', "/")));
        r.ended_at = Some(Utc::now());
        return r;
    }
    let mut cmd = Command::new(&item.program);
    cmd.args(&item.argv)
        .current_dir(&item.cwd)
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(errs);
    apply_env(&mut cmd, &item.env, env);
    caster_io::proc::hide_window(&mut cmd);
    own_process_group(&mut cmd);
    let spawned = cmd.spawn();
    drop(cmd);
    let mut child = match spawned {
        Ok(c) => c,
        Err(e) => {
            r.error = Some(format!("cannot start {}: {}", item.program, e.kind()));
            r.ended_at = Some(Utc::now());
            return r;
        }
    };
    let pid = child.id();
    let running_path = dir.join(files::JOB_RUNNING_FILE);
    let running = RunningItem {
        n,
        pid: Some(pid),
        pid_started: process_started(pid),
    };
    let _ = caster_io::opsfs::write_json(&running_path, &running);
    let deadline = Instant::now() + Duration::from_secs(item.timeout_secs);
    let mut nap = Duration::from_millis(5);
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                r.code = status.code();
                break;
            }
            Ok(None) => {}
            Err(e) => {
                caster_claude::headless::kill_tree(pid);
                let _ = child.kill();
                let _ = child.wait();
                r.error = Some(format!("cannot wait for the item: {}", e.kind()));
                break;
            }
        }
        let now = Instant::now();
        if now >= deadline {
            // The child is not reaped yet, so its pid is still its own.
            caster_claude::headless::kill_tree(pid);
            let _ = child.kill();
            let _ = child.wait();
            r.timed_out = true;
            break;
        }
        std::thread::sleep(nap.min(deadline - now));
        nap = (nap * 2).min(Duration::from_millis(200));
    }
    let _ = std::fs::remove_file(&running_path);
    r.ended_at = Some(Utc::now());
    r.tail = tail_of(&log_path);
    r
}

/// The last lines of an item's output: at most [`TAIL_LINES`] lines and [`TAIL_MAX_CHARS`] characters, control
/// characters but tabs dropped, secrets redacted over the whole window read and again over the lines kept.
fn tail_of(log: &Path) -> String {
    let Ok(text) = caster_io::fsx::tail(log, TAIL_READ_BYTES) else {
        return String::new();
    };
    // The whole window first, so a secret whose header lies before the last lines is still found.
    let text = caster_formats::secrets::redact(&text);
    let lines: Vec<String> = text
        .lines()
        .map(|l| l.chars().filter(|c| *c == '\t' || !c.is_control()).collect::<String>())
        .filter(|l| !l.trim().is_empty())
        .collect();
    let start = lines.len().saturating_sub(TAIL_LINES);
    let joined = caster_formats::secrets::redact(&lines[start..].join("\n"));
    let count = joined.chars().count();
    if count <= TAIL_MAX_CHARS {
        return joined;
    }
    joined.chars().skip(count - TAIL_MAX_CHARS).collect()
}

/// Publishes item `n`'s result create-new: written whole to `tmp/`, then hard-linked to `results/<n>.json`, which
/// fails when that name exists, so a reader never sees half a result and none is replaced. Where hard links are not
/// supported, a plain create-new write, which a reader may see half written (unreadable: not yet while the worker
/// lives, a failure once it is gone). Returns whether this call wrote it; a result already there is left as it is.
fn publish(dir: &Path, n: u32, r: &ItemResult) -> Result<bool, CasterError> {
    let mut bytes = serde_json::to_vec_pretty(r)
        .map_err(|_| CasterError::new(ErrorCode::Internal, "cannot serialise a job result"))?;
    bytes.push(b'\n');
    let path = files::job_result_path(dir, n);
    let tmp = dir.join(TMP_DIR).join(format!("{n}-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    write_new(&tmp, &bytes).map_err(|e| io_err("write", &tmp, &e))?;
    let out = match std::fs::hard_link(&tmp, &path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        Err(_) => match write_new(&path, &bytes) {
            Ok(()) => Ok(true),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
            Err(e) => Err(io_err("write", &path, &e)),
        },
    };
    let _ = std::fs::remove_file(&tmp);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str) -> JobItem {
        let cwd = if cfg!(windows) { "C:/work" } else { "/work" };
        JobItem::new(name, "prog", cwd, 10)
    }

    fn spec(items: Vec<JobItem>) -> JobSpec {
        JobSpec {
            v: JOB_FILES_VERSION,
            step: "20260101-0001-worktree-G1-S1".into(),
            items,
            keep_going: false,
            proof: None,
        }
    }

    #[test]
    fn job_spec_check_refuses_what_a_worker_must_not_run() {
        check(&spec(vec![item("a"), item("b")])).unwrap();
        let refused = |s: JobSpec| check(&s).unwrap_err().message;
        assert!(refused(spec(vec![])).contains("1 to"));
        assert!(refused(spec(vec![item("a"), item("a")])).contains("another item's"));
        let mut s = spec(vec![item("a")]);
        s.step = "../x".into();
        assert!(refused(s).contains("plain path component"));
        let mut i = item("a");
        i.cwd = "relative/dir".into();
        assert!(refused(spec(vec![i])).contains("absolute"));
        let mut i = item("a");
        i.cwd = if cfg!(windows) { "C:/work/../x" } else { "/work/../x" }.into();
        assert!(refused(spec(vec![i])).contains("`..`"));
        let mut i = item("a");
        i.timeout_secs = 0;
        assert!(refused(spec(vec![i])).contains("timeout"));
        let mut i = item("a");
        i.name = "two\nlines".into();
        assert!(refused(spec(vec![i])).contains("one line"));
        for var in [JOB_TOKEN_VAR, "caster_engine_token"] {
            let mut i = item("a");
            i.env = JobEnv::Clear {
                keep: vec![var.into()],
                set: BTreeMap::new(),
            };
            assert!(refused(spec(vec![i])).contains("never reaches"), "{var}");
        }
        let mut i = item("a");
        i.env = JobEnv::Overlay {
            set: [("CASTER_LATER_TOKEN".to_string(), "x".to_string())].into(),
            remove: Vec::new(),
        };
        assert!(refused(spec(vec![i])).contains("never reaches"), "any caster token");
        let mut i = item("a");
        i.env = JobEnv::Overlay {
            set: [("A=B".to_string(), "x".to_string())].into(),
            remove: Vec::new(),
        };
        assert!(refused(spec(vec![i])).contains("not a variable name"));
        let mut i = item("a");
        i.program = "tools/run".into();
        assert!(
            refused(spec(vec![i])).contains("a bare name"),
            "a relative path resolves differently per OS"
        );
        let mut i = item("a");
        i.program = "sh".into();
        check(&spec(vec![i])).unwrap();
    }

    #[test]
    fn job_spec_parses_strictly_and_env_defaults_to_clear() {
        let text = r#"{"v":1,"step":"s","items":[{"name":"a","program":"p","cwd":"/w","timeout_secs":5}]}"#;
        let s: JobSpec = serde_json::from_str(text).unwrap();
        assert_eq!(s.items[0].env, JobEnv::default());
        assert!(!s.keep_going);
        let extra = r#"{"v":1,"step":"s","items":[],"pass":true}"#;
        assert!(serde_json::from_str::<JobSpec>(extra).is_err());
        let env = r#"{"policy":"clear","keep":["PATH"],"inherit":true}"#;
        assert!(serde_json::from_str::<JobEnv>(env).is_err());
        let env = r#"{"policy":"overlay","remove":["GIT_DIR"]}"#;
        assert!(matches!(
            serde_json::from_str::<JobEnv>(env).unwrap(),
            JobEnv::Overlay { .. }
        ));
        let result = r#"{"n":1,"name":"a","code":0,"timed_out":false,"ok":true}"#;
        assert!(
            serde_json::from_str::<ItemResult>(result).is_err(),
            "no result says pass"
        );
        let result = r#"{"n":1,"name":"a","code":0}"#;
        assert!(
            serde_json::from_str::<ItemResult>(result).is_err(),
            "timed_out is required"
        );
    }

    #[test]
    fn job_item_env_never_passes_a_token_and_clear_keeps_only_named() {
        let env = EnvFacts::from_vars(
            [
                ("PATH".to_string(), "/bin".to_string()),
                ("HOME".to_string(), "/h".to_string()),
                (JOB_TOKEN_VAR.to_string(), "n0nce".to_string()),
                ("CASTER_ENGINE_TOKEN".to_string(), "e".to_string()),
            ]
            .into(),
            false,
            false,
        );
        let vars = worker_env(&env, "fresh");
        assert!(vars.contains(&(JOB_TOKEN_VAR.to_string(), "fresh".to_string())));
        assert!(!vars.iter().any(|(k, v)| k == "CASTER_ENGINE_TOKEN" || v == "n0nce"));

        let envs = |policy: JobEnv| {
            let mut cmd = Command::new("x");
            apply_env(&mut cmd, &policy, &env);
            let mut got: Vec<(String, Option<String>)> = cmd
                .get_envs()
                .map(|(k, v)| {
                    (
                        k.to_string_lossy().into_owned(),
                        v.map(|v| v.to_string_lossy().into_owned()),
                    )
                })
                .collect();
            got.sort();
            got
        };
        let clear = envs(JobEnv::Clear {
            keep: vec!["path".into()],
            set: [("X".to_string(), "1".to_string())].into(),
        });
        let names: Vec<&str> = clear
            .iter()
            .filter(|(_, v)| v.is_some())
            .map(|(k, _)| k.as_str())
            .collect();
        assert_eq!(names, ["PATH", "X"]);
        let overlay = envs(JobEnv::Overlay {
            set: BTreeMap::new(),
            remove: vec!["HOME".into()],
        });
        let names: Vec<&str> = overlay
            .iter()
            .filter(|(_, v)| v.is_some())
            .map(|(k, _)| k.as_str())
            .collect();
        assert_eq!(names, ["PATH"], "the tokens never pass, HOME was removed");
    }
}
