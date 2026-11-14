//! caster-exec: secondary executors (architecture §7.8, §12): the adapters (`kimi`, `codex`, `generic`), the
//! sandboxed clone, the scrubbed child environment, the guard spec and install, runs and fetch-back, and the EXE
//! doctor checks.
//!
//! The signatures are frozen by the bootstrap; slice A1 implements the bodies (build plan §1.2).
//!
//! An executor lives in five layers (R-EXEC-01): a separate sparse clone, an isolated home, a scrubbed
//! environment with an allowlisted PATH and a redirected HOME, the neutral guard, and fetch-back by the primary
//! only. The leak lint covers everything the executor can see.

mod adapters;
mod childenv;
mod doctor;
mod git;
mod install;
mod leak;
mod ops;
pub mod paths;
pub mod quota;
mod run;
mod sandbox;
mod shim;
mod smoke;
mod stream;

pub use adapters::{AdapterOpts, adapter_with, launcher_name, vendor_config};
pub use install::{InstallOpts, install};
pub use ops::*;
pub use paths::{Resolved, resolve};
pub use run::DEFAULT_TIMEOUT;
pub use sandbox::{DISABLED_PUSH_URL, prepare_branch, sparse_patterns};
pub use smoke::smoke;
pub use stream::handoff_from_text;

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
pub fn adapter(kind: &str) -> Option<Box<dyn Executor>> {
    adapter_with(kind, AdapterOpts::default())
}

/// Creates or refreshes the executor's clone, including the non-cone sparse checkout (§12.2).
pub fn clone_for(ctx: &Ctx, env: &ExecEnv) -> Result<(), CasterError> {
    sandbox::clone_for(ctx, env)
}

/// The allowlisted PATH with the shim dir, and the redirected HOME (§12.2).
pub fn child_env(ctx: &Ctx, env: &ExecEnv) -> Result<ChildEnv, CasterError> {
    childenv::child_env(ctx, env)
}

/// The guard's spec: the clone as the only writable root; no secret paths, no ops or vendor roots (§12.2).
pub fn guard_spec(ctx: &Ctx, env: &ExecEnv) -> GuardSpec {
    sandbox::guard_spec(ctx, env)
}

/// A foreground run holding the run lock (§12.3).
pub fn run(ctx: &Ctx, req: &RunRequest) -> Result<RunSummary, CasterError> {
    run::run(ctx, req)
}

/// `git fetch <clone> +refs/heads/<name>/<ID>:refs/caster/<name>/<ID>`; returns the fetched SHA.
pub fn fetch_back(ctx: &Ctx, env: &ExecEnv, id: &SliceId) -> Result<String, CasterError> {
    sandbox::fetch_back(ctx, env, id)
}

/// The EXE doctor checks (`EXE001` … `EXE005`), aggregated by the `caster` lib.
pub fn doctor_checks() -> Vec<Box<dyn DoctorCheck>> {
    doctor::checks()
}

/// The leak findings of the clone's visible tree (doctor `EXE003`, `executor clone`, `run`).
pub fn tree_leaks(ctx: &Ctx, env: &ExecEnv) -> Result<Vec<caster_contracts::flow::LintFinding>, CasterError> {
    leak::scan_tree(ctx, env)
}

/// The leak findings of one text the executor will see (§12.4): the static terms, the primary's paths (its
/// repository, ops dir and root, agent home and user config dir) and the executor's `forbidden_terms`, with the
/// executor's own clone and home masked. `what` names the file in each message.
pub fn leaks(ctx: &Ctx, env: &ExecEnv, what: &str, text: &str) -> Vec<caster_contracts::flow::LintFinding> {
    leak::scan(ctx, env, what, text)
}
