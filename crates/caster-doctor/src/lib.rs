//! caster-doctor: doctor, config, schema, report and version (architecture §7.12, §8.3).
//!
//! The `doctor` op runs `ctx.checks`, which the `caster` lib fills from [`doctor_checks`] and
//! `caster_exec::doctor_checks()`. Each check has an ID, a status (its severity when it does not pass), evidence
//! and a fix command. The families of this crate:
//!
//! | Family | IDs | What |
//! |---|---|---|
//! | CFG | `CFG001`–`CFG017`, `CFG020` | the config files, one check per finding ID of `caster_core::config`; scope is `CFG002` (R-SCOPE-01) |
//! | GIT | `GIT001`–`GIT006` | hooks path, hook files, hooks current with `gate.verify`, other hook managers (`GIT004`), LFS delegates (`GIT005`), the private-origin check (`GIT006`) |
//! | PLG | `PLG001`, `PLG002` | the plugin is installed and enabled; its version and tree hash match the binary |
//! | MCP | `MCP001` | the MCP server command resolves |
//! | HK | `HK001` | every hook command resolves |
//! | AGT | `AGT001`–`AGT003` | the plugin validates; the agent types load; no binaries vendored in the repository (R-LOC-01) |
//! | WT | `WT001`–`WT003` | prunable worktrees; lane worktrees with nothing left to merge; the size of the slices' build caches |
//! | WIN | `WIN001`, `WIN002` | the main root path length; `core.longpaths` |
//! | DEC | `DEC001` | DECISIONS was only ever appended to, in history |
//! | CTX | `CTX001`, `CTX002` | the size of the memory files every session loads; the orchestrator context guard |
//! | RUL | `RUL001`, `RUL002` | the mechanisms that enforce each rule are active here; the owner acts of the ledger, each with its provenance (R-OWN-02) |
//! | FCT | `FCT001` | Claude Code facts that are not verified yet, with their active fallbacks (architecture §20) |
//! | BIN | `BIN001` | another `caster` executable earlier on PATH |
//!
//! Claude Code facts come through `ctx.providers.plugins` (installed plugins, validation) and the embedded facts
//! files; nothing here reads the Claude home or spawns `claude` (architecture §2). The plugin files checked are
//! the ones `caster setup` materialised under `<data_local_dir>/caster/marketplace/`, caster's own data.

mod checks;
mod config_ops;
mod ops;
mod report;
mod site;

pub use checks::{CHECK_IDS, Machine, rule_statuses};
pub use ops::*;
pub use report::redact_bundle;

use caster_op::DoctorCheck;

/// Every doctor check except the EXE family (which caster-exec provides): CFG, GIT, PLG, MCP, HK, AGT, WT, WIN,
/// DEC, CTX, RUL, FCT and BIN, in that order. Building them runs nothing: each check looks up what it needs when
/// it runs.
pub fn doctor_checks() -> Vec<Box<dyn DoctorCheck>> {
    doctor_checks_with(Machine::default())
}

/// [`doctor_checks`] with machine facts given instead of looked up (tests pass a data dir, an executable path and
/// the platform).
pub fn doctor_checks_with(machine: Machine) -> Vec<Box<dyn DoctorCheck>> {
    checks::all(machine)
}
