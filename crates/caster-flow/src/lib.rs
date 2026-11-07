//! caster-flow: brief, lane, gate, accept and workflow render (architecture §7.10, §8.3).
//!
//! It implements `GateRunner` ([`FlowGate`]), which the `caster` lib wires so that caster-merge reaches the gate
//! without depending on this crate. The signatures are frozen by the bootstrap; slice A3 implements the bodies
//! (build plan §1.2).

mod ops;

pub use ops::*;

use caster_contracts::CasterError;
use caster_contracts::flow::{AcceptanceResult, GateMode, GateRecord};
use caster_contracts::ids::SliceId;
use caster_op::{Ctx, GateRunner};
use std::path::Path;

/// Runs the gate in `dir` and records the result in `gate.log` when the worktree matches the index. Used by
/// `gate run` and `lane commit`; `hook` when called from the git hook.
pub fn gate_run(
    _ctx: &Ctx,
    _dir: &Path,
    _mode: GateMode,
    _verify: &str,
    _hook: bool,
) -> Result<GateRecord, CasterError> {
    todo!("A3")
}

/// Runs the acceptance lines of the brief committed at `brief_commit` on the integration branch, each one checked
/// with BR009 and under the merger's policy before it is spawned.
pub fn accept(_ctx: &Ctx, _id: &SliceId, _dir: &Path, _brief_commit: &str) -> Result<AcceptanceResult, CasterError> {
    todo!("A3")
}

/// The gate and the acceptance lines, as the `GateRunner` the `caster` lib wires.
#[derive(Debug, Clone, Copy, Default)]
pub struct FlowGate;

impl GateRunner for FlowGate {
    fn run(&self, ctx: &Ctx, dir: &Path, mode: GateMode, verify: &str) -> Result<GateRecord, CasterError> {
        gate_run(ctx, dir, mode, verify, false)
    }

    fn accept(&self, ctx: &Ctx, id: &SliceId, dir: &Path, brief_commit: &str) -> Result<AcceptanceResult, CasterError> {
        accept(ctx, id, dir, brief_commit)
    }
}
