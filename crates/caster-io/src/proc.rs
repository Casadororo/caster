//! Running processes: no console window, UTF-8 decoded lossily, timeouts, a cleared environment for executors,
//! and detached children.

use caster_contracts::CasterError;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// How a child process runs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunOpts {
    pub cwd: Option<PathBuf>,
    pub timeout: Option<Duration>,
    pub env: EnvPolicy,
    /// Bytes written to the child's stdin, which is then closed.
    pub stdin: Option<Vec<u8>>,
}

/// The child's environment.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum EnvPolicy {
    /// This process's environment.
    #[default]
    Inherit,
    /// This process's environment without `remove`, plus `set`.
    Overlay {
        set: Vec<(String, String)>,
        remove: Vec<String>,
    },
    /// Only the variables named in `keep` (when present), plus `set` (architecture §12.2).
    Clear {
        keep: Vec<String>,
        set: Vec<(String, String)>,
    },
}

/// A finished child.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Output {
    /// The exit code; `None` when the child was killed (or timed out).
    pub code: Option<i32>,
    /// Decoded lossily as UTF-8.
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
}

impl Output {
    /// Exit code 0 within the timeout.
    pub fn success(&self) -> bool {
        self.code == Some(0) && !self.timed_out
    }
}

/// Runs a program to completion.
pub fn run(_program: &str, _args: &[&str], _o: &RunOpts) -> Result<Output, CasterError> {
    todo!("F2")
}

/// Starts a program that outlives this process, with stdout and stderr appended to `log`, and returns its pid.
/// Unix: `setsid`. Windows: `DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB`, retried
/// without breakaway when the job forbids it (V14).
pub fn spawn_detached(_program: &str, _args: &[&str], _o: &RunOpts, _log: &Path) -> Result<u32, CasterError> {
    todo!("F2")
}

/// Whether a process with this pid is alive.
pub fn pid_alive(_pid: u32) -> bool {
    todo!("F2")
}

/// Keeps a child from opening a console window on Windows; a no-op elsewhere.
pub fn hide_window(_cmd: &mut std::process::Command) {
    todo!("F2")
}
