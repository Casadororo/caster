//! Discovery, loading, trust, scope, presets and the `explain` key table (architecture §4).
//!
//! CR: `Project::handle` of architecture §7.3 is not here yet. It returns `caster_op::ProjectHandle`, and this
//! crate's manifest has caster-op only as a dev-dependency (tier 2 may depend on tier 1, architecture §2). It is
//! reported as `DEP caster-core caster-op` and `CR caster-core::config::Project::handle`; the patcher adds the stub
//! `pub fn handle(&self, _user: &UserConfig) -> ProjectHandle { todo!("F1") }` with the dependency. Until then the
//! `caster` lib's `project_handle` shim builds the handle from a [`Project`] and [`ops_root`].

use caster_contracts::CasterError;
use caster_contracts::config::{ConfigFinding, KeyDoc, ProjectConfig, UserConfig};
use std::path::{Path, PathBuf};

/// A loaded project config and where it lives.
#[derive(Debug, Clone, PartialEq)]
pub struct Project {
    pub cfg: ProjectConfig,
    /// The directory holding the `caster.toml` that was read; inside a lane, the worktree root.
    pub root: PathBuf,
    /// The main checkout's root.
    pub main_root: PathBuf,
    /// The `caster.toml` that was read.
    pub file: PathBuf,
}

impl Project {
    /// Walks up from `cwd` to the first directory with a `caster.toml`, then resolves the main root with
    /// `git rev-parse --git-common-dir`. No `caster.toml` up to the filesystem root is `CONFIG_MISSING`.
    pub fn discover(_cwd: &Path) -> Result<Self, CasterError> {
        todo!("F1")
    }

    /// Loads one `caster.toml`.
    pub fn load(_file: &Path) -> Result<Self, CasterError> {
        todo!("F1")
    }

    /// The trusted config of architecture §4.3: the main root's `caster.toml`, found without spawning git (the
    /// worktree's `.git` file, then `gitdir`, then `commondir`).
    pub fn discover_trusted(_cwd: &Path) -> Result<Trusted, CasterError> {
        todo!("F1")
    }

    /// `git show <rev>:caster.toml` in the main root.
    pub fn load_from_git(_main_root: &Path, _rev: &str) -> Result<Self, CasterError> {
        todo!("F1")
    }
}

/// The outcome of [`Project::discover_trusted`].
// Built once per invocation and matched at once; the shape is the one architecture §7.3 fixes. Boxing `Project`
// would retype a frozen variant (build plan §1.2): F1 may raise it as a change request if the size matters.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum Trusted {
    Project(Project),
    /// A known project whose trusted config is missing or invalid: hooks run the universal rules (§4.3).
    KnownInvalid {
        main_root: PathBuf,
        error: CasterError,
    },
    NotAProject,
}

/// Loads the user config from `explicit` (the `--config` flag or `CASTER_CONFIG`, passed by the caller), else
/// from [`user_config_path`]. A missing file gives the defaults and `None`.
pub fn load_user(_explicit: Option<&Path>) -> Result<(UserConfig, Option<PathBuf>), CasterError> {
    todo!("F1")
}

/// `<config_dir>/caster/config.toml` (architecture §4.2).
pub fn user_config_path() -> Option<PathBuf> {
    todo!("F1")
}

/// `ops.root`, or `<data_local_dir>/caster/ops` when it is empty.
pub fn ops_root(_user: &UserConfig) -> PathBuf {
    todo!("F1")
}

/// The `CFG` findings of a project config.
pub fn validate(_p: &ProjectConfig) -> Vec<ConfigFinding> {
    todo!("F1")
}

/// The owning file, default and documentation of a dotted key.
pub fn explain(_key: &str) -> Option<KeyDoc> {
    todo!("F1")
}

/// `CONFIG_SCOPE` findings: user-only keys in `caster.toml` and project-only keys in the user config.
pub fn scope_check(_raw_project: &toml::Table, _raw_user: &toml::Table) -> Vec<ConfigFinding> {
    todo!("F1")
}

/// A gate and lane-setup preset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Preset {
    Rust,
    Node,
    Python,
    Go,
    Dotnet,
    Generic,
}

/// The preset a repository looks like.
pub fn detect_preset(_root: &Path) -> Preset {
    todo!("F1")
}

/// The defaults of a preset for project `id`.
pub fn preset(_p: Preset, _id: &str) -> ProjectConfig {
    todo!("F1")
}
