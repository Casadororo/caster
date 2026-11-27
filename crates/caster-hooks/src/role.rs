//! Role resolution (architecture §10.5), first match wins:
//!
//! 1. `CASTER_SANDBOX` or an executor marker → [`CONFINED`];
//! 2. `agent_type` = `caster:<name>` → that role;
//! 3. any other `agent_type` or `agent_id` → `subagent` (the lane restrictions except worktree confinement);
//! 4. `CASTER_ENGINE_STEP` set (an engine step's session, engine §5) → the role its step token registered for
//!    that step, else [`CONFINED`]: never `interactive`, so forging the variable can only lower rights;
//! 5. `session_id` registered in `<ops>/sessions.json` → its registered role;
//! 6. otherwise → `interactive`.
//!
//! Registration happens only through an engine step token. `CASTER_ROLE` alone grants nothing.

use crate::files;
use crate::util;
use caster_contracts::hook::HookInput;
use caster_contracts::ledger::Role;
use caster_op::{Ctx, EnvFacts};
use caster_policy::Actor;
use std::path::{Path, PathBuf};

/// The plugin prefix of caster's agent types (`caster:lane`).
pub(crate) const AGENT_PREFIX: &str = "caster:";

/// The role of an engine step's session that no valid step token registered: the digest, which reads through
/// the reviewers' allowlist and writes nothing (R-REV-01, R-REV-02), and gets no caster MCP tool.
pub const CONFINED: Role = Role::Digest;

/// The policy actor of [`CONFINED`], and of any role [`actor_of`] does not name: the reviewers' read-only rules
/// (R-REV-01, R-REV-02), as restrictive as any actor caster-policy has (the reviewer's are the same).
pub(crate) const CONFINED_ACTOR: Actor = Actor::Digest;

/// The role of a caster agent type (`caster:lane` → lane); `None` for anything else.
pub(crate) fn caster_agent(agent_type: &str) -> Option<Role> {
    let name = agent_type.trim().strip_prefix(AGENT_PREFIX)?;
    Role::ALL.iter().copied().find(|r| r.agent_name() == Some(name))
}

/// The role of a hook input (§10.5).
pub fn resolve_role(ctx: &Ctx, input: &HookInput) -> Role {
    if ctx.env.sandbox {
        return CONFINED;
    }
    let from_input = role_from_input(input);
    if from_input != Role::Interactive {
        return from_input;
    }
    let session = input.session_id.trim();
    let ops = ctx.project.as_ref().and_then(util::ops_dir);
    if let Some(step) = engine_step(&ctx.env) {
        // Fail closed: only the registration of this step's token counts, never the interactive default.
        return ops
            .filter(|_| !session.is_empty())
            .and_then(|ops| files::step_role(ops, session, step))
            .unwrap_or(CONFINED);
    }
    if !session.is_empty()
        && let Some(ops) = ops
        && let Some(role) = files::registered_role(ops, session)
    {
        return role;
    }
    Role::Interactive
}

/// The step of an engine step's session: its `CASTER_ENGINE_STEP`, trimmed, when set and not empty (engine §5).
/// Every path that answers a hook reads it, the failure paths included, so an engine step never falls back to
/// the interactive default.
pub fn engine_step(env: &EnvFacts) -> Option<&str> {
    env.get("CASTER_ENGINE_STEP").map(str::trim).filter(|s| !s.is_empty())
}

/// Steps 2 and 3 of the resolution, from the input alone: the role an `agent_type` names, `subagent` for any
/// other agent, else `interactive`. The failure policy uses it when no context could be built.
pub(crate) fn role_from_input(input: &HookInput) -> Role {
    let agent_type = input.agent_type.as_deref().map(str::trim).unwrap_or("");
    if let Some(r) = caster_agent(agent_type) {
        return r;
    }
    let agent_id = input.agent_id.as_deref().map(str::trim).unwrap_or("");
    if !agent_type.is_empty() || !agent_id.is_empty() {
        return Role::Subagent;
    }
    Role::Interactive
}

/// Whether a role is a subagent role (the failure policy denies for these).
pub(crate) fn is_subagent(role: Role) -> bool {
    !matches!(role, Role::Orchestrator | Role::Interactive | Role::Owner)
}

/// The policy actor of a role. The owner acts through the interactive session. The engine's planner and decider
/// read and write nothing (engine §5, E3), so they act as reviewers: the reviewers' read-only allowlist, no write,
/// no read of the reviews, the decisions or the ops dir (R-REV-01, R-REV-02). A role no arm names (one added to
/// [`Role`] later) gets [`CONFINED_ACTOR`], never the interactive actor: an unknown role can only lose rights.
pub fn actor_of(role: Role) -> Actor {
    match role {
        Role::Interactive | Role::Owner => Actor::Interactive,
        Role::Orchestrator => Actor::Orchestrator,
        Role::Lane => Actor::Lane,
        Role::Reviewer | Role::Planner | Role::Decider => Actor::Reviewer,
        Role::Fixer => Actor::Fixer,
        Role::BriefWriter => Actor::BriefWriter,
        Role::Merger => Actor::Merger,
        Role::Scribe => Actor::Scribe,
        Role::Digest => Actor::Digest,
        Role::Subagent => Actor::Subagent,
        _ => CONFINED_ACTOR,
    }
}

/// Whether a role reads under the reviewers' rules (R-REV-02's blind searches and denials): every role that acts as
/// a reviewer or the digest, which is the reviewer, the digest, the engine's planner and decider, and a role
/// [`actor_of`] confines.
pub(crate) fn reads_blind(role: Role) -> bool {
    matches!(actor_of(role), Actor::Reviewer | Actor::Digest)
}

/// The worktree a role works in: the worktree holding `cwd` for the roles that work in a lane's or a reviewed
/// lane's worktree (the decider's is the reviewed lane's, the planner's the main checkout). The merger's root is the
/// integration worktree, which the spec sets from the config; the orchestrator and interactive sessions have none.
pub(crate) fn worktree_of(role: Role, cwd: &Path) -> Option<PathBuf> {
    match role {
        Role::Lane
        | Role::Fixer
        | Role::Subagent
        | Role::Reviewer
        | Role::Digest
        | Role::Scribe
        | Role::BriefWriter
        | Role::Planner
        | Role::Decider => caster_io::fsx::worktree_root(cwd),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(agent_type: Option<&str>, agent_id: Option<&str>) -> HookInput {
        let mut i = HookInput::default();
        i.agent_type = agent_type.map(str::to_string);
        i.agent_id = agent_id.map(str::to_string);
        i
    }

    #[test]
    fn caster_agent_types_name_their_role() {
        assert_eq!(caster_agent("caster:lane"), Some(Role::Lane));
        assert_eq!(caster_agent("caster:brief-writer"), Some(Role::BriefWriter));
        assert_eq!(caster_agent("caster:digest"), Some(Role::Digest));
        assert_eq!(caster_agent("lane"), None, "a bare name may be anybody's agent");
        assert_eq!(caster_agent("caster:orchestrator"), None);
        assert_eq!(caster_agent("other:lane"), None);
    }

    #[test]
    fn roles_from_input_follow_the_resolution_order() {
        assert_eq!(
            role_from_input(&input(Some("caster:reviewer"), Some("a1"))),
            Role::Reviewer
        );
        assert_eq!(role_from_input(&input(Some("general-purpose"), None)), Role::Subagent);
        assert_eq!(role_from_input(&input(None, Some("a1"))), Role::Subagent);
        assert_eq!(
            role_from_input(&input(Some("caster:unknown"), Some("a1"))),
            Role::Subagent
        );
        assert_eq!(role_from_input(&input(None, None)), Role::Interactive);
    }

    #[test]
    fn a_sandbox_marker_resolves_to_the_confined_role() {
        let mut ctx = caster_op::fakes::ctx(Path::new("."));
        ctx.env.sandbox = true;
        assert_eq!(resolve_role(&ctx, &input(None, None)), CONFINED);
    }

    /// Design §9.2: the wildcard of the role-to-actor map is the confined actor, never the interactive one. Every
    /// role of this version has an arm, so no role reaches the wildcard today: it is covered by construction (it
    /// returns [`CONFINED_ACTOR`], pinned below), and the sweep over [`Role::ALL`] covers a role added later.
    #[test]
    fn actor_of_unknown_role_is_confined() {
        assert_eq!(actor_of(Role::Interactive), Actor::Interactive);
        assert_eq!(
            actor_of(Role::Owner),
            Actor::Interactive,
            "the owner acts through the interactive session"
        );
        for &role in Role::ALL {
            if !matches!(role, Role::Interactive | Role::Owner) {
                assert_ne!(actor_of(role), Actor::Interactive, "{role:?}");
            }
        }
        assert_eq!(actor_of(CONFINED), CONFINED_ACTOR);
        assert!(reads_blind(CONFINED), "the confined actor reads blind");
        // The confined actor writes nothing, not even in its own worktree.
        let tmp = tempfile::tempdir().unwrap();
        let spec = crate::spec::universal(
            tmp.path(),
            CONFINED_ACTOR,
            Some(tmp.path()),
            &crate::spec::Facts::default(),
        );
        let target = tmp.path().join("src").join("x.rs");
        let v = caster_policy::check_path(
            &spec,
            &target.to_string_lossy(),
            tmp.path(),
            caster_policy::Access::Write,
            &|_: &Path| None,
        );
        assert!(matches!(v, caster_policy::Verdict::Deny { .. }), "{v:?}");
    }

    #[test]
    fn actors_follow_roles() {
        assert_eq!(actor_of(Role::Owner), Actor::Interactive);
        assert_eq!(actor_of(Role::BriefWriter), Actor::BriefWriter);
        assert_eq!(actor_of(Role::Subagent), Actor::Subagent);
        assert!(is_subagent(Role::Lane) && is_subagent(Role::Subagent));
        assert!(!is_subagent(Role::Orchestrator) && !is_subagent(Role::Interactive));
        let blind: Vec<Role> = Role::ALL.iter().copied().filter(|r| reads_blind(*r)).collect();
        assert_eq!(blind, [Role::Reviewer, Role::Digest, Role::Planner, Role::Decider]);
    }
}
