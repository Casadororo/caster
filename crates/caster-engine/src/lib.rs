//! caster-engine: the engine, caster's orchestrator process (docs/design/engine.md).
//!
//! One engine runs per project, detached, started by the owner act `caster engine start` (in the `caster` lib)
//! as `caster-engine run --project <id>`. It ticks every 2 s: it reads the hold, the budget verdict and the ranked
//! actions of `next`, runs the mechanical steps itself (push, a clean merge, a lane's worktree, the cleanup after a
//! merge, the slices of a plan) through the op registry in-process, but for a lane's `[lane] setup` commands, which
//! run as a job ([`Jobs`]), and hands the agent steps (plan, brief, build, review, decide, fix) to an [`Agents`]
//! implementation. Its files live under `@ops/engine/`
//! ([`caster_state::engine`] reads them).
//!
//! - [`Engine`]: the lock, the loop, the tick, recovery, the usage-limit hold and the stop;
//! - [`plan`]: what a tick may start (engine §6);
//! - [`Agents`]: the agent side; [`ClaudeAgents`] runs its steps as `claude -p` sessions (`caster_claude::headless`);
//! - [`contract`]: the contract a step's system prompt appends, a specialist's rendered from the integration head;
//! - [`intake`]: a plan step that takes in an owner request: its roster, prompt, schema, routing and outcome;
//! - [`jobs`]: programs the engine runs outside its tick, through a [`Jobs`] implementation: [`ProcessJobs`] starts
//!   `caster-engine job` workers; a launch's `[lane] setup` commands are the first job the tick starts;
//! - [`proof`]: the proof step, a job: its runs, their evidence and its receipt (specialists §7.3), the night job
//!   of the quiet items (§8), and the job that measures a first exam's debt over existing work (§6.2);
//! - [`awake`]: the keep-awake holder while a night job is queued or running (specialists §8);
//! - [`commit`]: the engine's own commits on the integration branch, batched per tick (§3.4, §7.5): the debt first;
//! - [`evidence`]: the reviewer's copy of a receipt's evidence, staged before a review and checked again before its
//!   record (specialists §7.4);
//! - [`mech`]: the mechanical steps;
//! - [`sessions`]: the Claude sessions the engine reads, at most once a minute;
//! - [`store`]: what the engine writes.

pub mod agents;
pub mod awake;
pub mod claude;
pub mod commit;
pub mod contract;
mod engine;
pub mod evidence;
pub mod intake;
pub mod jobs;
pub mod mech;
pub mod proof;
#[cfg(any(test, feature = "fake-agents"))]
pub mod scripted;
pub mod sessions;
pub mod store;

pub use agents::{
    AgentEnd, AgentLimit, AgentPoll, AgentTask, AgentWait, Agents, NoAgents, process_matches, process_started,
};
pub use awake::Awake;
pub use claude::ClaudeAgents;
pub use engine::{
    CtxFactory, Engine, EngineOptions, LIMIT_MAX_CUTS, LIMIT_MAX_HITS, LIMIT_STUCK_REASON, LIMIT_WAIT, LimitBacking,
    MAX_WAIT_ROUNDS, PLAN_WHY, Plan, Reply, SLICES_WHY, Start, VERSION, intake_why, limit_reset, limit_until, plan,
    reply_to, wrong_project,
};
pub use jobs::{ItemResult, JobEnd, JobItem, JobPoll, JobTask, Jobs, NoJobs, ProcessJobs};
