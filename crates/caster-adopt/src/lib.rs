//! caster-adopt: init, setup, uninstall, rollback and up (architecture §7.12, §16).
//!
//! It reaches Claude Code only through `ctx.providers.plugins` and `ctx.providers.launcher`: it never reads
//! Claude Code data and never spawns `claude` (architecture §2). Everything it writes goes through a journaled
//! `Txn`, so `caster rollback <txn>` restores the earlier bytes, and through a record of what was added, so
//! `caster uninstall` removes exactly that.
//!
//! - [`InitOp`]: adopt caster in a repository (the project's files, hooks and git config).
//! - [`SetupOp`]: the user config, the ops dir, the plugin (the embedded one as a local marketplace by default)
//!   and the optional economy profile.
//! - [`UninstallOp`]: remove what `init` (`--scope project`) or `setup` (`--scope machine`) added.
//! - [`RollbackOp`]: restore a journaled transaction, or list them.
//! - [`AdoptCommitOp`]: commit the files init wrote on the integration branch, through the gate (the adoption's
//!   first commit).
//! - [`UpOp`]: start the orchestrator as a background session, with a one-time token (an owner act).
//!
//! Nothing executable is vendored into a project (architecture D7, R-LOC-01): `init` writes plain files and the
//! POSIX sh git hooks only.

mod commit;
mod init;
mod ops;
mod paths;
mod plugin;
mod record;
mod rollback;
mod setup;
mod ui;
mod uninstall;
mod up;

pub use caster_contracts::adopt::UpToken;
pub use init::{BOOTSTRAP_VERIFY, preset_name, slug, verify_command};
pub use ops::*;
pub use paths::{machine_dir, machine_journal, marketplace_dir, project_journal};
pub use plugin::{
    CRATE_VERSION, GITHUB_MARKETPLACE, GITHUB_SOURCE, LOCAL_MARKETPLACE, PLUGIN_NAME, materialise, plugin_files,
    plugin_id, plugin_tree_hash, plugin_version,
};
pub use setup::{ECONOMY_AUTO_COMPACT_WINDOW, materialised_version};
pub use up::{ORCHESTRATE_PROMPT, UP_TOKEN_FILE, UP_TOKEN_TTL_MIN, new_nonce, try_nonce};
