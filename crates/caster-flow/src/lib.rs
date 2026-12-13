//! caster-flow: brief, lane, gate, accept and workflow render (architecture §7.10, §8.3).
//!
//! It implements `GateRunner` ([`FlowGate`]), which the `caster` lib wires so that caster-merge reaches the gate
//! without depending on this crate. The signatures are frozen by the bootstrap (build plan §1.2).
//!
//! - `brief`: skeletons, lint, show (also from a transcript), and the brief commit on the integration branch.
//! - `lane`: the launch prompt and contract (`lane plan`; a charter slice's line on its protected writes, which the
//!   engine's fix step sends too: [`charter_writes`]), the worktree setup (and its commands for the engine, which
//!   runs them as a job: [`lane_setup_commands`]), the gated lane commit, the report, and the bookkeeping in
//!   `lanes.json`.
//! - `gate`: the verify command, resumable across foreground calls of [`STEP_BUDGET`] each, or detached with
//!   `gate wait`; a pass is recorded in `gate.log` only for a worktree that matches its index. `gate install`
//!   writes the hooks: the generated `pre-commit` runs the same verify and writes the same `gate.log` line.
//! - `accept`: the acceptance lines of the brief committed on the integration branch, every line checked first;
//!   `proof:` lines are the engine's and never run here.
//! - [`exam`]: a specialist's exam at the integration head, read through git, which the brief lint (BR010, BR011)
//!   and the engine's contract block share.
//! - `workflow render`: Workflow scripts without commit, push or message steps ([`FORBIDDEN_STEPS`]).
//! - [`proof`]: the proof subject (the would-be merge commit) and the two persistent proof trees, every git call
//!   on them with hooks off (docs/design/specialists.md §7.3).

mod accept;
mod brief;
mod cache;
pub mod exam;
mod gate;
mod hooks;
mod lane;
mod ops;
pub mod proof;
mod site;
mod workflow;

pub use brief::{PARSE_RULE, PLACEHOLDER_RULE, SECRET_RULE};
pub use gate::STEP_BUDGET;
pub use hooks::LFS_HOOKS;
pub use lane::{LANES_FILE, SetupCommand, charter_writes, forget_lanes, lane_setup_commands};
pub use ops::*;
pub use site::verify_command;
pub use workflow::{FORBIDDEN_STEPS, forbidden_steps};

use caster_contracts::CasterError;
use caster_contracts::flow::{AcceptanceResult, GateMode, GateRecord};
use caster_contracts::ids::SliceId;
use caster_op::{Ctx, GateRunner};
use std::path::Path;

/// Runs the gate in `dir` and records the result in `gate.log` when the worktree matches the index. Used by
/// `gate run` and `lane commit`; `hook` when called from the git hook.
pub fn gate_run(ctx: &Ctx, dir: &Path, mode: GateMode, verify: &str, hook: bool) -> Result<GateRecord, CasterError> {
    gate::gate_run_impl(ctx, dir, mode, verify, hook, false)
}

/// Runs the acceptance lines of the brief committed at `brief_commit` on the integration branch, each one checked
/// with BR009 and under the merger's policy before it is spawned.
pub fn accept(ctx: &Ctx, id: &SliceId, dir: &Path, brief_commit: &str) -> Result<AcceptanceResult, CasterError> {
    accept::accept_impl(ctx, id, dir, brief_commit, true)
}

/// The gate and the acceptance lines, as the `GateRunner` the `caster` lib wires.
#[derive(Debug, Clone, Copy, Default)]
pub struct FlowGate;

impl GateRunner for FlowGate {
    /// A failed gate is `GATE_FAILED`, naming the step, the kept log and its tail, where a `fail` record would
    /// name neither.
    fn run(&self, ctx: &Ctx, dir: &Path, mode: GateMode, verify: &str) -> Result<GateRecord, CasterError> {
        gate::gate_run_impl(ctx, dir, mode, verify, false, true)
    }

    fn accept(&self, ctx: &Ctx, id: &SliceId, dir: &Path, brief_commit: &str) -> Result<AcceptanceResult, CasterError> {
        accept(ctx, id, dir, brief_commit)
    }
}
