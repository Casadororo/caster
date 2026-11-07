//! caster-doctor: doctor, config, schema, report and version (architecture §7.12, §8.3).
//!
//! The `doctor` op runs `ctx.checks`, which the `caster` lib fills from [`doctor_checks`] and
//! `caster_exec::doctor_checks()`. The signatures are frozen by the bootstrap; slice A7 implements the bodies
//! and the checks (build plan §1.2).

mod ops;

pub use ops::*;

use caster_op::DoctorCheck;

/// Every doctor check except the EXE family (which caster-exec provides): CFG, GIT, PLG, MCP, HK, AGT, WT,
/// WIN, DEC, CTX, RUL, FCT and BIN. Empty until slice A7 writes them.
pub fn doctor_checks() -> Vec<Box<dyn DoctorCheck>> {
    Vec::new()
}
