//! caster-hooks: the Claude Code hook handlers (architecture §7.12, §10.4, §10.5).
//!
//! Every handler exits 0 and expresses its decision in JSON. This crate never depends on caster-state or
//! caster-claude: the `caster` lib injects the card and cost functions through [`HookDeps`]. The signatures
//! are frozen by the bootstrap; slice A4 implements the bodies (build plan §1.2).
//!
//! **Paths through a call.**
//!
//! - Not a known project (`ctx.project` is `None`): the empty output at once (§10.4, under 5 ms).
//! - A known project whose trusted config is missing or invalid (`ConfigSource::Defaults`): the universal rules
//!   of §4.3 ([`universal_spec`]) and a `systemMessage` "caster config invalid: <code>; universal rules only".
//! - Otherwise the handler of the event, with the role of §10.5 ([`resolve_role`]) and the spec of
//!   [`policy_spec`] built from the trusted config.
//! - A panic in a handler goes to [`on_failure`]: `hooks.log`, then a deny for subagents and a `systemMessage`
//!   for the orchestrator and interactive sessions.
//!
//! **What the handlers keep** in the ops dir (`<ops.root>/<project.id>/`, see [`files`]): `sessions.json` (the
//! sessions seen and their registered roles), `lanes.json` (Agent and Workflow lanes and pending launches, as
//! `caster.lane.list/1`), the ledger, `hooks.log` (errors only, never payloads), and `reviews/<key>.json` for a
//! reviewer's final message. PreToolUse never spawns git and never reads the whole ledger: it reads
//! `sessions.json`, `lanes.json`, `snapshot.json` and, on the rare launch path, the ledger's tail. SessionStart reads
//! the ledger's `charter.opened` records and owner acts only when a step token registers a lane or fixer for a
//! charter slice, and marks the registration when an owner act opened it, which the charter exemption then reads
//! from `sessions.json` (specialists §9.3).
//!
//! **Answers.** Denials carry `<RULE>: <reason>. Use: <command>` and never an `updatedInput`. Nothing here
//! returns `permissionDecision: allow`: an allow is the absence of a decision, so the user's own permission
//! prompts still apply (§10.4). `additionalContext` holds facts only: states, counts and IDs.

mod facts;
pub mod files;
mod launch;
mod post;
mod pre_tool;
mod prompt;
mod role;
mod spec;
mod util;

pub use pre_tool::take_engine_time;
pub use role::{CONFINED, actor_of, engine_step, resolve_role};
pub use spec::{OWNER_COMMANDS, REVIEWER_WITHHELD, SESSION_FLAGS, builtin_secret_paths};

use caster_contracts::hook::{HookEvent, HookInput, HookOutput, PreToolUseOutput};
use caster_contracts::ledger::Role;
use caster_contracts::measure::AgentCost;
use caster_contracts::state::StatusCard;
use caster_contracts::{CasterError, ErrorCode};
use caster_op::{ConfigSource, Ctx, EnvFacts, PolicySource, ProjectHandle, Registry};
use caster_policy::{Actor, PolicySpec};
use std::borrow::Cow;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};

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

/// One handler invocation: its input, the injected dependencies, the trusted project, and the role.
pub(crate) struct Call<'a> {
    pub input: &'a HookInput,
    pub deps: &'a HookDeps<'a>,
    pub ctx: &'a Ctx,
    pub project: &'a ProjectHandle,
    /// The load error of a known project whose trusted config is missing or invalid (§4.3).
    pub degraded: Option<CasterError>,
    pub role: Role,
    /// The directory the tool call runs in: the input's `cwd` when it is absolute, else the context's.
    pub cwd: PathBuf,
}

impl Call<'_> {
    /// The ops dir, when the project has an ID (a known project with an invalid config may not).
    pub fn ops(&self) -> Option<&Path> {
        util::ops_dir(self.project)
    }

    /// The session ID of the input.
    pub fn session(&self) -> &str {
        self.input.session_id.trim()
    }

    /// The agent ID of the input, when it carries one.
    pub fn agent_id(&self) -> Option<&str> {
        self.input.agent_id.as_deref().map(str::trim).filter(|a| !a.is_empty())
    }

    /// The agent type of the input, when it carries one.
    pub fn agent_type(&self) -> Option<&str> {
        self.input
            .agent_type
            .as_deref()
            .map(str::trim)
            .filter(|a| !a.is_empty())
    }

    /// The worktree the acting role is confined to, or works in (§10.5).
    pub fn worktree(&self) -> Option<PathBuf> {
        if matches!(self.role, Role::Lane | Role::Fixer)
            && let Some(ops) = self.ops()
            && let Some(worktree) = files::session_worktree(ops, self.session())
        {
            return Some(worktree);
        }
        role::worktree_of(self.role, &self.cwd)
    }

    /// The spec of this call's actor, with the registry's Read ops on the reviewer allowlist, and the charter
    /// exemption when this call is a charter step's lane or fixer (specialists §9.3).
    pub fn spec(&self) -> PolicySpec {
        let actor = actor_of(self.role);
        let worktree = self.worktree();
        let caller = spec::Caller {
            session: self.session(),
            engine_step: role::engine_step(&self.ctx.env),
            agent_id: self.agent_id(),
            agent_type: self.agent_type(),
        };
        spec::build(
            self.ctx,
            Some(self.project),
            Some(self.deps.registry),
            actor,
            worktree.as_deref(),
            self.degraded.is_some(),
            Some(&caller),
        )
    }

    /// The `systemMessage` of a degraded call.
    pub fn degraded_message(&self) -> Option<String> {
        self.degraded
            .as_ref()
            .map(|e| format!("caster config invalid: {}; universal rules only", e.code))
    }

    /// The current time of the context's clock.
    pub fn now(&self) -> chrono::DateTime<chrono::Utc> {
        self.ctx.now()
    }
}

/// Handles one hook event. Outside a known project it returns the empty output at once, except for an engine
/// step's tool call (`CASTER_ENGINE_STEP` set), which is denied: no role can be resolved there, and an engine
/// step never falls back to the interactive default (engine §5).
pub fn handle(event: HookEvent, input: HookInput, deps: &HookDeps) -> HookOutput {
    let ctx = deps.ctx;
    let Some(project) = ctx.project.as_ref() else {
        if event == HookEvent::PreToolUse && role::engine_step(&ctx.env).is_some() {
            return PreToolUseOutput::deny(
                "caster found no project for this engine step, so its tool calls are denied; run the step from the \
                 project's main checkout or one of its lanes",
            )
            .into();
        }
        return HookOutput::default();
    };
    match catch_unwind(AssertUnwindSafe(|| dispatch(event, &input, deps, project))) {
        Ok(out) => out,
        Err(panic) => on_failure(event, &input, Some(ctx), &ctx.env, &util::panic_reason(panic.as_ref())),
    }
}

fn dispatch(event: HookEvent, input: &HookInput, deps: &HookDeps, project: &ProjectHandle) -> HookOutput {
    let ctx = deps.ctx;
    let (project, degraded) = trusted_project(ctx, project);
    let cwd = input
        .cwd
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .map(PathBuf::from)
        .filter(|c| c.is_absolute())
        .unwrap_or_else(|| ctx.cwd.clone());
    let role = resolve_role(ctx, input);
    let call = Call {
        input,
        deps,
        ctx,
        project: &project,
        degraded,
        role,
        cwd,
    };
    let mut out = match event {
        HookEvent::PreToolUse => pre_tool::pre_tool_use(&call),
        HookEvent::UserPrompt => prompt::user_prompt(&call),
        HookEvent::SessionStart => prompt::session_start(&call),
        HookEvent::PostCommit => post::post_commit(&call),
        HookEvent::SubagentStart => post::subagent_start(&call),
        HookEvent::SubagentStop => post::subagent_stop(&call),
        HookEvent::StopFailure => post::stop_failure(&call),
        HookEvent::PreCompact => post::pre_compact(&call),
        _ => HookOutput::default(),
    };
    if let Some(msg) = call.degraded_message() {
        out.system_message = Some(match out.system_message.take() {
            Some(other) => format!("{msg}. {other}"),
            None => msg,
        });
    }
    out
}

/// The project whose config enforcement reads (§4.3), with the load error of a known project whose trusted config
/// is missing or invalid (the degraded path).
///
/// The `caster` lib hands the hooks the main root's config (`MainRoot`), or built-in defaults (`Defaults`). A
/// context built from a worktree's own copy (`Worktree`, which a lane can edit) is never trusted: the main root's
/// config is read again, without spawning git.
fn trusted_project<'a>(ctx: &Ctx, p: &'a ProjectHandle) -> (Cow<'a, ProjectHandle>, Option<CasterError>) {
    match &p.config_source {
        ConfigSource::Defaults => {
            (
                Cow::Borrowed(p),
                Some(ctx.project_error.clone().unwrap_or_else(|| {
                    CasterError::new(ErrorCode::ConfigMissing, "the trusted caster.toml is missing")
                })),
            )
        }
        ConfigSource::Worktree => spec::retrust(ctx, p),
        _ => (Cow::Borrowed(p), None),
    }
}

/// The failure policy of architecture §10.4, for an internal error or a panic in [`handle`], or a context that
/// could not be built (`ctx` is then `None`): log `reason` to `hooks.log` when the ops dir is known, then answer
/// by the role resolved before the failure. PreToolUse denies with a generic reason for every subagent role (and
/// whenever the input carries an `agent_id` but no role was resolved); the orchestrator and interactive sessions
/// get an allow plus a `systemMessage` "caster guard degraded: <reason>"; other events get a `systemMessage`.
///
/// `env` holds the environment facts the hook captured at its start: when its `CASTER_ENGINE_STEP` is set, the
/// session is an engine step's, and PreToolUse denies as for a subagent whatever role was resolved (engine §5).
///
/// The allow is the absence of a decision: an explicit `permissionDecision: allow` would also skip the user's own
/// permission prompt (the reason §10.4 gives for never rewriting input).
pub fn on_failure(event: HookEvent, input: &HookInput, ctx: Option<&Ctx>, env: &EnvFacts, reason: &str) -> HookOutput {
    let engine_step = role::engine_step(env).is_some();
    let role = ctx
        .and_then(|c| catch_unwind(AssertUnwindSafe(|| resolve_role(c, input))).ok())
        .unwrap_or_else(|| match role::role_from_input(input) {
            Role::Interactive if engine_step => CONFINED,
            r => r,
        });
    let reason = util::one_line_redacted(reason, 300);
    if let Some(ops) = ctx.and_then(|c| c.project.as_ref()).and_then(util::ops_dir) {
        let now = ctx.map(Ctx::now).unwrap_or_else(chrono::Utc::now);
        files::log_error(ops, now, event.handler(), role, &reason);
    }
    let message = format!("caster guard degraded: {reason}");
    if event != HookEvent::PreToolUse {
        return HookOutput::system_message(message);
    }
    let unresolved_subagent = input.agent_id.as_deref().is_some_and(|a| !a.trim().is_empty());
    if engine_step || role::is_subagent(role) || unresolved_subagent {
        let mut out = PreToolUseOutput::deny(
            "caster could not check this tool call, so it is denied until the guard works again; the error is in \
             hooks.log",
        );
        out.system_message = Some(message);
        return out.into();
    }
    HookOutput::system_message(message)
}

/// The primary-side spec of an actor, from the trusted config (§4.3): the config, the built-in credential
/// paths, the protected paths and the denied commands.
///
/// Without a project, or with the defaults of a known project whose config did not load, it is the universal
/// spec of [`universal_spec`] for the main root the context knows. A context whose config is a worktree's own copy
/// gets the main root's config instead (§4.3).
///
/// It is built for no hook call, so it never carries the charter exemption (specialists §9.3): only a charter
/// step's own session gets that, through the hook.
pub fn policy_spec(ctx: &Ctx, actor: Actor, worktree: Option<&Path>) -> PolicySpec {
    match ctx.project.as_ref() {
        Some(p) => {
            let (project, degraded) = trusted_project(ctx, p);
            spec::build(ctx, Some(&project), None, actor, worktree, degraded.is_some(), None)
        }
        None => spec::build(ctx, None, None, actor, worktree, true, None),
    }
}

/// The degraded-mode spec for a known project whose config is missing or invalid: the universal rules with
/// built-in defaults (`remote = "origin"`, integration `main`).
pub fn universal_spec(main_root: &Path, actor: Actor, worktree: Option<&Path>) -> PolicySpec {
    spec::universal(main_root, actor, worktree, &spec::Facts::default())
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
