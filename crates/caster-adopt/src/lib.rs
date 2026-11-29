//! caster-adopt: init, setup, uninstall and rollback (architecture §7.12, §16).
//!
//! It reaches Claude Code only through `ctx.providers.plugins`: it never reads Claude Code data and never spawns
//! `claude` (architecture §2). Everything it writes goes through a journaled `Txn`, so `caster rollback <txn>`
//! restores the earlier bytes, and through a record of what was added, so `caster uninstall` removes exactly that.
//!
//! - [`InitOp`]: adopt caster in a repository (the project's files, hooks and git config).
//! - [`SetupOp`]: the user config, the ops dir, the plugin (the embedded one as a local marketplace by default)
//!   and the optional economy profile.
//! - [`UninstallOp`]: remove what `init` (`--scope project`) or `setup` (`--scope machine`) added.
//! - [`RollbackOp`]: restore a journaled transaction, or list them.
//! - [`AdoptCommitOp`]: commit the files init wrote on the integration branch, through the gate (the adoption's
//!   first commit).
//! - [`SpecialistHireOp`]: the owner act that adopts a specialist from its draft in `build/hire/<id>/`: its config
//!   block and directory, as one transaction, committed on the integration branch.
//!
//! Nothing executable is vendored into a project (architecture D7, R-LOC-01): `init` writes plain files and the
//! POSIX sh git hooks only.

mod commit;
mod hire;
mod hire_act;
mod init;
mod nonce;
mod ops;
mod paths;
mod plugin;
mod record;
mod rollback;
mod setup;
mod ui;
mod uninstall;

pub use hire::{DRAFT_FILE_MAX_BYTES, HireDraft, load_hire_draft, validate_hire_draft};
pub use init::{BOOTSTRAP_VERIFY, preset_name, slug, verify_command};
pub use nonce::{new_nonce, try_nonce};
pub use ops::*;
pub use paths::{machine_dir, machine_journal, marketplace_dir, project_journal};
pub use plugin::{
    CRATE_VERSION, GITHUB_MARKETPLACE, GITHUB_SOURCE, LOCAL_MARKETPLACE, PLUGIN_NAME, materialise, plugin_files,
    plugin_id, plugin_tree_hash, plugin_version,
};
pub use setup::{ECONOMY_AUTO_COMPACT_WINDOW, materialised_version};
