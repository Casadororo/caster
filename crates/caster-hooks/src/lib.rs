//! caster-hooks: the Claude Code hook handlers (architecture §7.12, §10.4, §10.5).
//!
//! Every handler exits 0 and expresses its decision in JSON. This crate never depends on caster-state or
//! caster-claude: the `caster` lib injects the card and cost functions through [`HookDeps`]. The signatures
//! are frozen by the bootstrap; slice A4 implements the bodies (build plan §1.2).

use caster_contracts::CasterError;
use caster_contracts::hook::{HookEvent, HookInput, HookOutput};
use caster_contracts::measure::AgentCost;
use caster_contracts::state::StatusCard;
use caster_op::{Ctx, PolicySource, Registry};
use caster_policy::{Actor, PolicySpec};
use std::path::Path;

/// What a handler needs besides its input.
#[non_exhaustive]
pub struct HookDeps<'a> {
    pub ctx: &'a Ctx,
    /// Supplies `McpMeta.roles` for the MCP role gating.
    pub registry: &'a Registry,
    /// The StatusCard (caster-state's `card`), for SessionStart, PreCompact and stale-snapshot launches.
    pub card: &'a dyn Fn(&Ctx) -> Result<StatusCard, CasterError>,
    /// An agent's cost from its transcript (caster-claude's parser), for SubagentStop.
    pub cost: &'a dyn Fn(&Path) -> Result<AgentCost, CasterError>,
}

impl<'a> HookDeps<'a> {
    pub fn new(
        ctx: &'a Ctx,
        registry: &'a Registry,
        card: &'a dyn Fn(&Ctx) -> Result<StatusCard, CasterError>,
        cost: &'a dyn Fn(&Path) -> Result<AgentCost, CasterError>,
    ) -> Self {
        Self {
            ctx,
            registry,
            card,
            cost,
        }
    }
}

/// Handles one hook event. Outside a known project it returns the empty output at once.
pub fn handle(_event: HookEvent, _input: HookInput, _deps: &HookDeps) -> HookOutput {
    todo!("A4")
}

/// The failure policy of architecture §10.4, for an internal error or a panic in [`handle`], or a context that
/// could not be built (`ctx` is then `None`): log `reason` to `hooks.log` when the ops dir is known, then answer
/// by the role resolved before the failure. PreToolUse denies with a generic reason for every subagent role (and
/// whenever the input carries an `agent_id` but no role was resolved); the orchestrator and interactive sessions
/// get an allow plus a `systemMessage` "caster guard degraded: <reason>"; other events get a `systemMessage`.
pub fn on_failure(_event: HookEvent, _input: &HookInput, _ctx: Option<&Ctx>, _reason: &str) -> HookOutput {
    todo!("A4")
}

/// The primary-side spec of an actor, from the trusted config (§4.3): the config, the built-in credential
/// paths, the protected paths and the denied commands.
pub fn policy_spec(_ctx: &Ctx, _actor: Actor, _worktree: Option<&Path>) -> PolicySpec {
    todo!("A4")
}

/// The degraded-mode spec for a known project whose config is missing or invalid: the universal rules with
/// built-in defaults (`remote = "origin"`, integration `main`).
pub fn universal_spec(_main_root: &Path, _actor: Actor, _worktree: Option<&Path>) -> PolicySpec {
    todo!("A4")
}

/// [`policy_spec`] as the `PolicySource` the `caster` lib wires, so `accept` in caster-flow gets the merger's
/// spec without depending on this crate.
#[derive(Debug, Clone, Copy, Default)]
pub struct HooksPolicy;

impl PolicySource for HooksPolicy {
    fn spec(&self, ctx: &Ctx, actor: Actor, worktree: Option<&Path>) -> PolicySpec {
        policy_spec(ctx, actor, worktree)
    }
}
