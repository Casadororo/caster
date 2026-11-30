//! The op context: project, user config, environment facts, capabilities, clock, providers and global flags.

use crate::env::{Capabilities, EnvFacts};
use crate::output::RenderOpts;
use crate::providers::{Clock, DoctorCheck, Providers};
use caster_contracts::config::{ProjectConfig, UserConfig};
use caster_contracts::{CasterError, ErrorCode};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::Arc;

/// The output format of `--format` (`--json` is `json`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Format {
    #[default]
    Text,
    Json,
    /// One envelope per item, for streaming commands.
    Jsonl,
    Md,
}

/// The global flags of architecture §8.1, as the CLI adapter parsed them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct GlobalOpts {
    /// `--json`: exactly one envelope on stdout.
    pub json: bool,
    pub format: Format,
    /// `--plan` / `--dry-run`: ops whose effect is not Read return their plan and write nothing.
    pub plan: bool,
    pub yes: bool,
    pub quiet: bool,
    /// `--contract <n>`: serve an older major of the data contract.
    pub contract: Option<u32>,
    /// `-C, --project <dir>`: run as if started in this directory.
    pub project: Option<PathBuf>,
    /// `--config <file>`: the user config file (overrides `CASTER_CONFIG`).
    pub config: Option<PathBuf>,
    pub no_color: bool,
    /// `--timings`, written to stderr.
    pub timings: bool,
}

/// The `caster` CLI's global options as typed, and whether each takes a value: those of [`GlobalOpts`] (but
/// `--plan`, which only an op that writes takes, after its words) and clap's `-h`/`--help` and `-V`/`--version`.
/// caster-cli defines them in its clap tree, and a test there fails when the tree and this table differ. The
/// policy reads them as data (`caster_policy::PolicySpec::global_flags`) to find the op a command line runs past
/// them, so a value cannot pass for an op's word (`caster --config status lane commit` runs `lane commit`).
pub const GLOBAL_FLAGS: &[(&str, bool)] = &[
    ("--json", false),
    ("--format", true),
    ("-C", true),
    ("--project", true),
    ("--config", true),
    ("--yes", false),
    ("--quiet", false),
    ("--no-color", false),
    ("--timings", false),
    ("--contract", true),
    ("-h", false),
    ("--help", false),
    ("-V", false),
    ("--version", false),
];

/// The surface an invocation comes from. It decides the provenance and source of the owner acts it records
/// (`tty` and `{cli, role}` from the CLI, `app` and `{app: true}` from the desktop app, app.md §3.10) and which
/// owner check computes `owner_act` ([`Ctx::set_surface`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Surface {
    /// The `caster` CLI and the MCP server: owner acts need a terminal ([`Capabilities::compute`]).
    #[default]
    Cli,
    /// The desktop app: owner acts need the desktop owner check ([`Capabilities::compute_desktop`]).
    App,
}

/// Where the project config of a context came from (architecture §4.3).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum ConfigSource {
    /// `<main_root>/caster.toml` (or the integration worktree's copy when configured).
    #[default]
    MainRoot,
    /// `git show <sha>:caster.toml` on the integration branch.
    IntegrationRef { sha: String },
    /// The discovered worktree's own copy (read-only ops).
    Worktree,
    /// A known project whose config is missing or invalid: built-in defaults only (§4.3).
    Defaults,
}

/// A discovered project.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct ProjectHandle {
    /// `project.id`.
    pub id: String,
    pub config: ProjectConfig,
    pub config_source: ConfigSource,
    /// The directory that holds the `caster.toml` that was read; inside a lane, the worktree root.
    pub root: PathBuf,
    /// The main checkout's root (`git rev-parse --git-common-dir`'s parent).
    pub main_root: PathBuf,
    /// `<ops.root>/<project.id>/`.
    pub ops_dir: PathBuf,
}

impl ProjectHandle {
    pub fn new(
        config: ProjectConfig,
        config_source: ConfigSource,
        root: PathBuf,
        main_root: PathBuf,
        ops_dir: PathBuf,
    ) -> Self {
        Self {
            id: config.project.id.clone(),
            config,
            config_source,
            root,
            main_root,
            ops_dir,
        }
    }
}

/// The system clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> DateTime<Utc> {
        Utc::now()
    }
}

/// What an op runs with. The `caster` lib builds it once per invocation (`caster::context`); tests build it with
/// [`crate::fakes::ctx`] and assign the fields they need.
#[derive(Clone)]
#[non_exhaustive]
pub struct Ctx {
    pub cwd: PathBuf,
    /// The discovered project; `None` outside a project, or when its config failed to load (see
    /// [`Ctx::project_error`]).
    pub project: Option<ProjectHandle>,
    pub user: UserConfig,
    /// The user config file that was read, if any.
    pub user_file: Option<PathBuf>,
    /// The Claude Code home, as a fact for deny lists. Only caster-claude reads under it (architecture §2).
    pub claude_home: Option<PathBuf>,
    pub env: EnvFacts,
    pub caps: Capabilities,
    pub clock: Arc<dyn Clock>,
    pub providers: Providers,
    /// Every doctor check, provided by caster-doctor.
    pub checks: Arc<Vec<Box<dyn DoctorCheck>>>,
    pub opts: GlobalOpts,
    /// Why the project config could not be loaded, when discovery found one that is invalid. Ops that need a
    /// project return it; `doctor` and `config validate` report it.
    pub project_error: Option<CasterError>,
    /// The tree hash of the plugin embedded in this binary (the `+<sha8>` of the local marketplace version), filled
    /// by the `caster` lib from `caster_adopt::plugin_tree_hash()`; `None` when nothing set it (a test context).
    pub plugin_tree: Option<String>,
    /// The surface this context serves: [`Surface::Cli`] unless [`Ctx::set_surface`] chose the app.
    pub surface: Surface,
    /// Whether the MCP server (`caster mcp serve`) runs the ops of this context. Its environment is then the one
    /// Claude Code started the server with, which the session's agent cannot change, so `ask add` may take the
    /// engine step it names (docs/design/engine.md §7); a command an agent's shell runs never may.
    pub mcp: bool,
}

impl Ctx {
    /// A context with no project, the system clock, no doctor checks and default flags; the capabilities are
    /// computed from `env`, `cwd` and `user`.
    pub fn new(cwd: PathBuf, env: EnvFacts, user: UserConfig, providers: Providers) -> Self {
        let caps = Capabilities::compute(&env, &cwd, &user);
        Self {
            cwd,
            project: None,
            user,
            user_file: None,
            claude_home: None,
            env,
            caps,
            clock: Arc::new(SystemClock),
            providers,
            checks: Arc::new(Vec::new()),
            opts: GlobalOpts::default(),
            project_error: None,
            plugin_tree: None,
            surface: Surface::Cli,
            mcp: false,
        }
    }

    /// Sets the surface and recomputes the capabilities with that surface's owner check, so a context never
    /// pairs the app's provenance with the terminal check or the reverse.
    pub fn set_surface(&mut self, surface: Surface) {
        self.surface = surface;
        self.caps = match surface {
            Surface::App => Capabilities::compute_desktop(&self.env, &self.cwd, &self.user),
            Surface::Cli => Capabilities::compute(&self.env, &self.cwd, &self.user),
        };
    }

    /// The project, or the error to return when there is none: the load error of an invalid config, else
    /// `CONFIG_MISSING`.
    pub fn project(&self) -> Result<&ProjectHandle, CasterError> {
        match (&self.project, &self.project_error) {
            (Some(p), _) => Ok(p),
            (None, Some(e)) => Err(e.clone()),
            (None, None) => Err(CasterError::new(
                ErrorCode::ConfigMissing,
                "not inside a caster project (no caster.toml found)",
            )
            .with_run("caster init")),
        }
    }

    /// The clock's current time.
    pub fn now(&self) -> DateTime<Utc> {
        self.clock.now()
    }

    /// Whether the op should return its plan and write nothing (`--plan`).
    pub fn plan_only(&self) -> bool {
        self.opts.plan
    }

    /// The text render options of this invocation.
    pub fn render_opts(&self) -> RenderOpts {
        RenderOpts::from_env(&self.opts, &self.env)
    }
}
