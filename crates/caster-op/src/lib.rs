//! caster-op: the op kernel (architecture §7.2).
//!
//! - [`Op`]: one CLI command and, when [`Op::MCP`] is set, one MCP tool, with its `Input` (a contracts type that
//!   derives `clap::Args`, `Deserialize` and `JsonSchema`) and its `Output`.
//! - [`Registry`]: every op, with the wrappers that check effects and capabilities before an op runs.
//! - [`Ctx`]: what an op runs with: the project, the user config, the captured environment ([`EnvFacts`], the
//!   only environment access outside the `caster` lib), the [`Capabilities`], the clock and the providers.
//! - The provider traits through which every other crate reaches Claude Code, the gate, the policy and the
//!   doctor checks, so tier-3 crates never depend on each other (architecture §2).
//! - [`fakes`]: test doubles for every provider, and [`fakes::git_test_env`], the hermetic git environment.

mod ctx;
mod env;
pub mod fakes;
mod output;
mod plan;
mod providers;
mod registry;

pub use caster_contracts::ledger::Role;
pub use ctx::{ConfigSource, Ctx, Format, GlobalOpts, ProjectHandle, Surface, SystemClock};
pub use env::{
    AGENT_MARKERS, Capabilities, Capability, EXECUTOR_MARKERS, EnvFacts, STEP_MARKERS, desktop_refusal, expand_home,
    is_within, refuse_agent_writer, refuse_engine_step, same_path,
};
pub use output::{RenderOpts, RenderText, Rendered, data_warnings, render, render_json};
pub use providers::{
    Clock, DoctorCheck, GateRunner, PluginSource, PolicySource, Providers, QuotaSource, SessionLauncher, SessionSource,
    TranscriptSource,
};
pub use registry::{OpEntry, Registry, check_effect, redact_error, set_error_redactor};

/// Re-exported so that family crates can derive and implement JSON Schema and clap traits without their own
/// dependency, and so that [`declare_output!`] expands anywhere.
pub use {clap, schemars};

#[doc(hidden)]
pub mod __private {
    pub use serde;
}

use caster_contracts::CasterError;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

/// The group an op belongs to (help sections, docs).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Family {
    Adopt,
    State,
    Owner,
    Brief,
    Lane,
    Gate,
    Review,
    Merge,
    Exec,
    Measure,
    Meta,
}

impl Family {
    pub const ALL: &'static [Family] = &[
        Family::Adopt,
        Family::State,
        Family::Owner,
        Family::Brief,
        Family::Lane,
        Family::Gate,
        Family::Review,
        Family::Merge,
        Family::Exec,
        Family::Measure,
        Family::Meta,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Family::Adopt => "adopt",
            Family::State => "state",
            Family::Owner => "owner",
            Family::Brief => "brief",
            Family::Lane => "lane",
            Family::Gate => "gate",
            Family::Review => "review",
            Family::Merge => "merge",
            Family::Exec => "exec",
            Family::Measure => "measure",
            Family::Meta => "meta",
        }
    }
}

/// What an op may change (architecture §8.2, column E). MCP exposes `Read` and `Ops` only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Effect {
    /// Reads only.
    Read,
    /// Writes the ops dir or the git-common `caster/` dir.
    Ops,
    /// Writes the repository (files, commits, refs).
    Repo,
    /// Writes a remote.
    Remote,
    /// Writes the machine: the user config, the plugin, an executor clone or home.
    Machine,
    /// An owner act: needs `caps.owner_act`.
    Owner,
}

impl Effect {
    pub fn as_str(self) -> &'static str {
        match self {
            Effect::Read => "read",
            Effect::Ops => "ops",
            Effect::Repo => "repo",
            Effect::Remote => "remote",
            Effect::Machine => "machine",
            Effect::Owner => "owner",
        }
    }

    /// Whether an MCP tool may have this effect (architecture §9).
    pub fn mcp_allowed(self) -> bool {
        matches!(self, Effect::Read | Effect::Ops)
    }

    /// Whether the op honours `--plan` (every effect but `Read`).
    pub fn plannable(self) -> bool {
        !matches!(self, Effect::Read)
    }
}

/// The MCP tool families (`caster mcp serve --families`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum McpFamily {
    Core,
    Review,
    Owner,
    Economy,
    Recovery,
    /// Opt-in.
    Admin,
}

impl McpFamily {
    pub const ALL: &'static [McpFamily] = &[
        McpFamily::Core,
        McpFamily::Review,
        McpFamily::Owner,
        McpFamily::Economy,
        McpFamily::Recovery,
        McpFamily::Admin,
    ];

    /// The families served when `--families` is not given: every family except `admin`.
    pub const DEFAULT: &'static [McpFamily] = &[
        McpFamily::Core,
        McpFamily::Review,
        McpFamily::Owner,
        McpFamily::Economy,
        McpFamily::Recovery,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            McpFamily::Core => "core",
            McpFamily::Review => "review",
            McpFamily::Owner => "owner",
            McpFamily::Economy => "economy",
            McpFamily::Recovery => "recovery",
            McpFamily::Admin => "admin",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|f| f.as_str() == name)
    }
}

/// How an op is exposed as an MCP tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct McpMeta {
    /// The tool name, for example `slices`.
    pub tool: &'static str,
    pub family: McpFamily,
    /// The roles that may call the tool; the PreToolUse hook gates on it (architecture §9).
    pub roles: &'static [Role],
}

impl McpMeta {
    /// The lane tools (`status`, `slice`, `slices`, `brief_lint`, `gate_last`): lanes, fixers and other
    /// subagents (which get the lane restrictions), the scribe, and the orchestrator and the owner's sessions.
    pub const LANE_ROLES: &'static [Role] = &[
        Role::Owner,
        Role::Orchestrator,
        Role::Interactive,
        Role::Lane,
        Role::Fixer,
        Role::Subagent,
        Role::Scribe,
    ];

    /// `queue_note`: the scribe, the orchestrator and the owner's sessions.
    pub const SCRIBE_ROLES: &'static [Role] = &[Role::Owner, Role::Orchestrator, Role::Interactive, Role::Scribe];

    /// Every other tool: the orchestrator and the owner's sessions. Reviewers and digests get none (§9).
    pub const ORCHESTRATOR_ROLES: &'static [Role] = &[Role::Owner, Role::Orchestrator, Role::Interactive];

    pub const fn new(tool: &'static str, family: McpFamily, roles: &'static [Role]) -> Self {
        Self { tool, family, roles }
    }

    pub fn allows(&self, role: Role) -> bool {
        self.roles.contains(&role)
    }
}

/// One operation of the CLI (and, with [`Op::MCP`], of the MCP server).
///
/// The registry wrappers check the effect before [`Op::run`] is called: `Owner` needs `caps.owner_act`,
/// `Machine` needs a non-sandboxed environment and `Remote` needs `caps.network`. An op whose effect is not
/// `Read` honours `ctx.opts.plan`: it returns its plan and writes nothing; under `--plan` the wrapper also runs
/// it with providers that refuse plugin changes, session launches and gate runs.
pub trait Op: 'static {
    /// The dotted op name, for example `slice.list`; the CLI path joined with dots.
    const NAME: &'static str;
    /// The CLI path, for example `["slice", "list"]`.
    const CLI: &'static [&'static str];
    const FAMILY: Family;
    const EFFECT: Effect;
    /// One line, 100 characters or fewer.
    const ABOUT: &'static str;
    /// The data contract of the output, for example `caster.slice.list/1` (architecture §6.4).
    const DATA_CONTRACT: &'static str;
    const MCP: Option<McpMeta> = None;
    type Input: clap::Args + DeserializeOwned + schemars::JsonSchema + Send;
    type Output: Serialize + schemars::JsonSchema + RenderText;
    fn run(ctx: &Ctx, input: Self::Input) -> Result<Self::Output, CasterError>;
}
