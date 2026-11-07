//! caster-exec: secondary executors (architecture §7.8, §12): the adapters (`kimi`, `codex`, `generic`), the
//! sandboxed clone, the scrubbed child environment, the guard spec and install, runs and fetch-back, and the EXE
//! doctor checks.
//!
//! The signatures are frozen by the bootstrap; slice A1 implements the bodies (build plan §1.2).

mod ops;

pub use ops::*;

use caster_contracts::CasterError;
use caster_contracts::adopt::CheckResult;
use caster_contracts::config::ProjectExecutor;
use caster_contracts::exec::{ExecEvent, RunSummary};
use caster_contracts::ids::SliceId;
use caster_io::fsx::Txn;
use caster_op::{Ctx, DoctorCheck, QuotaSource};
use caster_policy::{GuardSpec, PolicySpec};
use chrono::{DateTime, Utc};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::Duration;

/// One preflight finding of an adapter.
pub type Check = CheckResult;

/// An executor adapter.
pub trait Executor: Send + Sync {
    /// `kimi`, `codex` or `generic`.
    fn kind(&self) -> &'static str;
    /// What must hold before a run: the CLI resolves, the home exists, the guard is installed.
    fn preflight(&self, env: &ExecEnv) -> Vec<Check>;
    /// Adds the managed block and the guard copy to `txn` (§12.2 item 4).
    fn install(&self, env: &ExecEnv, policy: &PolicySpec, txn: &mut Txn) -> Result<(), CasterError>;
    /// The vendor command for a run; cwd is the clone, the environment is set per §12.2.
    fn command(&self, run: &RunRequest) -> Result<std::process::Command, CasterError>;
    /// One line of the vendor's stream.
    fn parse_line(&self, line: &str) -> Option<ExecEvent>;
    fn summarize(&self, events: &[ExecEvent], meta: &RunMeta) -> RunSummary;
    /// The vendor's quota, when the adapter has one.
    fn quota(&self, env: &ExecEnv) -> Option<Box<dyn QuotaSource>>;
}

/// One executor's project and machine facts together.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ExecEnv {
    pub name: String,
    /// The separate clone; never a worktree of the primary.
    pub clone: PathBuf,
    /// The isolated vendor home.
    pub home: PathBuf,
    pub cli: String,
    /// `[executors.<name>]` of the project.
    pub project: ProjectExecutor,
    /// `git.integration`.
    pub integration: String,
    /// Toolchain binaries linked into the PATH shim.
    pub tools: Vec<String>,
    pub path_extra: Vec<PathBuf>,
    pub env_pass: Vec<String>,
}

/// One run of a slice on an executor.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct RunRequest {
    pub env: ExecEnv,
    pub id: SliceId,
    /// The rendered executor brief, inside the clone's scratch.
    pub brief: PathBuf,
    pub timeout: Duration,
}

/// What a run's summary needs besides its events.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct RunMeta {
    pub executor: String,
    pub id: String,
    pub started_at: DateTime<Utc>,
    pub ended_at: Option<DateTime<Utc>>,
    pub exit: Option<i32>,
    pub timed_out: bool,
    /// The executor branch's head after the run.
    pub branch_head: Option<String>,
}

/// The scrubbed environment of an executor child (§12.2 item 3): passed whole, with `EnvPolicy::Clear`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ChildEnv {
    /// Every variable the child gets, `PATH` included.
    pub vars: BTreeMap<String, String>,
    /// The allowlisted PATH, in order: the system dirs, `path_extra`, the shim dir.
    pub path: Vec<PathBuf>,
    /// `<exec home>/caster/bin/`.
    pub shim_dir: PathBuf,
    /// `<exec home>/user/`: the child's `HOME` and `USERPROFILE`.
    pub home: PathBuf,
}

/// The adapter of a kind: `kimi`, `codex` or `generic`.
pub fn adapter(_kind: &str) -> Option<Box<dyn Executor>> {
    todo!("A1")
}

/// Creates or refreshes the executor's clone, including the non-cone sparse checkout (§12.2).
pub fn clone_for(_ctx: &Ctx, _env: &ExecEnv) -> Result<(), CasterError> {
    todo!("A1")
}

/// The allowlisted PATH with the shim dir, and the redirected HOME (§12.2).
pub fn child_env(_ctx: &Ctx, _env: &ExecEnv) -> Result<ChildEnv, CasterError> {
    todo!("A1")
}

/// The guard's spec: the clone as the only writable root; no secret paths, no ops or vendor roots (§12.2).
pub fn guard_spec(_ctx: &Ctx, _env: &ExecEnv) -> GuardSpec {
    todo!("A1")
}

/// A foreground run holding the run lock (§12.3).
pub fn run(_ctx: &Ctx, _req: &RunRequest) -> Result<RunSummary, CasterError> {
    todo!("A1")
}

/// `git fetch <clone> +refs/heads/<name>/<ID>:refs/caster/<name>/<ID>`; returns the fetched SHA.
pub fn fetch_back(_ctx: &Ctx, _env: &ExecEnv, _id: &SliceId) -> Result<String, CasterError> {
    todo!("A1")
}

/// The EXE doctor checks, aggregated by the `caster` lib. Empty until slice A1 writes them.
pub fn doctor_checks() -> Vec<Box<dyn DoctorCheck>> {
    Vec::new()
}
