//! caster-claude: the Claude Code provider and the `measure.*` ops (architecture §7.7).
//!
//! This is the only crate that reads Claude Code data (files under the Claude home, credentials, transcripts,
//! the output of the `claude` CLI) or spawns `claude` (architecture §2). Other crates reach it through the
//! provider traits of caster-op, which the `caster` lib wires to the types here.
//!
//! The signatures are frozen by the bootstrap; slice F5 implements the bodies (build plan §1.2).

pub mod context;
pub mod cost;
pub mod forks;
mod ops;
pub mod orchestrator;
pub mod subagents;
pub mod timeline;
pub mod transcript;

pub use ops::*;

use caster_contracts::CasterError;
use caster_contracts::adopt::{PluginInfo, Scope};
use caster_contracts::config::UserConfig;
use caster_contracts::economy::Usage;
use caster_contracts::measure::AgentCost;
use caster_contracts::session::{LaunchRequest, LaunchedSession, SessionInfo, SubagentInfo};
use caster_op::{EnvFacts, PluginSource, QuotaSource, SessionLauncher, SessionSource, TranscriptSource};
use std::path::{Path, PathBuf};

/// The Claude Code home: `$CLAUDE_CONFIG_DIR`, else the user config's `[claude] home`, else `~/.claude`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaudeHome {
    pub root: PathBuf,
}

impl ClaudeHome {
    /// Resolves the home; the environment is read through `env` (§2).
    pub fn locate(_user: &UserConfig, _env: &EnvFacts) -> Self {
        todo!("F5")
    }
}

/// Sessions from `claude agents --json --all`, with `jobs/*/state.json` as the fallback.
#[derive(Debug, Clone)]
pub struct ClaudeSessions {
    home: ClaudeHome,
    cli: String,
}

impl ClaudeSessions {
    /// Wires the provider; nothing runs until it is used.
    pub fn new(home: ClaudeHome, cli: impl Into<String>) -> Self {
        Self { home, cli: cli.into() }
    }

    pub fn home(&self) -> &ClaudeHome {
        &self.home
    }

    pub fn cli(&self) -> &str {
        &self.cli
    }
}

impl SessionSource for ClaudeSessions {
    fn sessions(&self, _all: bool) -> Result<Vec<SessionInfo>, CasterError> {
        todo!("F5")
    }

    fn subagents(&self, _session_id: &str) -> Result<Vec<SubagentInfo>, CasterError> {
        todo!("F5")
    }
}

/// Transcript costs and idle times.
#[derive(Debug, Clone, Copy, Default)]
pub struct ClaudeTranscripts;

impl TranscriptSource for ClaudeTranscripts {
    fn cost(&self, _path: &Path) -> Result<AgentCost, CasterError> {
        todo!("F5")
    }

    fn idle_minutes(&self, _path: &Path) -> Option<f64> {
        todo!("F5")
    }
}

/// Every `claude plugin …` call: list, marketplace add and remove, install, update, uninstall, validate.
#[derive(Debug, Clone)]
pub struct ClaudePlugins {
    cli: String,
}

impl ClaudePlugins {
    /// Wires the provider; nothing runs until it is used.
    pub fn new(cli: impl Into<String>) -> Self {
        Self { cli: cli.into() }
    }

    pub fn cli(&self) -> &str {
        &self.cli
    }
}

impl PluginSource for ClaudePlugins {
    fn installed(&self) -> Result<Vec<PluginInfo>, CasterError> {
        todo!("F5")
    }

    fn marketplace_add(&self, _source: &str, _scope: Scope) -> Result<(), CasterError> {
        todo!("F5")
    }

    fn marketplace_remove(&self, _name: &str) -> Result<(), CasterError> {
        todo!("F5")
    }

    fn install(&self, _plugin: &str, _scope: Scope, _cwd: &Path) -> Result<(), CasterError> {
        todo!("F5")
    }

    fn update(&self, _plugin: &str) -> Result<(), CasterError> {
        todo!("F5")
    }

    fn uninstall(&self, _plugin: &str, _scope: Scope, _cwd: &Path) -> Result<(), CasterError> {
        todo!("F5")
    }

    fn validate(&self, _dir: &Path) -> Result<Vec<String>, CasterError> {
        todo!("F5")
    }
}

/// `claude --bg "<prompt>"` with the given environment (`caster up`).
#[derive(Debug, Clone)]
pub struct ClaudeLauncher {
    cli: String,
}

impl ClaudeLauncher {
    /// Wires the provider; nothing runs until it is used.
    pub fn new(cli: impl Into<String>) -> Self {
        Self { cli: cli.into() }
    }

    pub fn cli(&self) -> &str {
        &self.cli
    }
}

impl SessionLauncher for ClaudeLauncher {
    fn up(&self, _req: &LaunchRequest) -> Result<LaunchedSession, CasterError> {
        todo!("F5")
    }
}

/// The Claude quota: the token read at fetch time from the CLI's own store, wrapped in `Secret`, sent only to
/// the pinned host over https with no redirects; errors are fixed strings.
#[derive(Debug, Clone)]
pub struct ClaudeQuota {
    home: ClaudeHome,
}

impl ClaudeQuota {
    /// Wires the provider; nothing runs until it is used.
    pub fn new(home: ClaudeHome) -> Self {
        Self { home }
    }

    pub fn home(&self) -> &ClaudeHome {
        &self.home
    }
}

impl QuotaSource for ClaudeQuota {
    fn name(&self) -> &str {
        "claude"
    }

    fn read(&self) -> Result<Usage, CasterError> {
        todo!("F5")
    }
}
