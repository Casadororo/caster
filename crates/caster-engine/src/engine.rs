//! The engine's loop (docs/design/engine.md §2, §6, §8).
//!
//! [`Engine::run`] takes the lock, recovers the steps of an earlier run, then ticks every [`EngineOptions::tick`]
//! until `engine stop` asks it to stop. Each [`Engine::tick`]:
//!
//! 1. reconciles the running agent steps ([`Agents::poll`]) and job steps ([`Jobs::poll`]); a run that ends waiting
//!    on the owner leaves its step `waiting_owner` (engine §7); a job whose worker is gone with items left gets a new
//!    worker once ([`Jobs::restart`]), which runs only the items with no result;
//! 2. reads the hold, the budget verdict, the owner's questions and the ranked actions of `next`
//!    ([`caster_state::tick_view`]), and tends the specialists it paused: a pause whose question the owner answered
//!    lifts (specialists §9.2, the contract nonce); with the config's retirements and the owner's holds they are the
//!    specialists that start nothing ([`caster_state::engine::stopped_specialists`], R-SPEC-05); and queues each due
//!    proof that takes the machine, which by day waits for the owner's `machine` act (specialists §8,
//!    [`caster_state::proof::machine_queue`]);
//! 3. resumes the waiting steps whose questions are all answered, or that an `ask release` let go, with the answers
//!    in one message ([`reply_to`], [`Agents::resume_with`]), and the steps a restart left for later because their
//!    specialist started nothing then; none of a specialist that starts nothing now, and none while the night job
//!    runs or drains the agent steps (specialists §8);
//! 4. plans what may start ([`plan`]): at most `[engine] max_agents` agent steps at once, none during an owner
//!    hold, no agent step under a budget hold and no opus-role step under a slow verdict, no launch of a slice an
//!    open question of a waiting step blocks, no agent step of a slice whose specialist starts nothing (retired,
//!    held by the owner or paused: R-SPEC-05), no proof that waits for the machine by day (specialists §8); first
//!    the build of a launch whose worktree step ended done since;
//!    mechanical steps one at a time, after which the tick ends because the project changed;
//! 5. starts it: a mechanical step runs to its end inside the tick, but for a launch's `[lane] setup` commands,
//!    which run as a job outside it (SP11.b, [`Jobs`]); an agent step is handed to [`Agents`], a review of a slice
//!    with a receipt once its evidence copy is staged ([`crate::evidence`], specialists §7.4);
//! 6. holds the keep-awake request while the night job is queued or under way, else releases it
//!    ([`crate::awake`], specialists §8);
//! 7. writes `state.json`.

use crate::agents::{AgentEnd, AgentPoll, AgentTask, AgentWait, Agents};
use crate::jobs::{self, JobEnd, JobEnv, JobItem, JobPoll, JobTask, Jobs, NoJobs};
use crate::sessions::{CachedSessions, SESSIONS_TTL, SessionsMemo};
use crate::{mech, store};
use caster_contracts::config::{ProjectConfig, RoleModel};
use caster_contracts::economy::Verdict;
use caster_contracts::engine::{
    ConfirmedContract, EchoCheck, EngineState, EngineWord, MachineWait, PausedSpecialist, StepAgent, StepKind,
    StepProof, StepRecord, StepState,
};
use caster_contracts::ledger::{EngineStarted, EngineStopped, Event, Role, StepEnded, StepStarted, StepWaiting};
use caster_contracts::owner::Question;
use caster_contracts::state::{ActionKind, LaneList, NextAction};
use caster_contracts::{CasterError, ErrorCode};
use caster_op::{Ctx, ProjectHandle, Registry};
use caster_state::TickView;
use caster_state::engine as files;
use chrono::{DateTime, Utc};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The caster version the engine records in its lock and its `engine.started` line.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// The most lines a step's result keeps (engine §3).
const RESULT_LINES: usize = 10;

/// Builds the context of an op run in a directory: the main checkout, or a lane's worktree.
pub type CtxFactory = Box<dyn Fn(&Path) -> Result<Ctx, CasterError> + Send>;

/// How the engine paces itself.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct EngineOptions {
    /// The time between ticks (engine §2: 2 s).
    pub tick: Duration,
    /// The attempts at one action (one kind, slice and `why`) that may fail in a row before the engine stops
    /// starting them and leaves the action to the owner; an attempt that does not fail resets the count.
    pub max_attempts: u32,
    /// How long a usage limit holds the agent steps when neither the limit's text nor the quota reader gives its
    /// reset (engine §4.4, E3: [`LIMIT_WAIT`]).
    pub limit_wait: Duration,
}

impl Default for EngineOptions {
    fn default() -> Self {
        Self {
            tick: Duration::from_secs(2),
            max_attempts: 2,
            limit_wait: LIMIT_WAIT,
        }
    }
}

/// How long a usage limit holds the agent steps when its reset is not known (E3): 30 minutes.
pub const LIMIT_WAIT: Duration = Duration::from_secs(30 * 60);

/// The furthest a usage limit's reset may lie ahead (a week's window, and a day of slack): a reset further out is
/// not believed, and [`EngineOptions::limit_wait`] applies.
const LIMIT_MAX_AHEAD_DAYS: i64 = 8;

/// The share of a quota window, in percent, at which it counts as the limit that was hit.
const LIMIT_FULL: f64 = 99.0;

/// The `why` of a plan step that plans the first milestone (E3); [`intake_why`] is the `why` of one that takes in an
/// owner's request.
pub const PLAN_WHY: &str = "the plan has no slice: plan the first milestone";

/// The `why` of a plan step that takes in the owner's request `request` (`R<n>`, specialists §5.1): the intake
/// variant of [`PLAN_WHY`]. It names the request, so the step record (`engine status`, the app) says which request
/// the step serves, and the attempts at one request count apart from another's and from the milestone's plan.
pub fn intake_why(request: &str) -> String {
    format!("the owner's request {request} is open: take it in")
}

/// The `why` of a slices step (E3).
pub const SLICES_WHY: &str = "a plan step's slices wait to be added to the plan";

/// The furthest ahead a reset that only a limit's text names is believed (E3): a reset the quota reader does not
/// corroborate is capped at 6 hours from now.
const LIMIT_SAID_MAX_HOURS: i64 = 6;

/// How near a quota window's reset must lie to the reset a limit's text names to corroborate it: 15 minutes.
const LIMIT_CORROBORATE_MINUTES: i64 = 15;

/// The most usage-limit cuts one step resumes after (E3): its next cut fails it.
pub const LIMIT_MAX_CUTS: u32 = 5;

/// The usage-limit hits since the last agent step that ended done, and that a full quota window did not corroborate
/// at the reset their own text names ([`LimitBacking::Said`]), at which the engine stays `limited` with no reset,
/// until the owner starts it again (E3).
pub const LIMIT_MAX_HITS: u32 = 5;

/// The reason of an engine that repeated uncorroborated usage-limit hits hold (E3).
pub const LIMIT_STUCK_REASON: &str = "repeated usage-limit hits; start the engine again to clear";

/// How the quota reader backs a usage-limit hit (engine §4.4, E3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LimitBacking {
    /// A full Claude quota window resets within [`LIMIT_CORROBORATE_MINUTES`] of the reset the hit's own text names.
    Said,
    /// The hit's text names no reset a full window corroborates, and an error result reported it: the latest reset
    /// of a full window.
    Window,
    /// Neither: the reset the text names, or the wait, capped at [`LIMIT_SAID_MAX_HOURS`] from now.
    Unbacked,
}

/// When a usage limit hit now lifts (engine §4.4, E3), and what backs it, among resets that lie ahead (within
/// [`LIMIT_MAX_AHEAD_DAYS`]). Only a full Claude quota window (at least [`LIMIT_FULL`] percent used) backs a hit:
///
/// 1. the reset the limit's own text named, when a full window resets within [`LIMIT_CORROBORATE_MINUTES`] of it
///    ([`LimitBacking::Said`]);
/// 2. else, for a hit an error result reported (`from_error`, [`crate::agents::AgentLimit::from_error`]), the
///    latest reset of a full window ([`LimitBacking::Window`]): a window that is full for another reason does not
///    turn any other text into a hit that holds until the week's reset;
/// 3. else, unbacked, the reset the text named, capped at [`LIMIT_SAID_MAX_HOURS`] from now: a text is no proof of a
///    far reset;
/// 4. else, unbacked, `now + wait`, capped the same way.
pub fn limit_reset(
    said: Option<DateTime<Utc>>,
    usage: &[caster_contracts::economy::Usage],
    now: DateTime<Utc>,
    wait: Duration,
    from_error: bool,
) -> (DateTime<Utc>, LimitBacking) {
    let ahead = |t: &DateTime<Utc>| *t > now && *t <= now + chrono::Duration::days(LIMIT_MAX_AHEAD_DAYS);
    let full: Vec<DateTime<Utc>> = usage
        .iter()
        .filter(|u| u.provider == "claude")
        .flat_map(|u| u.windows.iter())
        .filter(|w| w.used >= LIMIT_FULL)
        .filter_map(|w| w.resets)
        .filter(ahead)
        .collect();
    let said = said.filter(ahead);
    if let Some(t) = said {
        let near = chrono::Duration::minutes(LIMIT_CORROBORATE_MINUTES);
        if full.iter().any(|r| (*r - t).abs() <= near) {
            return (t, LimitBacking::Said);
        }
    }
    if from_error && let Some(t) = full.iter().max() {
        return (*t, LimitBacking::Window);
    }
    let cap = now + chrono::Duration::hours(LIMIT_SAID_MAX_HOURS);
    let t = said.unwrap_or_else(|| now + chrono::Duration::from_std(wait).unwrap_or(chrono::Duration::minutes(30)));
    (t.min(cap), LimitBacking::Unbacked)
}

/// The hold after a usage-limit hit (E3): the later of the hold already set (`prev`) and the hit's reset, where an
/// unbacked reset never extends the hold past [`LIMIT_SAID_MAX_HOURS`] from now.
pub fn limit_until(
    prev: Option<DateTime<Utc>>,
    reset: DateTime<Utc>,
    backing: LimitBacking,
    now: DateTime<Utc>,
) -> DateTime<Utc> {
    let reset = if backing == LimitBacking::Unbacked {
        reset.min(now + chrono::Duration::hours(LIMIT_SAID_MAX_HOURS))
    } else {
        reset
    };
    prev.map_or(reset, |p| p.max(reset))
}

/// One step a tick starts.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct Start {
    /// `push`, `merge`, `cleanup`, `slices`, `plan`, `brief`, `build`, `review`, `decide` or `fix`.
    pub kind: StepKind,
    /// A launch: the lane's worktree first (a mechanical step), then the build.
    pub launch: bool,
    pub slice: Option<String>,
    pub attempt: u32,
    pub action: NextAction,
    /// For a plan step that takes in an owner's request, the request (`R<n>`, specialists §5.1): its record names
    /// it ([`StepRecord::request`]), and the step runs in intake mode. `None` for every other step.
    pub request: Option<String>,
}

/// What a tick starts, and the state word it leaves.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct Plan {
    pub starts: Vec<Start>,
    pub state: EngineWord,
    pub reason: String,
    /// The keep-awake request is wanted (specialists §8, [`crate::awake`]): the night job is under way, even during an
    /// owner's hold, or queued (due in the night window, not left to the owner) with no hold.
    pub awake: bool,
}

/// The night job as a tick sees it (specialists §8): `next`'s proof action that names no slice, and the step that
/// runs it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct NightState {
    /// A night job step is queued or running.
    running: bool,
    /// It is due and not left to the owner (its attempts did not fail `max_attempts` times in a row in this run).
    queued: bool,
    /// Queued with its leases free: no new agent step starts, so the running ones end and it can start.
    drains: bool,
}

/// Whether `s` is the night job's step (a proof step with no slice), queued or running.
fn night_under_way(s: &StepRecord) -> bool {
    s.kind == StepKind::Proof && s.slice.is_none() && matches!(s.state, StepState::Queued | StepState::Running)
}

/// The night job now ([`NightState`]).
fn night_state(
    view: &TickView,
    steps: &[StepRecord],
    max_attempts: u32,
    run_started: Option<DateTime<Utc>>,
) -> NightState {
    let running = steps.iter().any(night_under_way);
    let queued = !running
        && view
            .actions
            .iter()
            .find(|a| a.kind == ActionKind::Proof && a.id.is_none())
            .is_some_and(|a| {
                tries(steps, StepKind::Proof, false, None, &a.why, run_started).failed_in_row < max_attempts.max(1)
            });
    NightState {
        running,
        queued,
        drains: queued && view.leases.night_waits().is_none(),
    }
}

/// The step that serves an action of `next`, and whether it is a launch; `None` for the actions the engine does
/// not act on in this version (resume, checks, owner questions). A merge whose FIX items wait,
/// or whose last stage conflicted, is a fix step instead ([`plan`]).
fn step_for(kind: ActionKind) -> Option<(StepKind, bool)> {
    match kind {
        ActionKind::Push => Some((StepKind::Push, false)),
        ActionKind::Merge => Some((StepKind::Merge, false)),
        ActionKind::Decide => Some((StepKind::Decide, false)),
        ActionKind::Review => Some((StepKind::Review, false)),
        ActionKind::Launch => Some((StepKind::Build, true)),
        ActionKind::Brief => Some((StepKind::Brief, false)),
        ActionKind::Proof => Some((StepKind::Proof, false)),
        _ => None,
    }
}

/// The `[roles]` entry of a role, as a step of `specialist` runs it: with the specialist's `models.<role>` for its
/// model when the trusted config names one (specialists §3.5), else as `[roles]` says. Every role that has an entry
/// gets its own; a role that has none (the owner, a subagent, an interactive session, or a role this version does
/// not name) is an error, never the lane's entry, whatever a specialist names for it. A specialist the config does
/// not declare, or a step of none, changes nothing.
pub(crate) fn role_model(cfg: &ProjectConfig, role: Role, specialist: Option<&str>) -> Result<RoleModel, CasterError> {
    let roles = &cfg.roles;
    let rm = match role {
        Role::Orchestrator => &roles.orchestrator,
        Role::Lane => &roles.lane,
        Role::Reviewer => &roles.reviewer,
        Role::Fixer => &roles.fixer,
        Role::BriefWriter => &roles.brief_writer,
        Role::Merger => &roles.merger,
        Role::Scribe => &roles.scribe,
        Role::Digest => &roles.digest,
        Role::Planner => &roles.planner,
        Role::Decider => &roles.decider,
        // Owner, Subagent, Interactive, and any role added later.
        other => {
            return Err(CasterError::new(
                ErrorCode::Usage,
                format!(
                    "the role {} has no [roles] entry: it runs no engine step",
                    other.as_str()
                ),
            ));
        }
    };
    let mut rm = rm.clone();
    if let Some(model) = specialist
        .and_then(|id| cfg.specialists.get(id))
        .and_then(|s| s.models.get(role.as_str()))
        .map(|m| m.trim())
        .filter(|m| !m.is_empty())
    {
        rm.model = model.to_string();
    }
    Ok(rm)
}

/// The role of an agent step's kind and that role's `[roles]` entry, as a step of `specialist` runs it
/// ([`role_model`]). A kind with no role (a mechanical step, or a kind this version does not name) is an error: it
/// never runs as the lane.
pub(crate) fn step_role(
    cfg: &ProjectConfig,
    kind: StepKind,
    specialist: Option<&str>,
) -> Result<(Role, RoleModel), CasterError> {
    let role = kind.role().ok_or_else(|| {
        CasterError::new(
            ErrorCode::Usage,
            format!("a {} step has no role: it runs no agent", kind.as_str()),
        )
    })?;
    Ok((role, role_model(cfg, role, specialist)?))
}

/// The specialist a step of the slice starts as (specialists §9.2): the trusted config's, by the slice ID; none for
/// a step without a slice.
fn specialist_for(cfg: &ProjectConfig, slice: Option<&str>) -> Option<String> {
    slice.and_then(|id| files::specialist_of(cfg, id)).map(str::to_string)
}

/// Whether the plan may start an agent step of this kind, for this slice, now: agents run, no budget hold, a free
/// slot, and no step on an opus model under a slow verdict: the model the step would run on, its specialist's
/// `models.<role>` included. A kind whose role or `[roles]` entry is not known never runs.
fn may_run(
    view: &TickView,
    cfg: &ProjectConfig,
    agents: bool,
    kind: StepKind,
    slice: Option<&str>,
    free: usize,
) -> bool {
    let Ok((_, rm)) = step_role(cfg, kind, specialist_for(cfg, slice).as_deref()) else {
        return false;
    };
    let opus_slowed = view.verdict == Verdict::Slow && is_opus(&rm.model);
    agents && view.verdict != Verdict::Hold && !opus_slowed && free > 0
}

/// Whether the error of a failed merge step says its stage conflicted.
fn conflicted(error: Option<&str>) -> bool {
    error.is_some_and(|e| e.trim_start().starts_with(ErrorCode::MergeConflict.as_str()))
}

/// The refusals of a merge that wait for an owner act, not for the lane: `PROTECTED_PATH_TOUCHED` (the owner's
/// Allow) and `REBASELINE_PENDING` (the owner's accept). `next` ranks no merge while either stands at the lane head
/// (it shows the owner's card instead), and the act lifts it.
const OWNER_WAITS: [ErrorCode; 2] = [ErrorCode::ProtectedPathTouched, ErrorCode::RebaselinePending];

/// The code of a failed merge step's refusal that waits for an owner act ([`OWNER_WAITS`]), read from its error
/// (`<CODE>: <message>`).
fn owner_wait(error: Option<&str>) -> Option<ErrorCode> {
    let e = error?.trim_start();
    OWNER_WAITS
        .iter()
        .copied()
        .find(|c| e.strip_prefix(c.as_str()).is_some_and(|rest| rest.starts_with(':')))
}

/// The codes of the merge refusals the slice's own lane may fix with a new commit, read from a failed merge step's
/// error (`<CODE>: <message>`); [`caster_merge::merge::lane_can_fix`] reads the message for which ones it can.
const LANE_FIXES: [ErrorCode; 4] = [
    ErrorCode::Ratchet,
    ErrorCode::CharterScope,
    ErrorCode::ExamInvalid,
    ErrorCode::ForeignHandoff,
];

/// The code of a failed merge step's refusal that its lane can fix ([`LANE_FIXES`]), read from its error.
fn lane_fix(error: Option<&str>) -> Option<ErrorCode> {
    let e = error?.trim_start();
    LANE_FIXES.iter().copied().find(|c| {
        e.strip_prefix(c.as_str())
            .and_then(|rest| rest.strip_prefix(':'))
            .is_some_and(|message| caster_merge::merge::lane_can_fix(*c, message))
    })
}

/// What a slice's steps say of the fix step its merge or proof action is now (E3), counted in the engine's run
/// (`since`, as [`Tries`] counts).
#[derive(Debug, Default)]
struct Sent<'a> {
    /// The step a fix step serves now, no fix step done since: the slice's last merge step when its stage conflicted,
    /// or when it was refused for what the lane can fix ([`lane_fix`]) under a code no fix step was sent back for
    /// before in the run; or its last proof step when its subject conflicted (specialists §7.3).
    fix: Option<&'a StepRecord>,
    /// The slice's last merge step when it was refused for what the lane can fix under a code a fix step was already
    /// sent back for, and done, in the run: the refusal came back after the lane's fix, so the merge of that action
    /// (its `why`) is left to the owner, with no second round.
    again: Option<&'a StepRecord>,
}

fn sent_back<'a>(steps: &'a [StepRecord], slice: &str, since: Option<DateTime<Utc>>) -> Sent<'a> {
    let before_run = |s: &StepRecord| since.is_some_and(|run| s.started_at.is_some_and(|at| at < run));
    let mut out = Sent::default();
    // The lane-fixable code `out.fix` holds, and the codes a done fix step served in the run.
    let mut pending: Option<ErrorCode> = None;
    let mut sent: Vec<ErrorCode> = Vec::new();
    for s in steps.iter().filter(|s| s.slice.as_deref() == Some(slice)) {
        let refused = (s.kind == StepKind::Merge && s.state == StepState::Failed && !before_run(s))
            .then(|| lane_fix(s.error.as_deref()))
            .flatten();
        match (s.kind, s.state, refused) {
            (StepKind::Merge | StepKind::Proof, StepState::Failed, _) if conflicted(s.error.as_deref()) => {
                out = Sent {
                    fix: Some(s),
                    again: None,
                };
                pending = None;
            }
            (StepKind::Merge, StepState::Failed, Some(code)) => {
                if sent.contains(&code) {
                    out = Sent {
                        fix: None,
                        again: Some(s),
                    };
                    pending = None;
                } else {
                    out = Sent {
                        fix: Some(s),
                        again: None,
                    };
                    pending = Some(code);
                }
            }
            (StepKind::Merge | StepKind::Proof, _, _) => {
                out = Sent::default();
                pending = None;
            }
            (StepKind::Fix, StepState::Done, _) => {
                out.fix = None;
                sent.extend(pending.take());
            }
            _ => {}
        }
    }
    out
}

/// The step a fix step of the slice serves now ([`Sent::fix`]): its merge, or its proof, is a fix step's (E3).
fn last_conflict<'a>(steps: &'a [StepRecord], slice: &str, since: Option<DateTime<Utc>>) -> Option<&'a StepRecord> {
    sent_back(steps, slice, since).fix
}

/// Whether a merge action of the slice is a fix step (E3): its review has FIX items and no fix yet, or its last
/// stage conflicted, or was refused for what the lane can fix, and no fix step is done since.
fn needs_fix(view: &TickView, steps: &[StepRecord], slice: Option<&str>, since: Option<DateTime<Utc>>) -> bool {
    slice.is_some_and(|id| view.to_fix.iter().any(|x| x == id) || last_conflict(steps, id, since).is_some())
}

/// The action of a step that serves no action of `next`: a plan or a slices step.
fn own_action(why: &str) -> NextAction {
    let mut a = NextAction::default();
    a.why = why.to_string();
    a
}

fn is_opus(model: &str) -> bool {
    model.to_ascii_lowercase().contains("opus")
}

/// Whether a step is under way for the slice: any step of the slice, since a slice with a running step gets no
/// second one (a build whose report went back to its session must not get a review meanwhile). For an action
/// without a slice (a push), a step of this kind (a launch counts its worktree too).
fn busy(steps: &[StepRecord], kind: StepKind, launch: bool, slice: Option<&str>) -> bool {
    steps.iter().any(|s| {
        let under_way = matches!(
            s.state,
            StepState::Queued | StepState::Running | StepState::WaitingOwner | StepState::Limited
        );
        let same = match slice {
            Some(_) => s.slice.as_deref() == slice,
            None => s.slice.is_none() && (s.kind == kind || (launch && s.kind == StepKind::Worktree)),
        };
        under_way && same
    })
}

/// Whether a plan step that took in a request (its `why`, [`intake_why`]) ended done in this engine run (`since`, as
/// [`Tries`] counts): a done intake step has recorded the request's outcome, or found it closed, so a request still
/// open after one is never taken in again by this run. A guard against a loop: the attempts that failed in a row
/// start again from zero after a done step.
fn took_in(steps: &[StepRecord], why: &str, since: Option<DateTime<Utc>>) -> bool {
    steps.iter().any(|s| {
        s.kind == StepKind::Plan
            && s.slice.is_none()
            && s.action == why
            && s.state == StepState::Done
            && !since.is_some_and(|run| s.started_at.is_some_and(|at| at < run))
    })
}

/// The `why` of every debt job (specialists §6.2), so a specialist's measurement and its retries count as one
/// action's attempts (its slice part names the specialist).
pub const DEBT_WHY: &str = "debt: a first exam's regression items run on the integration head";

/// The `why` of every re-measure (specialists §6.5), so the re-measure and its retries count as one action's
/// attempts.
pub const REMEASURE_WHY: &str = "remeasure: the proof environment changed; goldens and noise floors run again";

/// The `why` of every cleanup step, so the cleanup after a merge and its retries count as one action's attempts.
pub const CLEANUP_WHY: &str = "merged: the lane's worktree and branch go";

/// The action a cleanup step serves.
fn cleanup_action(slice: &str) -> NextAction {
    let mut a = NextAction::default();
    a.id = Some(slice.to_string());
    a.why = CLEANUP_WHY.to_string();
    a
}

/// What already served one action (same slice and `why`; a launch: its worktree and build steps).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Tries {
    /// The attempts so far (a launch's attempt starts with its worktree step).
    all: u32,
    /// The attempts that failed in a row since the last one that did not fail (done or cancelled). A launch's
    /// worktree that worked is part of the same attempt as its build, so it neither counts nor resets. A failed step
    /// that started before the engine run's start (`since`) does not count: starting the engine again retries an
    /// action left to the owner. A merge refused for what only an owner act lifts ([`owner_wait`]) is no failed try
    /// either: `next` holds the merge until the act, after which it has its full tries, so the refusal starts the
    /// count again. Refused with the same code right after (`next` ranked the merge while the refusal stood: it was
    /// not recorded, or recorded without its commit), it counts, so such a merge does not loop; only the first of
    /// such a run is free. A merge refused for what its lane can fix ([`lane_fix`]) is read the same way: the slice
    /// goes back to its lane as a fix step ([`sent_back`]) instead of a failed try, and the same refusal after that
    /// fix is left to the owner ([`Sent::again`]).
    failed_in_row: u32,
    /// The error of the last failure that counts.
    last_error: Option<String>,
}

fn tries(
    steps: &[StepRecord],
    kind: StepKind,
    launch: bool,
    slice: Option<&str>,
    why: &str,
    since: Option<DateTime<Utc>>,
) -> Tries {
    let first = if launch { StepKind::Worktree } else { kind };
    let mut t = Tries::default();
    let mine = steps.iter().filter(|s| {
        (s.kind == kind || (launch && s.kind == StepKind::Worktree)) && s.slice.as_deref() == slice && s.action == why
    });
    let before_run = |s: &StepRecord| since.is_some_and(|run| s.started_at.is_some_and(|at| at < run));
    // The previous attempt's refusal that waited for an owner act, if it was one.
    let mut waited: Option<ErrorCode> = None;
    for s in mine {
        if s.kind == first {
            t.all += 1;
        }
        let wait = (kind == StepKind::Merge && s.state == StepState::Failed)
            .then(|| owner_wait(s.error.as_deref()).or_else(|| lane_fix(s.error.as_deref())))
            .flatten();
        match s.state {
            StepState::Failed if before_run(s) => {}
            StepState::Failed if wait.is_some() && wait != waited => {
                t.failed_in_row = 0;
                t.last_error = None;
            }
            StepState::Failed => {
                t.failed_in_row += 1;
                t.last_error = s.error.clone();
            }
            StepState::Done if launch && s.kind == StepKind::Worktree => {}
            StepState::Done | StepState::Cancelled => {
                t.failed_in_row = 0;
                t.last_error = None;
            }
            _ => {}
        }
        waited = wait.filter(|_| !before_run(s));
    }
    t
}

/// The most IDs a note of the plan's reason lists.
const NOTE_LIST_MAX: usize = 6;

/// `R1, R2` or, past [`NOTE_LIST_MAX`], `R1, ..., R6 and 3 more`.
fn few(ids: &[String]) -> String {
    let shown = ids.iter().take(NOTE_LIST_MAX).cloned().collect::<Vec<_>>().join(", ");
    match ids.len().saturating_sub(NOTE_LIST_MAX) {
        0 => shown,
        more => format!("{shown} and {more} more"),
    }
}

/// "once", "twice", "3 times".
fn times(n: u32) -> String {
    match n {
        1 => "once".into(),
        2 => "twice".into(),
        n => format!("{n} times"),
    }
}

/// The note for an action left to the owner: `left to the owner: <kind> <slice>: failed twice (<last error>)`.
fn left_note(what: &str, slice: Option<&str>, t: &Tries) -> String {
    let mut s = format!("left to the owner: {what}");
    if let Some(id) = slice.filter(|s| !s.is_empty()) {
        s.push(' ');
        s.push_str(id);
    }
    s.push_str(&format!(": failed {}", times(t.failed_in_row)));
    if let Some(e) = t.last_error.as_deref().filter(|e| !e.trim().is_empty()) {
        s.push_str(&format!(" ({})", e.lines().next().unwrap_or_default().trim()));
    }
    s
}

/// The note for a merge whose refusal the lane can fix came back after the lane's fix ([`Sent::again`]):
/// `left to the owner: merge <slice>: refused again after the lane's fix (<error>)`.
fn refused_again_note(slice: &str, error: Option<&str>) -> String {
    let mut s = format!("left to the owner: merge {slice}: refused again after the lane's fix");
    if let Some(e) = error.filter(|e| !e.trim().is_empty()) {
        s.push_str(&format!(" ({})", e.lines().next().unwrap_or_default().trim()));
    }
    s
}

/// "fourth", "fifth": the ordinal of a waiting round past the cap.
fn ordinal(n: u32) -> String {
    match n {
        1 => "first".into(),
        2 => "second".into(),
        3 => "third".into(),
        4 => "fourth".into(),
        5 => "fifth".into(),
        n => format!("{n}th"),
    }
}

/// The tag of a question in a step record: `Q<n>`.
fn tag(n: u32) -> String {
    format!("Q{n}")
}

/// The launches whose build is due: the slice's last step is its worktree step, which ended done (its `[lane]
/// setup` ran as a job and ended after the tick that started it, or the engine ended between the worktree and its
/// build), the slice is not merged, and `next` proposes no review, decision or merge of it (work done elsewhere
/// moved it on). Each such worktree step, in slice order. A worktree step a build, or any other step of the slice,
/// followed is not one: a build that failed to start fails as it always did.
fn builds_due<'a>(steps: &'a [StepRecord], view: &TickView) -> Vec<&'a StepRecord> {
    let mut last: BTreeMap<&str, &StepRecord> = BTreeMap::new();
    for s in steps {
        if let Some(id) = s.slice.as_deref() {
            last.insert(id, s);
        }
    }
    let moved_on = |id: &str| {
        view.actions.iter().any(|a| {
            a.id.as_deref() == Some(id)
                && matches!(
                    a.kind,
                    ActionKind::Proof | ActionKind::Review | ActionKind::Decide | ActionKind::Merge
                )
        })
    };
    last.into_iter()
        .filter(|(id, s)| {
            s.kind == StepKind::Worktree
                && s.state == StepState::Done
                && !view.merged.iter().any(|m| m == id)
                && !moved_on(id)
        })
        .map(|(_, s)| s)
        .collect()
}

/// The action a due build serves: its launch's, as the worktree step recorded it.
fn launch_action(slice: &str, why: &str) -> NextAction {
    let mut a = NextAction::default();
    a.kind = ActionKind::Launch;
    a.id = Some(slice.to_string());
    a.why = why.to_string();
    a
}

/// The slices that open questions of waiting steps block (their `blocks`): they do not launch (engine §7).
fn blocked_slices(view: &TickView, steps: &[StepRecord]) -> BTreeSet<String> {
    steps
        .iter()
        .filter(|s| s.state == StepState::WaitingOwner)
        .flat_map(|s| s.questions.iter())
        .filter_map(|t| view.questions.iter().find(|q| tag(q.n) == t.trim() && q.is_open()))
        .flat_map(|q| q.blocks.iter().map(|b| b.trim().to_string()))
        .filter(|b| !b.is_empty())
        .collect()
}

/// "waiting on the owner: <step> (Q1, Q2); …", for the waiting steps.
fn waiting_note(steps: &[StepRecord]) -> Option<String> {
    let parts: Vec<String> = steps
        .iter()
        .filter(|s| s.state == StepState::WaitingOwner)
        .map(|s| format!("{} ({})", s.step, s.questions.join(", ")))
        .collect();
    (!parts.is_empty()).then(|| format!("waiting on the owner: {}", parts.join("; ")))
}

/// What a tick starts (engine §6), in the ranking of `next`:
///
/// - during an owner hold, nothing;
/// - first, at most one cleanup, for a slice of `cleanups` (merged, its engine lane still there); it does not end
///   the plan;
/// - then the build of each launch whose worktree step ended done and is still the slice's last step ([`builds_due`]:
///   its `[lane] setup` commands ran as a job, which ended after the tick that started it, or the engine ended
///   between the worktree and its build), an agent step held back as a launch is (the slots, the holds, a blocking
///   question, a specialist that starts nothing); `next` no longer proposes the launch of such a slice, whose lane is
///   recorded, and an action of `next` for it waits;
/// - an agent step (a launch's build included) only while fewer than `[engine] max_agents` run, not under a budget
///   hold, not for an opus role under a slow verdict, and never when `agents` is false;
/// - a mechanical step (push, merge) or a launch ends the plan: it changes the project, so the next tick ranks
///   again;
/// - no step for a slice that already has one under way (a step waiting on the owner included), nor for an action
///   whose attempts failed `max_attempts` times in a row: that one is left to the owner, and the plan's reason says
///   so. Only the failures of steps that started at the engine run's start (`run_started`) or later count, so
///   starting the engine again retries an action left to the owner;
/// - no launch of a slice that an open question of a waiting step blocks (engine §7); a waiting step does not count
///   toward `max_agents`. When nothing starts and nothing runs while steps wait, the state word is `waiting`;
/// - while a usage limit holds (`view.limited_until`), no agent step, and the state word is `limited` unless a hold
///   applies (E3); the limit's reason joins the hold's, or any other, and never replaces it;
/// - a merge whose review has FIX items not yet fixed, or whose last stage conflicted with no fix since, is a fix
///   step (E3); a merge that failed `max_attempts` times in a row in this run is left to the owner, fix steps
///   between them or not, so a conflict that comes back after every fix ends with the owner. A refusal that waits for
///   an owner act (`PROTECTED_PATH_TOUCHED`, `REBASELINE_PENDING`: [`owner_wait`]) is no failed try and starts the
///   count again, since `next` holds the merge until the act; the same refusal right after it counts;
/// - when no mechanical step or launch ended the plan: a `slices` step while a plan step's slices wait in
///   `@ops/engine/plan.json`, else a plan step while the plan has no slice (E3) or an owner's request is open
///   (`view.requests_open`, specialists §5.1): `(plan_empty || requests_open) && !plan_pending`, one plan step at a
///   time, so planning stops once intake has answered;
/// - that plan step takes in the oldest open request ([`intake_why`], its record naming the request), else plans the
///   first milestone; a request whose intake failed `max_attempts` times in a row in this run, or whose intake ended
///   done in this run and left it open, is left to the owner and the next one is taken in;
/// - neither while those slices are a request's whose quote waits for the owner's go (`view.quote`, specialists
///   §5.1): the reason says so, an intake waiting meanwhile too, and the state word is `waiting` when nothing else
///   starts or runs;
/// - no agent step of a slice whose specialist starts nothing (`view.paused_specialists`, R-SPEC-05: retired in the
///   trusted config, held by the owner, or paused by the engine, specialists §9.2), a fix a merge turned into
///   included, while its mechanical steps go on: the reason names each hold and pause and how the owner lifts it (a
///   retirement only when a step of its slices was held back), and the state word is `waiting` when such a step is
///   held back and nothing else starts or runs. `next` already proposes no launch of such a slice, and caps each
///   specialist's lanes at its `max_parallel`;
/// - a machine lease (specialists §8, `view.leases`): no proof while another slice's building lane, fix step under
///   way or running proof job holds a lease its items take, and no fix step while another slice's running proof job
///   holds one its slice's `touches` name (a fix beside a building lane is what it always was); `next` already
///   launches nothing on a lease that is held or that a due proof takes (a waiting proof goes first). A step this
///   tick starts takes its leases at once: a later proof or launch on them waits, a later fix only for a proof job.
///   The reason names each wait and what holds the lease;
/// - a slice its latest lane report rejects gets a brief step once, when `next` briefs it again (§3.2); one it does
///   not (`view.rejected`) gets only the owner's card from `next`, which no step serves: the reason names it as
///   waiting for the owner, and the state word is `waiting` when nothing else starts or runs;
/// - the machine (specialists §8, `view.leases.machine`): by day, no proof whose items take `@machine/display` or
///   `@machine/quiet` starts until the owner's `machine` act lets it (one recorded at or after the engine queued it,
///   `caster_state::proof::machine_queue`) or the night window opens; the reason says what it waits for, and the
///   state word is `waiting` when nothing else starts or runs;
/// - the night job (specialists §8, `next`'s proof action that names no slice, ranked before the slices' proofs):
///   queued with its leases free, no new agent step starts (a drain), and it starts once no agent step runs and the
///   one proof job slot is free; under way, or once started in the tick, no agent step and no merge starts (a push, a
///   cleanup and a plan's slices go on). Its attempts count as a slice proof's do. [`Plan::awake`] says whether the
///   keep-awake request is wanted: the night job queued or under way.
pub fn plan(
    view: &TickView,
    steps: &[StepRecord],
    cfg: &ProjectConfig,
    agents: bool,
    max_attempts: u32,
    cleanups: &[String],
    run_started: Option<DateTime<Utc>>,
) -> Plan {
    let mut out = Plan {
        state: EngineWord::Running,
        ..Plan::default()
    };
    // A usage limit's reason joins a hold's (or any other), never replaces it.
    let limit = if view.limit_stuck {
        Some(LIMIT_STUCK_REASON.to_string())
    } else {
        view.limited_until.map(|until| {
            format!(
                "a usage limit holds the agent steps until {} UTC",
                until.format("%Y-%m-%d %H:%M")
            )
        })
    };
    let with_limit = |reason: &str| match &limit {
        Some(l) if reason.is_empty() => l.clone(),
        Some(l) => format!("{reason}; {l}"),
        None => reason.to_string(),
    };
    // The night job (specialists §8), read before any hold: a job under way keeps the machine awake whatever holds the
    // steps that have not started.
    let night = night_state(view, steps, max_attempts, run_started);
    out.awake = night.running;
    if view.hold.active {
        out.state = EngineWord::Held;
        out.reason = with_limit(&match view.hold.reason.as_deref().filter(|r| !r.trim().is_empty()) {
            Some(r) => format!("the owner's hold is active ({}): no new step starts", r.trim()),
            None => "the owner's hold is active: no new step starts".to_string(),
        });
        return out;
    }
    match view.verdict {
        Verdict::Hold => {
            out.state = EngineWord::Held;
            out.reason = "the budget verdict is hold: no new agent step starts".into();
        }
        Verdict::Slow => out.reason = "the budget verdict is slow: no new opus step starts".into(),
        _ => {}
    }
    // The budget hold's reason stays: it says why no agent step starts whatever this caster can run.
    if !agents && view.verdict != Verdict::Hold {
        out.reason = "this caster runs no agent steps yet: mechanical steps only".into();
    }
    // A hold keeps its word; else a usage limit makes the word `limited`.
    if limit.is_some() {
        if out.state != EngineWord::Held {
            out.state = EngineWord::Limited;
        }
        out.reason = with_limit(&out.reason);
    }
    // The night job (specialists §8): queued with its leases free, it drains (no new agent step starts, so the running
    // ones end and it can start); under way, it keeps the machine quiet (no agent step and no merge starts: a merge's
    // gate is the load a quiet item must not measure). Keep-awake while it is queued or under way (queued under an
    // owner's hold, it starts nothing, so the machine may sleep).
    out.awake = night.running || night.queued;
    let agents = agents && view.limited_until.is_none() && !view.limit_stuck && !night.running && !night.drains;
    let mut quiet = night.running;
    let max_attempts = max_attempts.max(1);
    let mut left: Vec<String> = Vec::new();
    if night.running {
        left.push("the night job runs: no agent step or merge starts until it ends".into());
    }
    let mut quiet_merges: Vec<String> = Vec::new();
    for id in cleanups {
        let slice = Some(id.as_str());
        if busy(steps, StepKind::Cleanup, false, slice) {
            continue;
        }
        let t = tries(steps, StepKind::Cleanup, false, slice, CLEANUP_WHY, run_started);
        if t.failed_in_row >= max_attempts {
            left.push(left_note(StepKind::Cleanup.as_str(), slice, &t));
            continue;
        }
        out.starts.push(Start {
            kind: StepKind::Cleanup,
            launch: false,
            slice: Some(id.clone()),
            attempt: t.all + 1,
            action: cleanup_action(id),
            request: None,
        });
        break;
    }
    let running = steps
        .iter()
        .filter(|s| s.kind.is_agent() && s.state == StepState::Running)
        .count();
    let max = usize::try_from(cfg.engine.max_agents.max(1)).unwrap_or(usize::MAX);
    let mut free = max.saturating_sub(running);
    // Proof jobs take no `max_agents` slot (specialists §7.3). Every job shares the two proof trees
    // (`.proof/display`, `.proof/headless`), which only one job at a time may reset and run in, so one proof job
    // runs at a time: `[proof] max_jobs` above 1 waits for trees of each job's own.
    let mut proofs = steps
        .iter()
        .filter(|s| s.kind == StepKind::Proof && s.state == StepState::Running)
        .count();
    let max_proofs = 1;
    let blocked = blocked_slices(view, steps);
    let mut held_back: Vec<String> = Vec::new();
    // The machine leases (specialists §8) the steps this tick starts take, each with that step's words: `next` read
    // the leases before any of them started.
    let mut taken: BTreeMap<String, (String, bool)> = BTreeMap::new();
    let mut lease_waits: Vec<String> = Vec::new();
    // A proof waits for the owner's `machine` act (specialists §8).
    let mut machine_back = false;
    // The specialists that start nothing whose slices had a step to start (R-SPEC-05, specialists §9.2).
    let mut paused_back: BTreeSet<String> = BTreeSet::new();
    // First the builds of the launches under way (SP11.b): an agent step each, held back as a launch is.
    let mut due: BTreeSet<String> = BTreeSet::new();
    for wt in builds_due(steps, view) {
        let Some(id) = wt.slice.clone() else {
            continue;
        };
        due.insert(id.clone());
        let slice = Some(id.as_str());
        if busy(steps, StepKind::Build, false, slice) {
            continue;
        }
        if blocked.contains(&id) {
            held_back.push(id);
            continue;
        }
        if let Some(sp) = specialist_for(cfg, slice).filter(|sp| view.paused_specialists.contains_key(sp)) {
            paused_back.insert(sp);
            continue;
        }
        if !may_run(view, cfg, agents, StepKind::Build, slice, free) {
            continue;
        }
        free -= 1;
        out.starts.push(Start {
            kind: StepKind::Build,
            launch: false,
            slice: Some(id.clone()),
            attempt: wt.attempt.max(1),
            action: launch_action(&id, &wt.action),
            request: None,
        });
    }
    // A mechanical step or a launch ends the plan: it changes the project.
    let mut closed = false;
    for a in &view.actions {
        let Some((mut kind, launch)) = step_for(a.kind) else {
            continue;
        };
        let slice = a.id.as_deref();
        if busy(steps, kind, launch, slice) || slice.is_some_and(|id| due.contains(id)) {
            continue;
        }
        if launch && slice.is_some_and(|id| blocked.contains(id)) {
            held_back.push(slice.unwrap_or_default().to_string());
            continue;
        }
        if matches!(kind, StepKind::Merge | StepKind::Proof) {
            // A refusal the lane can fix that came back after the lane's fix: one round only, then the owner. Bound
            // to the action it refused (its `why`, as `tries` counts): a lane the owner moved on and a new review
            // judged is a new action, merged once before it is left again.
            if kind == StepKind::Merge
                && let Some(id) = slice
                && let Some(again) = sent_back(steps, id, run_started).again.filter(|s| s.action == a.why)
            {
                left.push(refused_again_note(id, again.error.as_deref()));
                continue;
            }
            let own = tries(steps, kind, false, slice, &a.why, run_started);
            if own.failed_in_row >= max_attempts {
                left.push(left_note(kind.as_str(), slice, &own));
                continue;
            }
            // A proof whose subject conflicted takes the conflict path first: a fix step (specialists §7.3).
            let fix = if kind == StepKind::Merge {
                needs_fix(view, steps, slice, run_started)
            } else {
                slice.is_some_and(|id| last_conflict(steps, id, run_started).is_some())
            };
            if fix {
                // A slice its proof blocks gets no fix step (specialists §5.4): the owner acts on it.
                if slice.is_some_and(|id| view.blocked.iter().any(|b| b.id == id)) {
                    continue;
                }
                kind = StepKind::Fix;
            }
        }
        // The night job under way, or started in this tick: no merge starts.
        if quiet && kind == StepKind::Merge {
            quiet_merges.push(slice.unwrap_or_default().to_string());
            continue;
        }
        // A slice of a specialist that starts nothing (retired, held or paused) starts no agent step; its
        // mechanical steps (a merge) go on (R-SPEC-05).
        if kind.is_agent()
            && let Some(id) = specialist_for(cfg, slice).filter(|id| view.paused_specialists.contains_key(id))
        {
            paused_back.insert(id);
            continue;
        }
        let t = tries(steps, kind, launch, slice, &a.why, run_started);
        if t.failed_in_row >= max_attempts {
            let what = if launch { "launch" } else { kind.as_str() };
            left.push(left_note(what, slice, &t));
            continue;
        }
        // A machine lease (specialists §8): a proof waits while another slice's lane, fix step or proof job holds a
        // lease its items take, a fix step while another slice's proof job holds one its slice's `touches` name, and
        // any of them, a launch included, while a step started in this tick takes one.
        if let Some(id) = slice {
            let (what, takes, wait) = match kind {
                StepKind::Proof => ("the proof", view.leases.proofs.get(id), view.leases.proof_waits(id)),
                StepKind::Fix => ("the fix step", view.leases.touches.get(id), view.leases.fix_waits(id)),
                _ if launch => ("the launch", view.leases.touches.get(id), None),
                _ => ("", None, None),
            };
            // A fix step waits only for a proof job (as `fix_waits`); the others for any step.
            let wait = wait.or_else(|| {
                takes?.iter().find_map(|t| {
                    taken
                        .get(t)
                        .filter(|(_, by_proof)| kind != StepKind::Fix || *by_proof)
                        .map(|(by, _)| format!("`{t}`, which {by} starting now takes"))
                })
            });
            if let Some(w) = wait {
                lease_waits.push(format!("{what} of {id} waits for {w}"));
                continue;
            }
            // By day, a proof that takes the machine waits for the owner's `machine` act, or the night window.
            if kind == StepKind::Proof
                && let Some(takes) = view.leases.machine.get(id)
            {
                lease_waits.push(format!(
                    "the proof of {id} waits for {}",
                    view.proof.machine_wait(takes)
                ));
                machine_back = true;
                continue;
            }
        } else if kind == StepKind::Proof {
            // The night job starts with no lease it takes held, then with no agent step running (it drains them).
            let wait = view.leases.night_waits().or_else(|| {
                view.leases.night.iter().find_map(|t| {
                    taken
                        .get(t)
                        .map(|(by, _)| format!("`{t}`, which {by} starting now takes"))
                })
            });
            if let Some(w) = wait {
                lease_waits.push(format!("the night job waits for {w}"));
                continue;
            }
            let busy_agents = steps
                .iter()
                .filter(|s| s.kind.is_agent() && s.state == StepState::Running)
                .count();
            if busy_agents > 0 {
                let n = if busy_agents == 1 {
                    "1 agent step".to_string()
                } else {
                    format!("{busy_agents} agent steps")
                };
                lease_waits.push(format!(
                    "the night job waits for {n} to end; no agent step starts meanwhile"
                ));
                continue;
            }
        }
        // What this step takes, once started: a proof job its items' leases, a fix step its slice's, the night job
        // quiet and its runs' leases.
        let takes = match (kind, slice) {
            (StepKind::Proof, Some(id)) => view
                .leases
                .proofs
                .get(id)
                .map(|t| (t, format!("the proof job of {id}"), true)),
            (StepKind::Fix, Some(id)) => view
                .leases
                .touches
                .get(id)
                .map(|t| (t, format!("the fix step of {id}"), false)),
            (StepKind::Proof, None) => Some((&view.leases.night, "the night job".to_string(), true)),
            _ => None,
        };
        let take = |taken: &mut BTreeMap<String, (String, bool)>| {
            for (tokens, by, by_proof) in takes.iter() {
                for t in tokens.iter() {
                    taken.entry(t.clone()).or_insert_with(|| (by.clone(), *by_proof));
                }
            }
        };
        let start = Start {
            kind,
            launch,
            slice: a.id.clone(),
            attempt: t.all + 1,
            action: a.clone(),
            request: None,
        };
        if kind.is_agent() {
            if !may_run(view, cfg, agents, kind, slice, free) {
                continue;
            }
            free -= 1;
            take(&mut taken);
            out.starts.push(start);
            if launch {
                closed = true;
                break;
            }
        } else if kind == StepKind::Proof {
            // A job: it runs outside the tick and changes nothing the ranking reads until it ends.
            if proofs >= max_proofs {
                if slice.is_none() {
                    lease_waits.push("the night job waits for the proof job that runs".into());
                }
                continue;
            }
            proofs += 1;
            take(&mut taken);
            // The night job keeps the machine quiet from now on: no merge after it in this tick.
            quiet |= slice.is_none();
            out.starts.push(start);
        } else {
            out.starts.push(start);
            closed = true;
            break;
        }
    }
    // The plan (E3): a plan step's slices first, then a plan step when the plan has none or an owner's request is
    // open (specialists §5.1). A request's quote that waits for the owner's go adds none of its slices, and no plan
    // step starts meanwhile, an intake included.
    let quote_waits = view.plan_pending && view.quote.as_ref().is_some_and(|q| q.held);
    if let Some(q) = view.quote.as_ref().filter(|_| quote_waits) {
        left.push(q.waits());
        if !view.requests_open.is_empty() {
            left.push(format!("the intake of {} waits until then", few(&view.requests_open)));
        }
    } else if !closed && view.plan_pending && !busy(steps, StepKind::Slices, false, None) {
        let t = tries(steps, StepKind::Slices, false, None, SLICES_WHY, run_started);
        if t.failed_in_row >= max_attempts {
            left.push(left_note(StepKind::Slices.as_str(), None, &t));
        } else {
            out.starts.push(Start {
                kind: StepKind::Slices,
                launch: false,
                slice: None,
                attempt: t.all + 1,
                action: own_action(SLICES_WHY),
                request: None,
            });
        }
    } else if !closed
        && (view.plan_empty || !view.requests_open.is_empty())
        && !view.plan_pending
        && !busy(steps, StepKind::Plan, false, None)
        && !busy(steps, StepKind::Slices, false, None)
    {
        // One plan step at a time: an open request's intake first, the oldest first, then the first milestone's
        // plan of an empty plan. A request whose intake is left to the owner yields to the next.
        let mut intake = None;
        for id in &view.requests_open {
            let why = intake_why(id);
            let t = tries(steps, StepKind::Plan, false, None, &why, run_started);
            if t.failed_in_row >= max_attempts {
                left.push(left_note("intake", Some(id), &t));
            } else if took_in(steps, &why, run_started) {
                left.push(format!(
                    "left to the owner: intake {id}: a plan step that took it in ended done, and it is still open"
                ));
            } else {
                intake = Some((Some(id.clone()), why, t));
                break;
            }
        }
        let milestone = || {
            let t = tries(steps, StepKind::Plan, false, None, PLAN_WHY, run_started);
            (None, PLAN_WHY.to_string(), t)
        };
        if let Some((request, why, t)) = intake.or_else(|| view.plan_empty.then(milestone)) {
            if t.failed_in_row >= max_attempts {
                left.push(left_note(StepKind::Plan.as_str(), None, &t));
            } else if may_run(view, cfg, agents, StepKind::Plan, None, free) {
                out.starts.push(Start {
                    kind: StepKind::Plan,
                    launch: false,
                    slice: None,
                    attempt: t.all + 1,
                    action: own_action(&why),
                    request,
                });
            }
        }
    }
    if !held_back.is_empty() {
        left.push(format!(
            "an open question of a waiting step blocks the launch of {}",
            held_back.join(", ")
        ));
    }
    left.extend(lease_waits);
    if !quiet_merges.is_empty() {
        left.push(format!(
            "the merge of {} waits for the night job to end",
            few(&quiet_merges)
        ));
    }
    // Each specialist that starts nothing and waits on the owner is named with how to lift it; a retired one only
    // when a step of its slices was held back.
    left.extend(
        view.paused_specialists
            .iter()
            .filter(|(id, _)| paused_back.contains(*id) || !cfg.specialists.get(*id).is_some_and(|s| s.paused))
            .map(|(_, line)| line.clone()),
    );
    // A slice its latest lane report rejects gets no step of `next`'s, only the owner's card.
    if !view.rejected.is_empty() {
        let verb = if view.rejected.len() == 1 { "waits" } else { "wait" };
        left.push(format!(
            "{} {verb} for the owner: rejected, `Accepted: no` in the latest lane report (`caster next` shows the card)",
            few(&view.rejected)
        ));
    }
    if let Some(note) = waiting_note(steps) {
        if out.state == EngineWord::Running && out.starts.is_empty() && running == 0 {
            out.state = EngineWord::Waiting;
        }
        left.insert(0, note);
    } else if (quote_waits || !paused_back.is_empty() || !view.rejected.is_empty() || machine_back)
        && out.state == EngineWord::Running
        && out.starts.is_empty()
        && running == 0
    {
        out.state = EngineWord::Waiting;
    }
    if !left.is_empty() {
        let notes = left.join("; ");
        out.reason = if out.reason.is_empty() {
            notes
        } else {
            format!("{}; {notes}", out.reason)
        };
    }
    out
}

/// The message that resumes a waiting step, and what the ledger may say of it (engine §7).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Reply {
    /// "The owner answered:", then one line per question: its answer, or that it takes its default, or that it has
    /// none. Owner text: it goes to the agent only.
    pub message: String,
    /// The questions the message carries, by number.
    pub questions: Vec<u32>,
    /// Some question was not answered: an `ask release` let the step go.
    pub released: bool,
}

/// The reply to a step that waits on `waits` (its `Q<n>` tags), from the questions file: `Some` once every question
/// is answered, or when `released` (an `ask release` after the step began to wait), each unanswered question then
/// with its default, or named as unanswered when it has none; `None` while the step still waits.
pub fn reply_to(waits: &[String], questions: &[Question], released: bool) -> Option<Reply> {
    let one_line = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut lines = vec!["The owner answered:".to_string()];
    let mut out = Reply::default();
    for t in waits {
        let Some(n) = t.trim().strip_prefix('Q').and_then(|d| d.parse::<u32>().ok()) else {
            continue;
        };
        let q = questions.iter().find(|q| q.n == n);
        match q
            .and_then(|q| q.answer.as_deref())
            .map(one_line)
            .filter(|a| !a.is_empty())
        {
            Some(answer) => lines.push(format!("Q{n}: {answer}")),
            None if !released => return None,
            None => {
                out.released = true;
                match q
                    .and_then(|q| q.default.as_deref())
                    .map(one_line)
                    .filter(|d| !d.is_empty())
                {
                    Some(d) => lines.push(format!("Q{n}: not answered; take its default: {d}.")),
                    None => lines.push(format!(
                        "Q{n}: not answered, and it has no default: choose yourself, and name your choice in your \
                         final output."
                    )),
                }
            }
        }
        out.questions.push(n);
    }
    if out.questions.is_empty() {
        return None;
    }
    lines.push("Go on from where you stopped.".to_string());
    out.message = lines.join("\n");
    Some(out)
}

/// The turns a step may end waiting on the owner (engine §7). A fourth fails the step: an agent that keeps waiting
/// is stuck, and the owner reads why.
pub const MAX_WAIT_ROUNDS: u32 = 3;

/// The first `RESULT_LINES` lines of a text.
fn clip(text: &str) -> String {
    text.lines().take(RESULT_LINES).collect::<Vec<_>>().join("\n")
}

/// The engine of one project.
pub struct Engine {
    root: PathBuf,
    ops: PathBuf,
    ctx_for: CtxFactory,
    agents: Box<dyn Agents>,
    /// The job side ([`Engine::with_jobs`]): none by default.
    jobs: Box<dyn Jobs>,
    registry: Registry,
    opts: EngineOptions,
    pid: u32,
    started_at: Option<DateTime<Utc>>,
    word: EngineWord,
    reason: String,
    /// The reset of the usage limit that holds the agent steps, while it holds (E3).
    limited_until: Option<DateTime<Utc>>,
    /// The usage-limit hits since the last agent step that ended done that [`LimitBacking::Said`] did not back (E3).
    limit_hits: u32,
    /// Repeated hits hold the engine `limited` with no reset, until `engine start` (E3).
    limit_stuck: bool,
    /// The specialists whose steps the engine starts no more of, until the owner answers their questions
    /// (specialists §9.2); kept in `state.json` across restarts.
    paused: Vec<PausedSpecialist>,
    /// The specialists that start nothing, by ID with their lines (R-SPEC-05): these pauses, the config's
    /// retirements and the owner's holds ([`files::stopped_specialists`]), as of the last tick, or of the start.
    stopped: BTreeMap<String, String>,
    /// Per specialist, the Claude Code version its contract was last confirmed on (specialists §9.2).
    confirmed: Vec<ConfirmedContract>,
    /// The Claude Code version read for this tick's starts, once read: `<cli> --version` runs at most once a tick.
    version_read: Option<Option<String>>,
    /// The Claude sessions every context of this engine reads, cached ([`crate::sessions`]).
    sessions: Arc<Mutex<SessionsMemo>>,
    /// The keep-awake holder while the night job is queued or under way (specialists §8, [`crate::awake`]).
    awake: crate::awake::Awake,
    /// The engine commits the steps that ended handed over, by step, which the tick commits once ([`crate::commit`]).
    batch: BTreeMap<String, crate::commit::Pending>,
    /// The integration head at which no specialist's debt was due ([`crate::commit::debts_due`]): its exams are not
    /// read again until the head moves.
    debt_quiet: Option<String>,
    /// The proof jobs queued for the machine (specialists §8, `caster_state::proof::machine_queue`), each with when
    /// an engine first saw it due; kept in `state.json` across restarts, so an owner's `machine` act made while the
    /// engine is stopped still lets go what an engine had queued before it. A proof that became due while no engine
    /// ran is queued at the next start, after such an act, and waits for a new one.
    machine: Vec<MachineWait>,
    /// The integration head and newest receipt step at which no re-measure was due ([`crate::commit::remeasure_due`]):
    /// the records are not read again until either moves.
    remeasure_quiet: Option<String>,
    /// The re-measure steps whose accepted commit was refused for good this run: none of them waits for the owner
    /// any more, so a new re-measure runs.
    remeasure_spent: BTreeSet<String>,
    /// What the tick's carrying out of an accepted re-measure has to say, for the plan's reason.
    remeasure_note: Option<String>,
}

impl Engine {
    /// The engine of the project whose main checkout is `root` and ops dir `ops`.
    pub fn new(root: PathBuf, ops: PathBuf, ctx_for: CtxFactory, agents: Box<dyn Agents>, opts: EngineOptions) -> Self {
        Self {
            root,
            ops,
            ctx_for,
            agents,
            jobs: Box::new(NoJobs),
            registry: caster::registry(),
            opts,
            pid: std::process::id(),
            started_at: None,
            word: EngineWord::Stopped,
            reason: String::new(),
            limited_until: None,
            limit_hits: 0,
            limit_stuck: false,
            paused: Vec::new(),
            stopped: BTreeMap::new(),
            confirmed: Vec::new(),
            version_read: None,
            sessions: Arc::new(Mutex::new(SessionsMemo::default())),
            awake: crate::awake::Awake::system(),
            batch: BTreeMap::new(),
            debt_quiet: None,
            machine: Vec::new(),
            remeasure_quiet: None,
            remeasure_spent: BTreeSet::new(),
            remeasure_note: None,
        }
    }

    /// The engine with `awake` as its keep-awake holder (a test's): this system's by default
    /// ([`crate::awake::Awake::system`]).
    pub fn with_awake(mut self, awake: crate::awake::Awake) -> Self {
        self.awake = awake;
        self
    }

    /// The keep-awake holder's pid while it runs.
    pub fn awake_pid(&mut self) -> Option<u32> {
        self.awake.pid()
    }

    /// The engine with `jobs` for its job steps (a launch's `[lane] setup` commands): the binary's
    /// [`crate::ProcessJobs`], a test's fake. Without it every job fails to start, and a launch with setup commands
    /// fails.
    pub fn with_jobs(mut self, jobs: Box<dyn Jobs>) -> Self {
        self.jobs = jobs;
        self
    }

    /// The reset of the usage limit that holds the agent steps, while it holds (E3).
    pub fn limited_until(&self) -> Option<DateTime<Utc>> {
        self.limited_until
    }

    /// Whether repeated usage-limit hits hold the engine with no reset (E3).
    pub fn limit_stuck(&self) -> bool {
        self.limit_stuck
    }

    /// A context of the project, its Claude sessions read at most once per [`SESSIONS_TTL`].
    fn ctx(&self) -> Result<Ctx, CasterError> {
        (self.ctx_for)(&self.root).map(|ctx| CachedSessions::wrap(ctx, &self.sessions, SESSIONS_TTL))
    }

    /// The state word and its reason now.
    pub fn state(&self) -> (EngineWord, &str) {
        (self.word, &self.reason)
    }

    /// Takes the lock, records `engine.started`, prunes the specialist contracts no step that may still run names
    /// ([`crate::contract::prune`]), and recovers the steps an earlier engine left running or cancelled (engine §8).
    /// The engine runs while the guard lives.
    pub fn open(&mut self) -> Result<store::EngineLockGuard, CasterError> {
        let ctx = self.ctx()?;
        let now = ctx.now();
        let (guard, note) = store::take_lock(&self.ops, &ctx.env, now, VERSION)?;
        self.started_at = Some(now);
        self.word = EngineWord::Running;
        self.reason.clear();
        // A usage limit an earlier engine hit still holds until its reset, and repeated hits until `engine start`
        // clears them (E3).
        let before = files::read_state(&self.ops).unwrap_or_default();
        self.limited_until = before.limited_until.filter(|u| *u > now);
        self.limit_hits = before.limit_hits;
        self.limit_stuck = before.limit_stuck;
        // The specialists an earlier engine paused stay paused, and their confirmed versions stay confirmed.
        self.paused = before.paused_specialists;
        self.confirmed = before.confirmed_contracts;
        // The jobs an earlier engine queued for the machine keep their queueing time.
        self.machine = before.machine;
        // Recovery resumes no step of a specialist that starts nothing (R-SPEC-05).
        self.stopped = self.stopped_now(&ctx);
        let mut ev = EngineStarted::default();
        ev.pid = self.pid;
        ev.version = VERSION.to_string();
        ev.note = note;
        store::record(&self.ops, Event::EngineStarted(ev))?;
        crate::contract::prune(&self.ops, &files::read_steps(&self.ops));
        // An engine commit an earlier engine left half done holds the merge lock: its record is written, or its files
        // put back (specialists §3.4).
        let recovered = crate::commit::recover(&ctx).map(|_| ());
        self.note(recovered);
        self.recover(&ctx);
        self.write_state(&ctx)?;
        Ok(guard)
    }

    /// The loop: ticks until a stop is asked, then stops (cancelling the running agent steps) and releases the
    /// lock.
    pub fn run(&mut self) -> Result<(), CasterError> {
        let guard = self.open()?;
        while !files::stop_requested(&self.ops) {
            if let Err(e) = self.tick() {
                self.reason = format!("the last tick failed: {}", e.message);
                eprintln!("caster-engine: {}", self.reason);
                if let Ok(ctx) = self.ctx() {
                    let _ = self.write_state(&ctx);
                }
            }
            if self.wait_tick() {
                break;
            }
        }
        self.shutdown("stopped by the owner")?;
        files::clear_stop(&self.ops);
        drop(guard);
        Ok(())
    }

    /// Waits for the next tick; true when a stop was asked meanwhile.
    fn wait_tick(&self) -> bool {
        let deadline = Instant::now() + self.opts.tick;
        loop {
            if files::stop_requested(&self.ops) {
                return true;
            }
            let now = Instant::now();
            if now >= deadline {
                return false;
            }
            std::thread::sleep((deadline - now).min(Duration::from_millis(100)));
        }
    }

    /// One tick; returns the steps it started.
    pub fn tick(&mut self) -> Result<Vec<String>, CasterError> {
        let ctx = self.ctx()?;
        self.version_read = None;
        self.reconcile(&ctx);
        let mut view = caster_state::tick_view(&ctx)?;
        // The engine commits the steps that ended handed over, then reads the project again (specialists §3.4).
        if self.flush(&ctx, &view) {
            view = caster_state::tick_view(&ctx)?;
        }
        // The owner's accept of a re-measure, carried out (specialists §6.5).
        if self.carry_remeasure(&ctx, &view) {
            view = caster_state::tick_view(&ctx)?;
        }
        if self.limited_until.is_some_and(|u| u <= ctx.now()) {
            self.limited_until = None;
        }
        view.limited_until = self.limited_until;
        view.limit_stuck = self.limit_stuck;
        let p = ctx.project()?.clone();
        self.tend_pauses(&ctx, &p, &mut view);
        self.raise_cards(&ctx, &view);
        // The machine queue (specialists §8): each due proof that takes a machine lease, at its pair, with when it was
        // first seen due; none of a specialist that starts nothing. The view read the queue this engine wrote last; a
        // proof seen due for the first time now waits until a later act or the night. A debt job's entries are kept
        // as they were: `plan_debt` keeps them.
        let stopped =
            |id: &str| specialist_for(&p.config, Some(id)).is_some_and(|sp| view.paused_specialists.contains_key(&sp));
        let debts: Vec<MachineWait> = self
            .machine
            .iter()
            .filter(|w| crate::proof::debt_of(&w.slice).is_some())
            .cloned()
            .collect();
        self.machine = caster_state::proof::machine_queue(&view.proof, &view.leases, stopped, &self.machine, ctx.now());
        self.machine.extend(debts);
        // The night job under way, or queued and draining (specialists §8): no agent step resumes either.
        let night = night_state(
            &view,
            &files::read_steps(&self.ops),
            self.opts.max_attempts,
            self.started_at,
        );
        let mut started = Vec::new();
        if !night.running && !night.drains {
            started.extend(self.resume_waiting(&ctx, &p, &view));
            started.extend(self.resume_limited(&ctx, &p, &view));
            started.extend(self.resume_deferred(&ctx, &p, &view));
        }
        let steps = files::read_steps(&self.ops);
        let cleanups = if view.hold.active {
            Vec::new()
        } else {
            self.cleanups(&ctx, &p, &view, &steps)
        };
        let mut plan = plan(
            &view,
            &steps,
            &p.config,
            self.agents.enabled(),
            self.opts.max_attempts,
            &cleanups,
            self.started_at,
        );
        self.plan_debt(&ctx, &p, &view, &steps, &mut plan);
        self.plan_remeasure(&ctx, &p, &view, &steps, &mut plan);
        if let Some(note) = self.remeasure_note.take() {
            plan.reason = if plan.reason.is_empty() {
                note
            } else {
                format!("{}; {note}", plan.reason)
            };
        }
        self.word = plan.state;
        self.reason = plan.reason;
        for s in plan.starts {
            started.extend(self.execute(&ctx, &p, &view, s));
        }
        // Keep-awake while the night job is queued or under way; best effort, a holder that fails noted once.
        if let Some(note) = self.awake.hold(plan.awake, self.pid) {
            eprintln!("caster-engine: {note}");
        }
        // The proof's evidence the ops dir keeps, cut to what may still be read, once a day (specialists §7.4).
        if let Some(Err(e)) = crate::evidence::gc_daily(&self.ops, p.config.proof.evidence_keep_days, ctx.now()) {
            eprintln!("caster-engine: evidence gc: {}", e.message);
        }
        self.write_state(&ctx)?;
        Ok(started)
    }

    /// Stops: every running agent step is cancelled ([`Agents::cancel`]) and stays resumable; `engine.stopped` is
    /// recorded and `state.json` says stopped. Returns the cancelled steps. A running job step goes on: its worker
    /// outlives the engine, and the next start re-attaches it ([`Engine::recover`]); a setup command cut half way
    /// could not run again.
    pub fn shutdown(&mut self, reason: &str) -> Result<Vec<String>, CasterError> {
        let now = self.ctx().map_or_else(|_| Utc::now(), |c| c.now());
        // The keep-awake request ends with the engine; the next start holds it again while a night job runs.
        self.awake.release();
        let mut cancelled = Vec::new();
        for mut rec in files::read_steps(&self.ops)
            .into_iter()
            .filter(|s| s.state == StepState::Running && s.agent.is_some())
        {
            self.agents.cancel(&mut rec);
            rec.state = StepState::Cancelled;
            rec.resumable = true;
            rec.ended_at = Some(now);
            rec.error = Some(format!("cancelled: {reason}; the next start resumes it"));
            self.end(&rec);
            cancelled.push(rec.step);
        }
        self.word = EngineWord::Stopped;
        self.reason = reason.to_string();
        // Best effort: `engine.stopped` is recorded even when `state.json` cannot be written.
        let written = self.write_state_at(now);
        self.note(written);
        let mut ev = EngineStopped::default();
        ev.pid = self.pid;
        ev.reason = reason.to_string();
        ev.cancelled = cancelled.clone();
        store::record(&self.ops, Event::EngineStopped(ev))?;
        Ok(cancelled)
    }

    /// Recovery (engine §8): a running agent step whose process is alive (pid and start time) is followed again; a
    /// dead one is resumed once, then failed; a running agent step with no agent was lost before its agent started,
    /// and starts again (not a recovery); a running job step is re-attached to its live worker, or read and, with
    /// items left, given a new worker once ([`Engine::recover_job`]); any other running mechanical step failed with
    /// the engine; a step a stop cancelled is resumed. A step of a specialist that starts nothing (R-SPEC-05) is not
    /// resumed: one a stop cancelled stays cancelled and resumable, and a dead one becomes so, its one recovery
    /// counted, until a tick finds its specialist free again ([`Engine::resume_deferred`]); one with no agent fails,
    /// as its start would.
    pub fn recover(&mut self, ctx: &Ctx) {
        self.version_read = None;
        let now = ctx.now();
        for mut rec in files::read_steps(&self.ops) {
            let resumable = rec.state == StepState::Cancelled && rec.resumable && rec.agent.is_some();
            if rec.state != StepState::Running && !resumable {
                continue;
            }
            let Some(agent) = rec.agent.clone() else {
                if rec.kind.is_agent() {
                    self.start_again(ctx, rec, now);
                    continue;
                }
                if rec.job.is_some() {
                    self.recover_job(ctx, rec, now);
                    continue;
                }
                // A slices step that stopped half way is run again by the next tick: its plan file stays (E3).
                rec.state = StepState::Failed;
                rec.ended_at = Some(now);
                rec.error = Some("the engine stopped during this mechanical step".into());
                self.end(&rec);
                continue;
            };
            let stopped = ctx
                .project()
                .ok()
                .and_then(|p| self.stopped_line(&p.config, rec.slice.as_deref()));
            if resumable {
                if stopped.is_some() {
                    continue;
                }
                rec.resumable = false;
                self.resume(ctx, rec, now);
                continue;
            }
            if self.agents.alive(&agent) {
                continue;
            }
            if rec.recoveries >= 1 || !self.agents.enabled() {
                rec.state = StepState::Failed;
                rec.ended_at = Some(now);
                rec.error = Some(if rec.recoveries >= 1 {
                    "the agent's process ended again after its one resume".into()
                } else {
                    "the agent's process ended while the engine was stopped".into()
                });
                self.end(&rec);
                continue;
            }
            rec.recoveries += 1;
            if let Some(line) = stopped {
                rec.state = StepState::Cancelled;
                rec.resumable = true;
                rec.ended_at = Some(now);
                rec.error = Some(format!(
                    "the agent's process ended while the engine was stopped; it resumes once its specialist may \
                     start again: {line}"
                ));
                self.end(&rec);
                continue;
            }
            self.resume(ctx, rec, now);
        }
        // The evidence copies of reviews that ended while no engine ran, or were half made when one stopped.
        if let Ok(p) = ctx.project() {
            crate::evidence::sweep(&self.ops, &mech::worktrees_dir(p), &files::read_steps(&self.ops));
        }
    }

    /// Starts again an agent step whose record was written but whose agent never started (the engine ended in
    /// between): same step, same attempt, no recovery counted. Without agents, or without its worktree, it fails.
    fn start_again(&mut self, ctx: &Ctx, mut rec: StepRecord, now: DateTime<Utc>) {
        let cwd = if !self.agents.enabled() {
            Err(CasterError::new(
                ErrorCode::ProviderUnavailable,
                "this caster runs no agent steps",
            ))
        } else {
            ctx.project().cloned().and_then(|p| {
                let dir = if rec.kind.in_main_checkout() {
                    Ok(p.main_root.clone())
                } else {
                    self.lane_cwd(&p, rec.slice.as_deref().unwrap_or_default())
                };
                dir.map(|d| (p, d))
            })
        };
        match cwd {
            Ok((p, dir)) => {
                let mut action = NextAction::default();
                action.kind = match rec.kind {
                    StepKind::Build => ActionKind::Launch,
                    StepKind::Brief => ActionKind::Brief,
                    StepKind::Decide => ActionKind::Decide,
                    StepKind::Fix => ActionKind::Merge,
                    _ => ActionKind::Review,
                };
                action.id = rec.slice.clone();
                action.why = rec.action.clone();
                self.launch_agent(ctx, &p, rec, &action, dir);
            }
            Err(e) => {
                rec.state = StepState::Failed;
                rec.ended_at = Some(now);
                rec.error = Some(format!(
                    "the agent never started, and cannot start again: {}",
                    e.message
                ));
                self.end(&rec);
            }
        }
    }

    /// The merged slices whose engine lane is still there (its dir under `[engine] worktrees`, or its `lane/<ID>`
    /// branch), for a cleanup: only slices the engine launched (a worktree step), and not once a cleanup is done.
    /// One whose cleanups failed `max_attempts` times in a row in this run stays listed without a check, so the plan
    /// says it is left to the owner.
    fn cleanups(&self, ctx: &Ctx, p: &ProjectHandle, view: &TickView, steps: &[StepRecord]) -> Vec<String> {
        let mut out = Vec::new();
        for id in &view.merged {
            let slice = Some(id.as_str());
            if !mech::lane_id_ok(id)
                || !steps
                    .iter()
                    .any(|s| s.kind == StepKind::Worktree && s.slice.as_deref() == slice)
            {
                continue;
            }
            let last = steps
                .iter()
                .rev()
                .find(|s| s.kind == StepKind::Cleanup && s.slice.as_deref() == slice);
            if last.is_some_and(|s| s.state == StepState::Done) {
                continue;
            }
            let t = tries(steps, StepKind::Cleanup, false, slice, CLEANUP_WHY, self.started_at);
            if t.failed_in_row >= self.opts.max_attempts.max(1) {
                out.push(id.clone());
                continue;
            }
            let dir_left = mech::checked_lane_dir(p, id).is_ok_and(|d| d.exists());
            if dir_left || mech::branch_exists(ctx, &p.main_root, id) {
                out.push(id.clone());
            }
        }
        out
    }

    /// Resumes an agent step in its session; a resume that cannot start fails the step.
    fn resume(&mut self, ctx: &Ctx, mut rec: StepRecord, now: DateTime<Utc>) {
        match self.agents.resume(ctx, &rec) {
            Ok(agent) => {
                rec.agent = Some(agent);
                rec.state = StepState::Running;
                rec.ended_at = None;
                rec.error = None;
                self.begin(&rec, true);
            }
            Err(e) => {
                rec.state = StepState::Failed;
                rec.ended_at = Some(now);
                rec.error = Some(format!("the resume failed: {}", e.message));
                self.end(&rec);
            }
        }
    }

    /// A running job step at the start (engine §8, SP11.b): a live worker (pid and start time) is followed again; a
    /// job whose directory was never made (the engine ended before its start) starts now when it is a launch's setup
    /// (none of its commands ran), and fails otherwise; else its results are read: an end is recorded, and items left
    /// with no result get a new worker once ([`Engine::restart_job`]), which runs only those and never one an earlier
    /// worker started.
    fn recover_job(&mut self, ctx: &Ctx, mut rec: StepRecord, now: DateTime<Utc>) {
        let Some(job) = rec.job.clone() else {
            return;
        };
        if job.pid.is_some() && self.jobs.alive(&job) {
            return;
        }
        if job.pid.is_none() && !Path::new(&job.dir).exists() {
            // The engine ended before the job's directory was made: none of its items ran. A launch's setup starts
            // now, its commands read again from the trusted config, since `next` proposes no launch of a slice whose
            // lane is recorded; any other job fails.
            let setup = (rec.kind == StepKind::Worktree)
                .then(|| {
                    let slice = rec.slice.clone().unwrap_or_default();
                    ctx.project()
                        .and_then(|p| mech::checked_lane_dir(p, &slice))
                        .and_then(|dir| caster_flow::lane_setup_commands(ctx, &dir))
                })
                .transpose();
            match setup {
                Ok(Some(cmds)) => {
                    let worktree = worktree_part(&rec.result).to_string();
                    self.setup_job(ctx, rec, &worktree, &cmds);
                }
                Ok(None) => self.fail(
                    ctx,
                    rec,
                    "the engine stopped before this step's job started; none of its items ran".into(),
                ),
                Err(e) => self.fail(
                    ctx,
                    rec,
                    format!(
                        "the engine stopped before this step's setup job started, and it cannot start again: {}",
                        e.message
                    ),
                ),
            }
            return;
        }
        let before = rec.clone();
        match self.jobs.poll(ctx, &mut rec) {
            JobPoll::Ended(end) => self.job_ended(&mut rec, end, now),
            JobPoll::Lost => self.restart_job(ctx, rec),
            JobPoll::Running => {
                if rec != before {
                    self.persist(&rec);
                }
            }
        }
    }

    /// A job step whose worker is gone with items left: a new worker ([`Jobs::restart`]), recorded as a resume, which
    /// runs only the items with no result; one already restarted fails instead, as an agent step resumes once, its
    /// left item killed ([`Engine::fail_job`]). A job whose worker never started gets its first without spending
    /// that restart.
    fn restart_job(&mut self, ctx: &Ctx, mut rec: StepRecord) {
        let progress = rec.job.as_ref().map_or_else(String::new, |j| {
            format!(" ({} of {} items have a result)", j.done, j.items)
        });
        // A job whose worker never started (the engine ended between recording it and starting it) lost none: its
        // first worker does not spend the one restart.
        let had_worker = rec.job.as_ref().is_some_and(|j| j.pid.is_some());
        if had_worker && rec.recoveries >= 1 {
            let why = format!("the job's worker ended again after its one restart{progress}");
            return self.fail_job(ctx, rec, why);
        }
        if had_worker {
            rec.recoveries += 1;
        }
        match self.jobs.restart(ctx, &rec) {
            Ok(job) => {
                rec.job = Some(job);
                self.begin(&rec, true);
            }
            Err(e) => {
                let why = format!("the job's worker could not start again{progress}: {}", e.message);
                self.fail_job(ctx, rec, why);
            }
        }
    }

    /// Fails a job step whose worker is gone with items left, first killing the item a dead worker may have left
    /// running ([`Jobs::cancel`]: only a pid that still started at its recorded time), so it does not go on changing
    /// the lane once the step is failed.
    fn fail_job(&mut self, ctx: &Ctx, mut rec: StepRecord, error: String) {
        self.jobs.cancel(&mut rec);
        self.fail(ctx, rec, error);
    }

    /// A job step that ended, as the engine judged its results: done when every item passed, else failed. A
    /// launch's worktree step says how its `[lane] setup` went, as `lane setup` says it.
    fn job_ended(&mut self, rec: &mut StepRecord, end: JobEnd, now: DateTime<Utc>) {
        if rec.kind == StepKind::Proof {
            return self.proof_ended(rec, end, now);
        }
        let total = rec.job.as_ref().map_or(0, |j| j.items);
        rec.state = if end.ok { StepState::Done } else { StepState::Failed };
        if rec.kind == StepKind::Worktree {
            let base = worktree_part(&rec.result).to_string();
            if end.ok {
                rec.result = clip(&setup_line(&base, total, false));
                rec.error = None;
            } else {
                rec.result = clip(&base);
                rec.error = Some(setup_error(&end, total));
            }
        } else {
            rec.result = clip(&format!("{} of {total} job items have a result", end.results.len()));
            rec.error = if end.ok { None } else { end.error };
        }
        rec.ended_at = Some(now);
        self.end(rec);
    }

    /// Polls every running agent step and job step, and records the ones that ended; a job whose worker is gone
    /// with items left gets a new worker once ([`Engine::restart_job`]); a proof job past its items' timeouts is
    /// stopped and failed ([`proof_overdue`]), which releases its machine lease.
    fn reconcile(&mut self, ctx: &Ctx) {
        for mut rec in files::read_steps(&self.ops)
            .into_iter()
            .filter(|s| s.state == StepState::Running && s.agent.is_some())
        {
            let before = rec.clone();
            let poll = self.agents.poll(ctx, &mut rec);
            // A pause reaches `state.json` before the step's end does: a crash between the two leaves the pause.
            self.on_echo(ctx, &before, &rec);
            match poll {
                AgentPoll::Ended(end) => self.ended(&mut rec, end, ctx.now()),
                AgentPoll::Waiting(wait) => self.waiting(&mut rec, wait, ctx.now()),
                AgentPoll::Limited(limit) => self.limited(ctx, &mut rec, limit),
                AgentPoll::Relaunched(agent) => {
                    rec.agent = Some(agent);
                    self.persist(&rec);
                }
                // The agents may have updated the step's tallies (run time, stalls, send-backs, cost).
                _ if rec != before => self.persist(&rec),
                _ => {}
            }
        }
        for mut rec in files::read_steps(&self.ops)
            .into_iter()
            .filter(|s| s.state == StepState::Running && s.agent.is_none() && s.job.is_some())
        {
            let before = rec.clone();
            match self.jobs.poll(ctx, &mut rec) {
                JobPoll::Ended(end) => self.job_ended(&mut rec, end, ctx.now()),
                JobPoll::Lost => self.restart_job(ctx, rec),
                // A proof job past its items' timeouts releases its machine lease (specialists §8): its worker and
                // item are killed and the step fails, so its attempts count.
                JobPoll::Running => match proof_overdue(&rec, ctx.now(), self.started_at) {
                    Some(why) => self.fail_job(ctx, rec, why),
                    // The count of items with a result may have moved.
                    None if rec != before => self.persist(&rec),
                    None => {}
                },
            }
        }
    }

    /// What a step asked for its contract's nonce answered, once its agents read it (specialists §9.2): an echo
    /// records the Claude Code version the step started on as its specialist's confirmed one (never an unknown
    /// version); a missing echo pauses its specialist. `state.json` is written at once.
    fn on_echo(&mut self, ctx: &Ctx, before: &StepRecord, rec: &StepRecord) {
        let asked = before.agent.as_ref().is_some_and(|a| a.echo == Some(EchoCheck::Asked));
        let Some(agent) = rec.agent.as_ref().filter(|_| asked) else {
            return;
        };
        let Some(id) = agent.specialist.clone().filter(|id| !id.is_empty()) else {
            return;
        };
        match agent.echo {
            Some(EchoCheck::Echoed) => {
                let Some(version) = agent.claude_version.clone().filter(|v| !v.trim().is_empty()) else {
                    return;
                };
                let mut c = ConfirmedContract::default();
                c.specialist = id.clone();
                c.claude_version = version;
                c.contract_rev = agent.contract_rev.clone().unwrap_or_default();
                c.step = rec.step.clone();
                c.at = Some(ctx.now());
                self.confirmed.retain(|x| x.specialist != id);
                self.confirmed.push(c);
            }
            Some(EchoCheck::Missing) => {
                if self.paused.iter().any(|p| p.specialist == id) {
                    return;
                }
                let mut p = PausedSpecialist::default();
                p.specialist = id;
                p.since = Some(ctx.now());
                p.step = rec.step.clone();
                p.claude_version = agent.claude_version.clone();
                p.question = self.ask_pause(ctx, &p);
                eprintln!("caster-engine: {}", pause_note(&p));
                self.paused.push(p);
            }
            _ => return,
        }
        let written = self.write_state(ctx);
        self.note(written);
    }

    /// Asks the owner, through `ask add`, about a paused specialist (specialists §9.2): the question is the card that
    /// says why and how its steps start again, and its answer, an owner act no agent may make, lifts the pause. It
    /// names the specialist by ID and never the nonce. `None` when it could not be asked.
    fn ask_pause(&self, ctx: &Ctx, p: &PausedSpecialist) -> Option<u32> {
        let id = &p.specialist;
        let on = p.claude_version.as_deref().map_or_else(
            || "a Claude Code version caster could not read".to_string(),
            |v| format!("Claude Code {v}"),
        );
        let input = json!({
            "title": pause_title(id),
            "question": format!(
                "The engine starts no step of specialist `{id}` until you answer this question. Its step {} ran on \
                 {on} and did not echo its contract nonce, so its contract (its charter's rules) may not have reached \
                 the model; that step's output was not applied. Answer anything to let its steps start again: the \
                 next one is asked for the nonce again.",
                p.step
            ),
            "context": "A Claude Code update can stop the contract appended to a step's system prompt from reaching the \
                        model (fact S4 of docs/design/specialists.md). A model that ignored the request fails the check \
                        too. Answering lifts the pause; it never marks the version as checked.",
        });
        let out = self.registry.run_json(ctx, "ask.add", input).ok()?;
        out.json.get("n")?.as_u64().and_then(|n| u32::try_from(n).ok())
    }

    /// Raises the owner card of each slice its proof blocks and has none yet (specialists §5.4): once per block, read
    /// from the ledger ([`caster_state::proof::Blocked::carded`]), so a card an ended engine did not write is raised
    /// at the next tick. A card that cannot be written is tried again at the next tick.
    fn raise_cards(&mut self, ctx: &Ctx, view: &TickView) {
        for b in view.blocked.iter().filter(|b| !b.carded) {
            let raised = caster_state::proof::raise_card(ctx, b).map(|_| ());
            self.note(raised);
        }
    }

    /// The pauses at a tick (specialists §9.2): one whose question the owner answered lifts; one whose specialist the
    /// config no longer declares goes; one whose question is not in the questions file (never asked, or removed) is
    /// asked again. The view gets each pause left with its reason line.
    fn tend_pauses(&mut self, ctx: &Ctx, p: &ProjectHandle, view: &mut TickView) {
        let mut kept = Vec::new();
        for mut pause in std::mem::take(&mut self.paused) {
            if !p.config.specialists.contains_key(&pause.specialist) {
                continue;
            }
            let title = pause_title(&pause.specialist);
            let asked = pause
                .question
                .and_then(|n| view.questions.iter().find(|q| q.n == n && q.title.trim() == title));
            match asked {
                Some(q) if !q.is_open() => continue,
                Some(_) => {}
                None => pause.question = self.ask_pause(ctx, &pause),
            }
            kept.push(pause);
        }
        self.paused = kept;
        view.paused_specialists = files::stopped_specialists(&p.config, &view.held_specialists, &self.paused);
        self.stopped = view.paused_specialists.clone();
    }

    /// The specialists that start nothing now, read fresh where no tick's view is at hand (the start's recovery):
    /// the config's retirements, the owner's holds in the ledger and this engine's pauses
    /// ([`files::stopped_specialists`]). A ledger that cannot be read stops every declared specialist, so a restart
    /// never resumes what a hold it could not read was holding; the ticks' views decide from then on.
    fn stopped_now(&self, ctx: &Ctx) -> BTreeMap<String, String> {
        let Ok(p) = ctx.project() else {
            return BTreeMap::new();
        };
        let mut f = caster_io::ledger::Filter::default();
        f.kinds = vec!["owner.act".to_string()];
        match caster_io::ledger::Ledger::open(&p.ops_dir).and_then(|l| l.read(&f)) {
            Ok(acts) => files::stopped_specialists(&p.config, &files::held_specialists(&acts), &self.paused),
            Err(e) => p
                .config
                .specialists
                .keys()
                .map(|id| {
                    let line = format!("the owner's holds could not be read ({}): `{id}` waits", e.message);
                    (id.clone(), line)
                })
                .collect(),
        }
    }

    /// The line of the specialist that starts nothing whose slice `slice` is, if it is one (R-SPEC-05).
    fn stopped_line(&self, cfg: &ProjectConfig, slice: Option<&str>) -> Option<String> {
        let id = specialist_for(cfg, slice)?;
        self.stopped
            .get(&id)
            .cloned()
            .or_else(|| self.paused.iter().find(|p| p.specialist == id).map(files::pause_line))
    }

    /// Whether a step of specialist `id` on Claude Code `version` needs no echo: that version is the one its contract
    /// was last confirmed on. An unknown version never is.
    fn confirmed_on(&self, id: &str, version: Option<&str>) -> bool {
        version.is_some_and(|v| {
            self.confirmed
                .iter()
                .any(|c| c.specialist == id && c.claude_version == v)
        })
    }

    /// A run that ended waiting on the owner: the step is `waiting_owner` on its questions, keeps its session, and
    /// has no process; `step.waiting` names the questions by number. A step that already waited
    /// [`MAX_WAIT_ROUNDS`] times fails instead.
    fn waiting(&mut self, rec: &mut StepRecord, wait: AgentWait, now: DateTime<Utc>) {
        if rec.wait_rounds >= MAX_WAIT_ROUNDS {
            let tags: Vec<String> = wait.questions.iter().map(|n| tag(*n)).collect();
            let mut end = AgentEnd::failed(format!(
                "the step ended a turn waiting on the owner ({}) for the {} time; a step waits at most {MAX_WAIT_ROUNDS} \
                 times, so it fails",
                tags.join(", "),
                ordinal(rec.wait_rounds + 1)
            ));
            end.session_id = wait.session_id;
            self.ended(rec, end, now);
            return;
        }
        rec.wait_rounds += 1;
        rec.state = StepState::WaitingOwner;
        rec.questions = wait.questions.iter().map(|n| tag(*n)).collect();
        rec.waiting_since = Some(now);
        rec.result = format!("waiting on the owner: {}", rec.questions.join(", "));
        rec.error = None;
        if let Some(a) = rec.agent.as_mut() {
            a.pid = None;
            a.pid_started = None;
            if let Some(session) = wait.session_id.filter(|x| !x.trim().is_empty()) {
                a.session_id = session;
            }
        }
        self.persist(rec);
        let mut ev = StepWaiting::default();
        ev.step = rec.step.clone();
        ev.step_kind = rec.kind;
        ev.slice = rec.slice.clone();
        ev.questions = wait.questions;
        self.note(store::record(&self.ops, Event::StepWaiting(ev)));
    }

    /// A run a usage limit cut (engine §4.4, E3): the step is `limited`, keeps its session and has no process; the
    /// engine holds every agent step until the limit's reset ([`limit_reset`]: the limit's text when a full quota
    /// window corroborates it, else, for an error result's hit, the reader's full window, else the text or
    /// [`EngineOptions::limit_wait`] capped at 6 hours, which never extends the hold past 6 hours from now:
    /// [`limit_until`]), then resumes the step ([`Engine::resume_limited`]). The cut counts neither as a stall nor as a
    /// refusal. A step cut [`LIMIT_MAX_CUTS`] times already fails at its next cut instead, the hold set all the same.
    /// Every hit but one its own text's corroborated reset backs ([`LimitBacking::Said`]) counts; the
    /// [`LIMIT_MAX_HITS`]th since the last agent step that ended done holds the engine `limited` with no reset, until
    /// the owner starts it again.
    fn limited(&mut self, ctx: &Ctx, rec: &mut StepRecord, limit: crate::agents::AgentLimit) {
        let now = ctx.now();
        let usage: Vec<caster_contracts::economy::Usage> = if ctx.caps.network && ctx.caps.read_claude_data {
            ctx.providers
                .quota("claude")
                .and_then(|q| q.read().ok())
                .into_iter()
                .collect()
        } else {
            Vec::new()
        };
        let (reset, backing) = limit_reset(limit.reset, &usage, now, self.opts.limit_wait, limit.from_error);
        let until = limit_until(self.limited_until, reset, backing, now);
        self.limited_until = Some(until);
        if backing != LimitBacking::Said {
            self.limit_hits += 1;
            if self.limit_hits >= LIMIT_MAX_HITS {
                self.limit_stuck = true;
            }
        }
        let at = if self.limit_stuck {
            "the owner starts the engine again".to_string()
        } else {
            format!("{} UTC", until.format("%Y-%m-%d %H:%M"))
        };
        if let Some(a) = rec.agent.as_mut() {
            a.pid = None;
            a.pid_started = None;
            if let Some(session) = limit.session_id.filter(|x| !x.trim().is_empty()) {
                a.session_id = session;
            }
        }
        if rec.limit_cuts >= LIMIT_MAX_CUTS {
            rec.state = StepState::Failed;
            rec.ended_at = Some(now);
            rec.error = Some(clip(&format!(
                "cut by a usage limit again ({}), after {} cuts, the most a step resumes after; the agent steps \
                 wait until {at}",
                limit.said, rec.limit_cuts
            )));
            self.end(rec);
            return;
        }
        rec.state = StepState::Limited;
        rec.limit_cuts += 1;
        rec.result = clip(&format!("cut by a usage limit ({}); it resumes after {at}", limit.said));
        rec.error = None;
        self.persist(rec);
    }

    /// Resumes the steps a usage limit cut, once its reset is past (E3): in their session, their turn continued
    /// ([`Agents::resume_cut`]), without a recovery, a stall or a refusal counted. Not during an owner hold, a budget
    /// hold or a limit, not for a specialist that starts nothing (R-SPEC-05), and only while fewer than `[engine]
    /// max_agents` agent steps run. A resume that cannot start fails the step. Returns the resumed steps.
    fn resume_limited(&mut self, ctx: &Ctx, p: &ProjectHandle, view: &TickView) -> Vec<String> {
        if view.hold.active
            || view.verdict == Verdict::Hold
            || view.limited_until.is_some()
            || view.limit_stuck
            || !self.agents.enabled()
        {
            return Vec::new();
        }
        let steps = files::read_steps(&self.ops);
        let max = usize::try_from(p.config.engine.max_agents.max(1)).unwrap_or(usize::MAX);
        let mut running = steps
            .iter()
            .filter(|s| s.kind.is_agent() && s.state == StepState::Running)
            .count();
        let mut resumed = Vec::new();
        for mut rec in steps.into_iter().filter(|s| s.state == StepState::Limited) {
            if running >= max {
                break;
            }
            if self.stopped_line(&p.config, rec.slice.as_deref()).is_some() {
                continue;
            }
            match self.agents.resume_cut(ctx, &rec) {
                Ok(agent) => {
                    rec.agent = Some(agent);
                    rec.state = StepState::Running;
                    rec.ended_at = None;
                    rec.error = None;
                    rec.result.clear();
                    self.begin(&rec, true);
                    running += 1;
                }
                Err(e) => {
                    rec.state = StepState::Failed;
                    rec.ended_at = Some(ctx.now());
                    rec.error = Some(format!("the resume after the usage limit failed: {}", e.message));
                    self.end(&rec);
                }
            }
            resumed.push(rec.step);
        }
        resumed
    }

    /// Resumes the steps a restart left cancelled and resumable because their specialist started nothing then
    /// ([`Engine::recover`], R-SPEC-05), once it may start again: in their session, as recovery resumes a step a stop
    /// cancelled. Not during an owner hold, a budget hold or a usage limit, and only while fewer than `[engine]
    /// max_agents` agent steps run. Returns the resumed steps.
    fn resume_deferred(&mut self, ctx: &Ctx, p: &ProjectHandle, view: &TickView) -> Vec<String> {
        if view.hold.active
            || view.verdict == Verdict::Hold
            || view.limited_until.is_some()
            || view.limit_stuck
            || !self.agents.enabled()
        {
            return Vec::new();
        }
        let steps = files::read_steps(&self.ops);
        let max = usize::try_from(p.config.engine.max_agents.max(1)).unwrap_or(usize::MAX);
        let mut running = steps
            .iter()
            .filter(|s| s.kind.is_agent() && s.state == StepState::Running)
            .count();
        let mut resumed = Vec::new();
        for mut rec in steps
            .into_iter()
            .filter(|s| s.state == StepState::Cancelled && s.resumable && s.agent.is_some())
        {
            if running >= max {
                break;
            }
            if self.stopped_line(&p.config, rec.slice.as_deref()).is_some() {
                continue;
            }
            rec.resumable = false;
            let step = rec.step.clone();
            self.resume(ctx, rec, ctx.now());
            running += 1;
            resumed.push(step);
        }
        resumed
    }

    /// Resumes the steps that wait on the owner (engine §7) once every question they wait on is answered, or once
    /// an `ask release` was recorded after they began to wait: in their session, with the answers in one message
    /// ([`reply_to`]). Not during an owner hold, a budget hold or a usage limit, not for a specialist that starts
    /// nothing (R-SPEC-05: it keeps waiting), and only while fewer than `[engine] max_agents` agent steps run. A
    /// resume that cannot start fails the step. Returns the resumed steps.
    fn resume_waiting(&mut self, ctx: &Ctx, p: &ProjectHandle, view: &TickView) -> Vec<String> {
        if view.hold.active
            || view.verdict == Verdict::Hold
            || view.limited_until.is_some()
            || view.limit_stuck
            || !self.agents.enabled()
        {
            return Vec::new();
        }
        let steps = files::read_steps(&self.ops);
        let max = usize::try_from(p.config.engine.max_agents.max(1)).unwrap_or(usize::MAX);
        let mut running = steps
            .iter()
            .filter(|s| s.kind.is_agent() && s.state == StepState::Running)
            .count();
        let mut resumed = Vec::new();
        for mut rec in steps.into_iter().filter(|s| s.state == StepState::WaitingOwner) {
            if running >= max {
                break;
            }
            if self.stopped_line(&p.config, rec.slice.as_deref()).is_some() {
                continue;
            }
            let released = matches!((view.released_at, rec.waiting_since), (Some(r), Some(w)) if r >= w);
            let Some(reply) = reply_to(&rec.questions, &view.questions, released) else {
                continue;
            };
            match self.agents.resume_with(ctx, &rec, &reply.message) {
                Ok(agent) => {
                    rec.agent = Some(agent);
                    rec.state = StepState::Running;
                    rec.waiting_since = None;
                    rec.ended_at = None;
                    rec.error = None;
                    rec.result.clear();
                    self.persist(&rec);
                    let mut ev = self.started_line(&rec, true);
                    ev.answers = reply.questions;
                    ev.released = reply.released;
                    self.note(store::record(&self.ops, Event::StepStarted(ev)));
                    running += 1;
                }
                Err(e) => {
                    rec.state = StepState::Failed;
                    rec.ended_at = Some(ctx.now());
                    rec.error = Some(format!("the resume with the owner's answers failed: {}", e.message));
                    self.end(&rec);
                }
            }
            resumed.push(rec.step);
        }
        resumed
    }

    fn ended(&mut self, rec: &mut StepRecord, end: AgentEnd, now: DateTime<Utc>) {
        rec.state = if end.ok { StepState::Done } else { StepState::Failed };
        rec.result = clip(&end.result);
        rec.error = end.error.filter(|e| !e.is_empty());
        if end.cost.is_some() {
            rec.cost = end.cost;
        }
        if let (Some(s), Some(a)) = (end.session_id.filter(|s| !s.is_empty()), rec.agent.as_mut()) {
            a.session_id = s;
        }
        rec.ended_at = Some(now);
        self.end(rec);
    }

    /// Runs what the plan started; returns the step IDs.
    fn execute(&mut self, ctx: &Ctx, p: &ProjectHandle, view: &TickView, s: Start) -> Vec<String> {
        let slice = s.slice.clone().unwrap_or_default();
        let mut ids = Vec::new();
        match s.kind {
            StepKind::Push => {
                let rec = self.mechanical(ctx, StepKind::Push, &s, mech::push);
                ids.push(rec.step);
            }
            StepKind::Merge => {
                let title = view.titles.get(&slice).cloned().unwrap_or_default();
                let mut conflicts = Vec::new();
                let mut rec = self.mechanical(ctx, StepKind::Merge, &s, |reg, c| {
                    mech::merge_noting(reg, c, &slice, &title, &mut conflicts)
                });
                // The paths its stage left conflicted, for the fix step that serves the merge next (E3).
                if !conflicts.is_empty() {
                    rec.conflicts = conflicts;
                    self.persist(&rec);
                }
                let merged = rec.state == StepState::Done;
                ids.push(rec.step);
                // A merge without a slice has no lane to clean up.
                if merged && !slice.is_empty() {
                    let steps = files::read_steps(&self.ops);
                    let t = tries(
                        &steps,
                        StepKind::Cleanup,
                        false,
                        Some(&slice),
                        CLEANUP_WHY,
                        self.started_at,
                    );
                    let after = Start {
                        kind: StepKind::Cleanup,
                        launch: false,
                        slice: Some(slice.clone()),
                        attempt: t.all + 1,
                        action: cleanup_action(&slice),
                        request: None,
                    };
                    let rec = self.mechanical(ctx, StepKind::Cleanup, &after, |_, c| mech::cleanup(c, &slice));
                    ids.push(rec.step);
                }
            }
            StepKind::Cleanup => {
                let rec = self.mechanical(ctx, StepKind::Cleanup, &s, |_, c| mech::cleanup(c, &slice));
                ids.push(rec.step);
            }
            StepKind::Slices => {
                let rec = self.mechanical(ctx, StepKind::Slices, &s, mech::slices);
                ids.push(rec.step);
            }
            StepKind::Build if s.launch => ids.extend(self.launch(ctx, p, &s)),
            StepKind::Proof => ids.push(self.proof_step(ctx, p, view, &s)),
            kind => {
                // A plan and a brief run in the main checkout; a build, a review, a decide or a fix without its lane
                // fails.
                let cwd = if kind.in_main_checkout() {
                    Ok(p.main_root.clone())
                } else {
                    self.lane_cwd(p, &slice)
                };
                match cwd {
                    Ok(dir) => ids.push(self.start_agent(ctx, p, &s, dir)),
                    Err(e) => {
                        let rec = self.mechanical(ctx, kind, &s, |_, _| Err(e));
                        ids.push(rec.step);
                    }
                }
            }
        }
        ids
    }

    /// A launch (engine §3.1, SP11.b): its worktree step runs `git worktree add` and `lane setup`'s records, links and
    /// copies in the tick ([`mech::worktree`]); its `[lane] setup` commands run as a job, one item per command, each
    /// as `lane setup` runs it, stopping at the first that fails. The step records its job before the worker starts,
    /// so a recovery finds the job's directory; a job that cannot start fails the step. The build starts on a later
    /// tick, once the job ended done ([`plan`]); without setup commands the step ends done here, and the build starts
    /// at once. Returns the steps it started.
    fn launch(&mut self, ctx: &Ctx, p: &ProjectHandle, s: &Start) -> Vec<String> {
        let slice = s.slice.clone().unwrap_or_default();
        let mut rec = self.record_for(ctx, StepKind::Worktree, s);
        self.begin(&rec, false);
        let lane = match mech::worktree(&self.registry, ctx, &slice) {
            Ok(lane) => lane,
            Err(e) => {
                let step = rec.step.clone();
                self.fail(ctx, rec, format!("{}: {}", e.code.as_str(), e.message));
                return vec![step];
            }
        };
        if lane.setup.is_empty() {
            rec.state = StepState::Done;
            rec.result = clip(&setup_line(&lane.line, 0, false));
            rec.ended_at = Some(ctx.now());
            self.end(&rec);
            return vec![rec.step.clone(), self.start_agent(ctx, p, s, lane.dir)];
        }
        let step = rec.step.clone();
        self.setup_job(ctx, rec, &lane.line, &lane.setup);
        vec![step]
    }

    /// Starts the job of a worktree step's `[lane] setup` commands (`worktree` is the step's own line): the step
    /// records its planned job first ([`jobs::planned`]), so a recovery finds the job's directory, then
    /// [`Jobs::start`]; a job that cannot start fails the step. With no command the step ends done.
    fn setup_job(&mut self, ctx: &Ctx, mut rec: StepRecord, worktree: &str, setup: &[caster_flow::SetupCommand]) {
        let total = u32::try_from(setup.len()).unwrap_or(u32::MAX);
        if setup.is_empty() {
            rec.state = StepState::Done;
            rec.result = clip(&setup_line(worktree, 0, false));
            rec.ended_at = Some(ctx.now());
            self.end(&rec);
            return;
        }
        let task = JobTask {
            step: rec.step.clone(),
            kind: StepKind::Worktree,
            slice: rec.slice.clone(),
            items: setup_items(setup),
            keep_going: false,
            proof: None,
        };
        rec.result = clip(&setup_line(worktree, total, true));
        match jobs::planned(&self.ops, &task) {
            Ok(job) => rec.job = Some(job),
            Err(e) => {
                let why = format!("the setup job cannot start: {}: {}", e.code.as_str(), e.message);
                return self.fail(ctx, rec, why);
            }
        }
        self.persist(&rec);
        match self.jobs.start(ctx, &task) {
            Ok(job) => {
                rec.job = Some(job);
                self.persist(&rec);
            }
            Err(e) => {
                let why = format!("the setup job did not start: {}: {}", e.code.as_str(), e.message);
                self.fail(ctx, rec, why);
            }
        }
    }

    /// A proof step (specialists §7.3, [`crate::proof`]): recorded with the pair it measures, then its subject made
    /// and its runs planned in the tick ([`crate::proof::start`]; a conflict fails it `MERGE_CONFLICT` with the
    /// paths, and the slice's next proof is a fix step), its job recorded before its worker starts, so a recovery
    /// finds the job's directory, then started; the runs go on outside the tick. Returns the step's ID.
    fn proof_step(&mut self, ctx: &Ctx, p: &ProjectHandle, view: &TickView, s: &Start) -> String {
        let slice = s.slice.clone().unwrap_or_default();
        let night = s.slice.is_none();
        let mut rec = self.record_for(ctx, StepKind::Proof, s);
        // A debt job measures the integration head itself, read with no slice (specialists §6.2), and so does the night
        // job (specialists §8).
        let remeasure = slice == caster_state::proof::REMEASURE;
        let debt = crate::proof::debt_of(&slice)
            .map(str::to_string)
            .or_else(|| remeasure.then(String::new))
            .map(|sp| (sp, caster_state::proof::head_view(ctx)));
        let pair = match (&debt, view.proof.due.get(&slice)) {
            _ if night => Some((view.proof.integration.clone(), view.proof.integration.clone())),
            (Some((_, hv)), _) => Some((hv.integration.clone(), hv.integration.clone())),
            (None, due) => due.map(|d| (d.lane_head.clone(), view.proof.integration.clone())),
        };
        if let Some((lane_head, integration)) = pair {
            let mut pair = StepProof::default();
            pair.lane_head = lane_head;
            pair.integration = integration;
            rec.proof = Some(pair);
        }
        self.begin(&rec, false);
        let step = rec.step.clone();
        let mut conflicts = Vec::new();
        let started = match &debt {
            _ if night => crate::proof::start_night(ctx, p, &view.proof, &self.ops, &step),
            // The environment's re-measure (specialists §6.5): every specialist due now, read again.
            Some((_, hv)) if remeasure => {
                let receipts = caster_state::proof::Receipts::read(&self.ops).unwrap_or_default();
                let records = crate::commit::env_records(ctx, p, hv);
                let (due, _) = crate::commit::remeasure_due(&records, &receipts);
                crate::proof::start_remeasure(ctx, p, hv, &self.ops, &step, &due)
            }
            Some((sp, hv)) => crate::proof::start_debt(ctx, p, hv, &self.ops, &step, sp),
            None => crate::proof::start(ctx, p, &view.proof, &self.ops, &step, &slice, &mut conflicts),
        };
        let started = match started {
            Ok(started) => started,
            Err(e) => {
                rec.conflicts = conflicts;
                self.fail(ctx, rec, format!("{}: {}", e.code.as_str(), e.message));
                return step;
            }
        };
        let runs = started.task.items.len().saturating_sub(1);
        rec.result = clip(&format!(
            "runs {runs} proof {} as a job on {}",
            if runs == 1 { "item" } else { "items" },
            started.proof.subject.get(..7).unwrap_or_default()
        ));
        rec.proof = Some(started.proof);
        match jobs::planned(&self.ops, &started.task) {
            Ok(job) => rec.job = Some(job),
            Err(e) => {
                let why = format!("the proof job cannot start: {}: {}", e.code.as_str(), e.message);
                self.fail(ctx, rec, why);
                return step;
            }
        }
        self.persist(&rec);
        match self.jobs.start(ctx, &started.task) {
            Ok(job) => {
                rec.job = Some(job);
                self.persist(&rec);
            }
            Err(e) => {
                let why = format!("the proof job did not start: {}: {}", e.code.as_str(), e.message);
                self.fail(ctx, rec, why);
            }
        }
        step
    }

    /// A proof step whose job ended (specialists §7.3): with a result for every run, the receipt
    /// ([`crate::proof::receipt`]) is appended as one `proof.ran` line, and the kill table of a slice that changes
    /// exam data ([`crate::proof::kill_table`], §7.6) as one `ratchet.ran` line (a job that ran only the table records
    /// no receipt); then the step's record says done with each line's digest (`StepProof::receipt`,
    /// `StepProof::kill_table`), which is what makes the lines count. A line that cannot be appended fails the step,
    /// so its attempts count; without a receipt the step fails and nothing is appended. Then the base cache learns
    /// from the step (fail-to-pass, [`crate::proof::after_proof`]).
    fn proof_ended(&mut self, rec: &mut StepRecord, end: JobEnd, now: DateTime<Utc>) {
        let total = rec.job.as_ref().map_or(0, |j| j.items) as usize;
        let spec = rec
            .job
            .as_ref()
            .and_then(|j| jobs::load_spec(Path::new(&j.dir), &j.digest).ok());
        if let Some(spec) = spec
            .as_ref()
            .filter(|s| s.proof.as_ref().is_some_and(|j| !j.measures.is_empty()))
        {
            return self.debt_ended(rec, spec, end, now, total);
        }
        let made = match &spec {
            Some(spec) if end.results.len() == total => crate::proof::records(rec, spec, &end.results),
            Some(_) => Err(end
                .error
                .clone()
                .unwrap_or_else(|| "the proof job ended without a result for every run".into())),
            None => Err("the proof job's job.json cannot be read again".into()),
        };
        let made = made.and_then(|(receipt, table)| {
            let mut lines = Vec::new();
            let mut digests = (String::new(), String::new());
            if let Some((receipt, said)) = receipt {
                digests.0 = caster_state::proof::receipt_digest(&receipt);
                store::record(&self.ops, Event::ProofRan(receipt))
                    .map_err(|e| format!("the receipt cannot be recorded: {}: {}", e.code.as_str(), e.message))?;
                lines.extend(said);
            }
            if let Some((table, said)) = table {
                digests.1 = caster_state::proof::kill_table_digest(&table);
                store::record(&self.ops, Event::RatchetRan(table))
                    .map_err(|e| format!("the kill table cannot be recorded: {}: {}", e.code.as_str(), e.message))?;
                lines.extend(said);
            }
            Ok((digests, lines))
        });
        rec.ended_at = Some(now);
        match made {
            Ok(((receipt, kill_table), lines)) => {
                let pair = rec.proof.get_or_insert_with(StepProof::default);
                pair.receipt = receipt;
                pair.kill_table = kill_table;
                rec.state = StepState::Done;
                rec.result = clip(&lines.join("\n"));
                rec.error = None;
            }
            Err(why) => {
                rec.state = StepState::Failed;
                rec.error = Some(why);
            }
        }
        // A re-measure that ended with its receipt (specialists §6.5): what it measured, for the owner's card; one
        // that cannot be accepted (its fingerprint not measured whole) fails, so its attempts count.
        let remeasured = match &spec {
            Some(spec)
                if rec.state == StepState::Done && spec.proof.as_ref().is_some_and(|j| j.remeasure.is_some()) =>
            {
                match crate::proof::remeasured(rec, spec, &end.results) {
                    Ok(m) => Some(m),
                    Err(why) => {
                        rec.state = StepState::Failed;
                        rec.error = Some(format!("the re-measure cannot be accepted: {why}"));
                        None
                    }
                }
            }
            _ => None,
        };
        self.end(rec);
        if let Some(spec) = &spec {
            crate::proof::after_proof(&self.ops, rec, spec, &end.results);
            // The owner's card, old against new.
            if let Some(m) = remeasured
                && let Ok(ctx) = self.ctx()
                && let Ok(p) = ctx.project()
            {
                let hv = caster_state::proof::head_view(&ctx);
                let records = crate::commit::env_records(&ctx, p, &hv);
                crate::commit::ask_remeasure(&self.registry, &ctx, &m, &records);
            }
        }
    }

    /// A debt job that ended (specialists §6.2, [`crate::commit`]): what it measured goes to the tick's batch as the
    /// commit of `debt.toml`, and the step ends when the batch commits it; a measurement without a result for every
    /// run, without its fingerprint or without one value fails the step, so its attempts count.
    fn debt_ended(
        &mut self,
        rec: &mut StepRecord,
        spec: &jobs::JobSpec,
        end: JobEnd,
        now: DateTime<Utc>,
        total: usize,
    ) {
        let measures = spec.proof.as_ref().map(|j| j.measures.clone()).unwrap_or_default();
        let measured = if end.results.len() == total {
            crate::proof::measured_debt(rec, spec, &end.results)
        } else {
            Err(end
                .error
                .clone()
                .unwrap_or_else(|| "the debt job ended without a result for every run".into()))
        };
        let made = measured.and_then(|(debt, lines)| {
            crate::commit::debt_commit(&measures, &debt)
                .map(|commit| (debt, lines, commit))
                .map_err(|e| crate::commit::refusal(&e))
        });
        match made {
            Ok((debt, lines, commit)) => {
                rec.result = clip(&lines.join("\n"));
                self.persist(rec);
                self.batch.insert(
                    rec.step.clone(),
                    crate::commit::Pending {
                        rec: rec.clone(),
                        commit,
                        specialist: measures,
                        debt,
                        lines,
                    },
                );
            }
            Err(why) => {
                rec.ended_at = Some(now);
                rec.state = StepState::Failed;
                rec.error = Some(why);
                self.end(rec);
            }
        }
    }

    /// Commits the tick's batch (specialists §3.4, [`crate::commit`]): each engine commit a step handed over, in step
    /// order, its step then done with its lines and the commit, or failed with the refusal (its attempts count, and
    /// a debt is measured again); a committed debt with entries raises the owner's card. A commit refused because a
    /// merge is staged or the integration worktree holds a change (`DIRTY_TREE`) waits in the batch for the next
    /// tick, its step running and saying why. While the owner's hold is active nothing is committed and the batch
    /// waits; so it does while the night job is under way (specialists §8): a commit runs the gate, the load a quiet
    /// item must not measure, as a merge's does. Returns whether a commit landed.
    fn flush(&mut self, ctx: &Ctx, view: &TickView) -> bool {
        if self.batch.is_empty() || view.hold.active {
            return false;
        }
        if files::read_steps(&self.ops).iter().any(night_under_way) {
            let waits: Vec<StepRecord> = self
                .batch
                .values()
                .map(|pending| {
                    let mut waiting = pending.rec.clone();
                    let mut lines = pending.lines.clone();
                    lines.push("waits to commit: the night job runs, and a commit runs the gate".into());
                    waiting.result = clip(&lines.join("\n"));
                    waiting
                })
                .collect();
            for waiting in waits {
                if files::read_step(&self.ops, &waiting.step).is_none_or(|r| r.result != waiting.result) {
                    self.persist(&waiting);
                }
            }
            return false;
        }
        let mut landed = false;
        for (step, pending) in std::mem::take(&mut self.batch) {
            let mut rec = pending.rec.clone();
            rec.ended_at = Some(ctx.now());
            if let Err(why) = crate::commit::still_due(ctx, &pending.specialist, &pending.debt) {
                rec.state = StepState::Failed;
                rec.error = Some(format!("the debt was not committed: {why}"));
                self.end(&rec);
                continue;
            }
            match crate::commit::land(ctx, &pending.commit) {
                Ok(sha) => {
                    landed = true;
                    let path = pending.commit.files.first().map_or("", |(p, _)| p.as_str());
                    let mut lines = vec![format!("committed {path} at {}", sha.get(..7).unwrap_or_default())];
                    lines.extend(pending.lines);
                    rec.state = StepState::Done;
                    rec.result = clip(&lines.join("\n"));
                    rec.error = None;
                    self.end(&rec);
                    crate::commit::ask_backfill(&self.registry, ctx, &pending.specialist, &sha, &pending.debt);
                }
                Err(e) if e.code == ErrorCode::DirtyTree => {
                    let mut waiting = pending.rec.clone();
                    let mut lines = pending.lines.clone();
                    lines.push(format!("waits to commit: {}", crate::commit::refusal(&e)));
                    waiting.result = clip(&lines.join(
                        "
",
                    ));
                    self.persist(&waiting);
                    self.batch.insert(step, pending);
                }
                Err(e) => {
                    rec.state = StepState::Failed;
                    rec.error = Some(format!("the engine commit was refused: {}", crate::commit::refusal(&e)));
                    self.end(&rec);
                }
            }
        }
        landed
    }

    /// The debt job a tick starts (specialists §6.2, [`crate::commit::debts_due`]): for the first specialist whose
    /// debt is due, while no proof job runs, the owner's hold is not active, no merge is staged, the integration
    /// worktree is clean and no lease its regression items take is held; it goes before any slice's proof this tick
    /// starts (the slices' regression runs need it). The night job goes before it (specialists §8): while that job is
    /// due and not left to the owner, or starts in this tick, the debt waits, so it neither takes the night job's
    /// start nor its one proof slot; by day the night job is never due, so the debt waits for no more than the
    /// night window. A debt whose runs take `@machine/display` or `@machine/quiet` waits by day as a slice's proof
    /// does (specialists §8): the engine queues it in its machine queue at the integration head it measures (slice part
    /// `debt@<specialist>`, kept across ticks and restarts in `state.json`, `next`'s machine card names it), and it
    /// starts inside the night window at the head, or once the owner's `machine` act was recorded at or after it was
    /// queued; a new head is a new job, queued afresh. After `max_attempts` failures in a row it is left to the owner.
    /// The tick that plans the debt (past the hold, a running proof job and an unchanged head with nothing due) drops
    /// the entry of a debt no longer due, left to the owner or measured at another head. Each wait is named in the
    /// plan's reason, and the state word is `waiting` when the machine wait is all there is.
    fn plan_debt(&mut self, ctx: &Ctx, p: &ProjectHandle, view: &TickView, steps: &[StepRecord], plan: &mut Plan) {
        if view.hold.active {
            return;
        }
        let proof_running = steps.iter().any(|s| {
            s.kind == StepKind::Proof
                && matches!(
                    s.state,
                    StepState::Queued | StepState::Running | StepState::WaitingOwner | StepState::Limited
                )
        });
        if proof_running {
            return;
        }
        let branch = format!("refs/heads/{}", p.config.git.integration_branch);
        let Ok(head) = mech::git_ok(ctx, &p.main_root, &["rev-parse", "--verify", &branch]) else {
            return;
        };
        if self.debt_quiet.as_deref() == Some(head.as_str()) {
            return;
        }
        // `next`'s proof view reads the exams only while a slice may need a proof: the debt needs none.
        let hv = caster_state::proof::head_view(ctx);
        let due = crate::commit::debts_due(ctx, p, &hv);
        // Each due debt not left to the owner: its step's slice part, its tries, and the leases its runs take.
        let max_attempts = self.opts.max_attempts.max(1);
        let debts: Vec<(String, String, Tries, BTreeSet<String>)> = due
            .iter()
            .map(|id| {
                let slice = crate::proof::debt_slice(id);
                let t = tries(steps, StepKind::Proof, false, Some(&slice), DEBT_WHY, self.started_at);
                let takes: BTreeSet<String> = hv
                    .exams
                    .get(id)
                    .map(|e| {
                        caster_state::proof::regression_runs(e, id)
                            .runs
                            .iter()
                            .filter_map(|r| e.items.get(&r.item).and_then(|i| i.lease))
                            .filter_map(caster_state::lease_token)
                            .map(str::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                (id.clone(), slice, t, takes)
            })
            .collect();
        // The machine queue's debt entries (specialists §8): one per due debt not left to the owner whose runs take
        // the machine, at the head it measures, keeping the time it was first queued there.
        let queued: Vec<MachineWait> = debts
            .iter()
            .filter(|(_, _, t, takes)| {
                t.failed_in_row < max_attempts && takes.iter().any(|x| caster_state::proof::machine_lease(x))
            })
            .map(|(_, slice, _, _)| {
                let same = |w: &&MachineWait| {
                    w.slice == *slice && w.lane_head == hv.integration && w.integration == hv.integration
                };
                self.machine.iter().find(same).cloned().unwrap_or_else(|| {
                    let mut w = MachineWait::default();
                    w.slice = slice.clone();
                    w.lane_head = hv.integration.clone();
                    w.integration = hv.integration.clone();
                    w.since = Some(ctx.now());
                    w
                })
            })
            .collect();
        self.machine.retain(|w| crate::proof::debt_of(&w.slice).is_none());
        self.machine.extend(queued);
        if due.is_empty() {
            self.debt_quiet = Some(head);
            return;
        }
        let mut notes: Vec<String> = Vec::new();
        let mut machine_back = false;
        // The night job first: queued (due in its window, not left to the owner) or started by this plan.
        let night = night_state(view, steps, self.opts.max_attempts, self.started_at);
        let night_starts = plan
            .starts
            .iter()
            .any(|s| s.kind == StepKind::Proof && s.slice.is_none());
        let after_night = night.queued || night.running || night_starts;
        if after_night {
            let verb = if due.len() == 1 { "waits" } else { "wait" };
            notes.push(format!("the debt of {} {verb} for the night job", few(&due)));
        }
        for (id, slice, t, takes) in debts.iter().filter(|_| !after_night) {
            if t.failed_in_row >= max_attempts {
                notes.push(left_note("the debt job", Some(slice), t));
                continue;
            }
            if let Some(why) = crate::commit::blocked(ctx, p) {
                notes.push(format!("the debt of {id} waits: {why}"));
                break;
            }
            if let Some(t) = takes
                .iter()
                .find(|t| view.leases.held.get(t.as_str()).is_some_and(|h| !h.is_empty()))
            {
                notes.push(format!("the debt of {id} waits for `{t}`, which is held"));
                continue;
            }
            // By day, runs that take the machine wait for the owner's act recorded at or after the queue time, or for
            // the night window at the head.
            let machine: BTreeSet<String> = takes
                .iter()
                .filter(|x| caster_state::proof::machine_lease(x))
                .cloned()
                .collect();
            let let_go = || {
                let since = self.machine.iter().find(|w| w.slice == *slice).and_then(|w| w.since);
                matches!((since, view.proof.machine.at), (Some(since), Some(at)) if since <= at)
            };
            if !machine.is_empty() && hv.night.opened.is_none() && !let_go() {
                notes.push(format!("the debt of {id} waits for {}", hv.machine_wait(&machine)));
                machine_back = true;
                continue;
            }
            let mut action = own_action(DEBT_WHY);
            action.id = Some(slice.clone());
            plan.starts.retain(|s| s.kind != StepKind::Proof);
            plan.starts.push(Start {
                kind: StepKind::Proof,
                launch: false,
                slice: Some(slice.clone()),
                attempt: t.all + 1,
                action,
                request: None,
            });
            // Its queue entry stays while the debt is due at this head, as a slice's does while its proof is due: a
            // retry after a failed attempt the act let go needs no new act, and `next`'s card leaves out a debt
            // whose step is under way.
            break;
        }
        if machine_back
            && plan.state == EngineWord::Running
            && plan.starts.is_empty()
            && !steps.iter().any(|s| s.state == StepState::Running)
        {
            plan.state = EngineWord::Waiting;
        }
        if !notes.is_empty() {
            let notes = notes.join("; ");
            plan.reason = if plan.reason.is_empty() {
                notes
            } else {
                format!("{}; {notes}", plan.reason)
            };
        }
    }

    /// The environment's re-measure a tick starts (specialists §6.5, [`crate::commit::remeasure_due`]): when a
    /// specialist's goldens' record holds another fingerprint than the newest receipt's and no re-measure under that
    /// fingerprint waits for the owner, while no proof job runs or starts for the night or a debt, the owner's hold is
    /// not active and no lease its items take is held; it goes before the slices' proofs this tick starts (theirs are
    /// not judged until it is accepted). After `max_attempts` failures in a row it is left to the owner. Each wait is
    /// named in the plan's reason.
    fn plan_remeasure(&mut self, ctx: &Ctx, p: &ProjectHandle, view: &TickView, steps: &[StepRecord], plan: &mut Plan) {
        if view.hold.active
            || plan
                .starts
                .iter()
                .any(|s| s.kind == StepKind::Proof && s.slice.as_deref().is_none_or(|x| x.contains('@')))
        {
            return;
        }
        let proof_running = steps.iter().any(|s| {
            s.kind == StepKind::Proof
                && matches!(
                    s.state,
                    StepState::Queued | StepState::Running | StepState::WaitingOwner | StepState::Limited
                )
        });
        if proof_running {
            return;
        }
        let Ok(receipts) = caster_state::proof::Receipts::read(&self.ops) else {
            return;
        };
        let branch = format!("refs/heads/{}", p.config.git.integration_branch);
        let Ok(head) = mech::git_ok(ctx, &p.main_root, &["rev-parse", "--verify", &branch]) else {
            return;
        };
        let key = format!("{head} {}", receipts.newest().map_or("", |r| r.step.as_str()));
        if self.remeasure_quiet.as_deref() == Some(key.as_str()) {
            return;
        }
        let hv = caster_state::proof::head_view(ctx);
        let records = crate::commit::env_records(ctx, p, &hv);
        let (due, digest) = crate::commit::remeasure_due(&records, &receipts);
        if due.is_empty() {
            self.remeasure_quiet = Some(key);
            return;
        }
        let slice = caster_state::proof::REMEASURE.to_string();
        let note = if let Some(r) = crate::commit::remeasure_waiting(&receipts, &digest, &self.remeasure_spent) {
            Some(format!(
                "the re-measure at {} waits for the owner: caster baseline accept --env {}",
                r.integration.get(..7).unwrap_or_default(),
                r.integration.get(..8).unwrap_or_default()
            ))
        } else {
            let t = tries(
                steps,
                StepKind::Proof,
                false,
                Some(&slice),
                REMEASURE_WHY,
                self.started_at,
            );
            let takes: BTreeSet<&str> = due
                .iter()
                .filter_map(|id| hv.exams.get(id))
                .flat_map(|e| e.items.values())
                .filter_map(|i| i.lease)
                .filter_map(caster_state::lease_token)
                .collect();
            if t.failed_in_row >= self.opts.max_attempts.max(1) {
                Some(left_note("the re-measure", Some(&slice), &t))
            } else if let Some(t) = takes
                .iter()
                .find(|t| view.leases.held.get(**t).is_some_and(|h| !h.is_empty()))
            {
                Some(format!("the re-measure waits for `{t}`, which is held"))
            } else {
                let mut action = own_action(REMEASURE_WHY);
                action.id = Some(slice.clone());
                plan.starts.retain(|s| s.kind != StepKind::Proof);
                plan.starts.push(Start {
                    kind: StepKind::Proof,
                    launch: false,
                    slice: Some(slice),
                    attempt: t.all + 1,
                    action,
                    request: None,
                });
                None
            }
        };
        if let Some(note) = note {
            plan.reason = if plan.reason.is_empty() {
                note
            } else {
                format!("{}; {note}", plan.reason)
            };
        }
    }

    /// Carries out the owner's accept of the environment's re-measure (specialists §6.5, [`crate::commit`]): the
    /// newest re-measure receipt that counts, an `accept` act with no slice naming its integration head recorded after
    /// it, and no `engine.committed` of kind `remeasure` for that act yet: what it captured is committed through the
    /// engine's commit path. A commit refused because a merge is staged or the integration worktree holds a change
    /// waits for the next tick; any other refusal spends that re-measure (a new one runs) and is named in the reason.
    /// Never while the owner's hold is active. Returns whether a commit landed.
    fn carry_remeasure(&mut self, ctx: &Ctx, view: &TickView) -> bool {
        if view.hold.active {
            return false;
        }
        let Ok(receipts) = caster_state::proof::Receipts::read(&self.ops) else {
            return false;
        };
        let Some(r) = receipts.of(caster_state::proof::REMEASURE).last() else {
            return false;
        };
        if self.remeasure_spent.contains(&r.step) {
            return false;
        }
        let mut f = caster_io::ledger::Filter::default();
        f.kinds = vec!["proof.ran".into(), "owner.act".into(), "engine.committed".into()];
        let Ok(lines) = caster_io::ledger::Ledger::open(&self.ops).and_then(|l| l.read(&f)) else {
            return false;
        };
        let Some(at) = lines
            .iter()
            .rposition(|l| matches!(&l.event, Event::ProofRan(x) if x.step == r.step && x == r))
        else {
            return false;
        };
        // Every accept of this re-measure's head recorded after its receipt; the newest is carried out, once any of
        // them was.
        let accepts: Vec<String> = lines[at..]
            .iter()
            .filter_map(|l| match &l.event {
                Event::OwnerAct(a)
                    if a.act == caster_contracts::ledger::ActKind::Accept
                        && a.provenance.is_some()
                        && a.id.as_deref().is_none_or(|i| i.trim().is_empty())
                        && a.sha
                            .as_deref()
                            .is_some_and(|s| s.trim().eq_ignore_ascii_case(r.integration.trim())) =>
                {
                    Some(l.ts.to_rfc3339())
                }
                _ => None,
            })
            .collect();
        let Some(act) = accepts.last().cloned() else {
            return false;
        };
        let done = lines.iter().any(|l| {
            matches!(&l.event, Event::EngineCommitted(c)
                if c.commit_kind == caster_contracts::ledger::EngineCommitKind::Remeasure && accepts.contains(&c.act))
        });
        if done {
            return false;
        }
        let step = r.step.clone();
        let rec = files::read_steps(&self.ops).into_iter().find(|s| s.step == step);
        let made = rec
            .as_ref()
            .and_then(|rec| rec.job.as_ref().map(|j| (rec, j)))
            .ok_or_else(|| "its step or job is not on record".to_string())
            .and_then(|(rec, j)| {
                let (spec, results) = jobs::finished(Path::new(&j.dir), &j.digest)?;
                crate::proof::remeasured(rec, &spec, &results)
            })
            .and_then(|m| crate::commit::remeasure_commit(ctx, &m, &act));
        let (commit, lines) = match made {
            Ok(made) => made,
            Err(why) => {
                self.remeasure_spent.insert(step);
                self.remeasure_note = Some(format!(
                    "the accepted re-measure was not committed: {why}; a new re-measure runs"
                ));
                return false;
            }
        };
        match crate::commit::land(ctx, &commit) {
            Ok(sha) => {
                if let Some(mut rec) = rec {
                    let mut said = vec![format!(
                        "accepted and committed at {}",
                        sha.get(..7).unwrap_or_default()
                    )];
                    said.extend(lines);
                    said.push(rec.result.clone());
                    rec.result = clip(&said.join("\n"));
                    self.persist(&rec);
                }
                true
            }
            Err(e) if e.code == ErrorCode::DirtyTree => {
                self.remeasure_note = Some(format!(
                    "the accepted re-measure waits to commit: {}",
                    crate::commit::refusal(&e)
                ));
                false
            }
            Err(e) => {
                self.remeasure_spent.insert(step);
                self.remeasure_note = Some(format!(
                    "the accepted re-measure was not committed: {}; a new re-measure runs",
                    crate::commit::refusal(&e)
                ));
                false
            }
        }
    }

    /// Ends a step failed with `error`.
    fn fail(&mut self, ctx: &Ctx, mut rec: StepRecord, error: String) {
        rec.state = StepState::Failed;
        rec.error = Some(error);
        rec.ended_at = Some(ctx.now());
        self.end(&rec);
    }

    /// The lane's worktree for a build, a review, a decide or a fix: the engine's own, else the one `lanes.json`
    /// records for the slice; `NOT_FOUND` when there is neither.
    fn lane_cwd(&self, p: &ProjectHandle, id: &str) -> Result<PathBuf, CasterError> {
        if let Ok(own) = mech::checked_lane_dir(p, id)
            && own.is_dir()
        {
            return Ok(own);
        }
        let recorded = caster_io::opsfs::read_json::<LaneList>(&p.ops_dir.join("lanes.json"))
            .and_then(|l| {
                l.lanes
                    .into_iter()
                    .rev()
                    .find(|l| !id.is_empty() && l.id.as_deref() == Some(id))
                    .and_then(|l| l.worktree)
            })
            .map(PathBuf::from)
            .filter(|d| d.is_dir());
        recorded.ok_or_else(|| CasterError::new(ErrorCode::NotFound, format!("no worktree for lane {id}")))
    }

    /// A new step record, running from now.
    fn record_for(&self, ctx: &Ctx, kind: StepKind, s: &Start) -> StepRecord {
        let now = ctx.now();
        let mut rec = StepRecord::default();
        rec.step = store::next_step_id(&self.ops, now, kind, s.slice.as_deref());
        rec.kind = kind;
        rec.slice = s.slice.clone();
        rec.attempt = s.attempt.max(1);
        rec.state = StepState::Running;
        rec.started_at = Some(now);
        rec.action = s.action.why.clone();
        rec.request = s.request.clone().filter(|_| kind == StepKind::Plan);
        rec
    }

    /// Runs a mechanical step to its end, recording it before and after.
    fn mechanical(
        &mut self,
        ctx: &Ctx,
        kind: StepKind,
        s: &Start,
        body: impl FnOnce(&Registry, &Ctx) -> Result<String, CasterError>,
    ) -> StepRecord {
        let mut rec = self.record_for(ctx, kind, s);
        self.begin(&rec, false);
        match body(&self.registry, ctx) {
            Ok(line) => {
                rec.state = StepState::Done;
                rec.result = clip(&line);
            }
            Err(e) => {
                rec.state = StepState::Failed;
                rec.error = Some(format!("{}: {}", e.code.as_str(), e.message));
            }
        }
        rec.ended_at = Some(ctx.now());
        self.end(&rec);
        rec
    }

    /// Starts an agent step: its record is written first, running with no agent, so an engine that ends before
    /// the agent is known leaves a step that recovery starts again ([`Engine::recover`]); then [`Agents::start`].
    fn start_agent(&mut self, ctx: &Ctx, p: &ProjectHandle, s: &Start, cwd: PathBuf) -> String {
        let rec = self.record_for(ctx, s.kind, s);
        self.persist(&rec);
        self.launch_agent(ctx, p, rec, &s.action, cwd)
    }

    /// The Claude Code version the agents read ([`Agents::claude_version`]), read once a tick.
    fn claude_version(&mut self, ctx: &Ctx) -> Option<String> {
        if self.version_read.is_none() {
            self.version_read = Some(self.agents.claude_version(ctx));
        }
        self.version_read.clone().flatten()
    }

    /// Hands a written agent step to [`Agents::start`] and records it running with its agent; a start that fails
    /// fails the step. A step whose kind has no role, or whose role has no `[roles]` entry, never reaches the
    /// agents: it fails the same way, with no agent. The step's specialist comes from the trusted config by its
    /// slice, and its model with it ([`role_model`]); the recorded agent names that specialist, whatever the agents
    /// returned.
    ///
    /// A step of a specialist that starts nothing (retired, held by the owner or paused: R-SPEC-05) never starts:
    /// it fails `HOLD_ACTIVE` with that specialist's line. Whether a specialist's step takes its block is decided once
    /// here ([`crate::contract::takes_block`]: not a control, nor the Head running as in 0.2, specialists §4), and the
    /// task says so (`plain`); a decision that cannot be read fails the start. The contract nonce (specialists §9.2):
    /// a specialist's step that gets the block starts with the Claude Code version the agents read
    /// ([`Agents::claude_version`]), and is asked to echo its contract's nonce unless that version is the one its
    /// specialist's contract was confirmed on: a version change, or an unknown version, asks. The recorded agent's
    /// `claude_version` and `echo` are the engine's, whatever the agents returned.
    fn launch_agent(
        &mut self,
        ctx: &Ctx,
        p: &ProjectHandle,
        mut rec: StepRecord,
        action: &NextAction,
        cwd: PathBuf,
    ) -> String {
        let kind = rec.kind;
        let specialist = specialist_for(&p.config, rec.slice.as_deref());
        let (role, model) = match step_role(&p.config, kind, specialist.as_deref()) {
            Ok((role, rm)) => (role, rm.model),
            Err(e) => return self.start_failed(ctx, rec, &e),
        };
        let id = rec.slice.clone().unwrap_or_default();
        if let Some(line) = self.stopped_line(&p.config, rec.slice.as_deref()) {
            let e = CasterError::new(ErrorCode::HoldActive, line);
            return self.start_failed(ctx, rec, &e);
        }
        // Whether the step takes its specialist's block, decided once: the contract the agents write and the echo
        // asked below both follow it (a control, and the Head running as in 0.2, take none).
        let block = match crate::contract::takes_block(ctx, specialist.as_deref(), &id) {
            Ok(block) => block,
            Err(e) => return self.agent_failed(ctx, rec, role, model, &cwd, specialist, &e),
        };
        // A review of a slice with a receipt reads its evidence from a copy staged now and checked once more before
        // its record (specialists §7.4); a copy that cannot be made, or is not what the manifests list, fails the
        // step before its agent starts.
        let evidence = if kind == StepKind::Review {
            match crate::evidence::stage(ctx, p, &self.ops, &rec.step, &id, &cwd) {
                Ok(dir) => dir,
                Err(e) => {
                    self.begin(&rec, false);
                    rec.state = StepState::Failed;
                    rec.ended_at = Some(ctx.now());
                    rec.error = Some(format!(
                        "the evidence copy for the review was refused, so the reviewer did not start: {}: {}",
                        e.code.as_str(),
                        e.message
                    ));
                    self.end(&rec);
                    return rec.step;
                }
            }
        } else {
            None
        };
        let claude_version = if block { self.claude_version(ctx) } else { None };
        let ask_echo = block
            && !specialist
                .as_deref()
                .is_some_and(|s| self.confirmed_on(s, claude_version.as_deref()));
        // A fix step after a conflict learns the merge's error, and keeps the paths its stage left conflicted, which
        // its fix may change (E3). One after a refusal its lane can fix gets the refusal as a FIX item; it widens
        // nothing its fix may change unreviewed.
        let mut finding = None;
        let note = if kind == StepKind::Fix {
            let steps = files::read_steps(&self.ops);
            match last_conflict(&steps, &id, self.started_at) {
                Some(merge) if merge.kind == StepKind::Merge && lane_fix(merge.error.as_deref()).is_some() => {
                    finding = merge.error.clone();
                    format!(
                        "The engine's last merge of {id} was refused for what this lane can fix: the refusal is the \
                         first FIX item below. The merge checks it again and refuses until it no longer holds."
                    )
                }
                Some(merge) => {
                    rec.conflicts = merge.conflicts.clone();
                    let what = if merge.kind == StepKind::Proof {
                        "proof (on the merge of the lane into the integration head)"
                    } else {
                        "merge"
                    };
                    format!(
                        "The engine's last {what} of {id} failed: {}",
                        merge.error.as_deref().unwrap_or_default()
                    )
                }
                None => String::new(),
            }
        } else {
            String::new()
        };
        let task = AgentTask {
            step: rec.step.clone(),
            kind,
            slice: rec.slice.clone(),
            role,
            model: model.clone(),
            cwd: cwd.clone(),
            stream: files::stream_path(&self.ops, &rec.step),
            attempt: rec.attempt,
            action: action.clone(),
            note,
            finding,
            specialist: specialist.clone(),
            request: if kind == StepKind::Plan {
                rec.request.clone()
            } else {
                None
            },
            claude_version: claude_version.clone(),
            ask_echo,
            plain: specialist.is_some() && !block,
            evidence,
        };
        match self.agents.start(ctx, &task) {
            Ok(mut agent) => {
                agent.specialist = specialist;
                agent.claude_version = claude_version;
                agent.echo = ask_echo.then_some(EchoCheck::Asked);
                rec.agent = Some(agent);
                self.begin(&rec, false);
            }
            Err(e) => return self.agent_failed(ctx, rec, role, model, &cwd, specialist, &e),
        }
        rec.step
    }

    /// Records an agent step whose agent did not start, with the agent it would have run as (its role, model,
    /// worktree and specialist), then fails it with the reason ([`Self::start_failed`]).
    #[allow(clippy::too_many_arguments)]
    fn agent_failed(
        &mut self,
        ctx: &Ctx,
        mut rec: StepRecord,
        role: Role,
        model: String,
        cwd: &Path,
        specialist: Option<String>,
        e: &CasterError,
    ) -> String {
        let mut agent = StepAgent::default();
        agent.role = role;
        agent.model = model;
        agent.cwd = cwd.to_string_lossy().replace('\\', "/");
        agent.specialist = specialist;
        rec.agent = Some(agent);
        self.start_failed(ctx, rec, e)
    }

    /// Records an agent step whose agent did not start: started, then failed with the reason.
    fn start_failed(&mut self, ctx: &Ctx, mut rec: StepRecord, e: &CasterError) -> String {
        self.begin(&rec, false);
        rec.state = StepState::Failed;
        rec.ended_at = Some(ctx.now());
        rec.error = Some(format!("the agent did not start: {}", e.message));
        self.end(&rec);
        rec.step
    }

    /// Writes a starting (or resumed) step and its `step.started` line.
    fn begin(&mut self, rec: &StepRecord, resumed: bool) {
        self.persist(rec);
        let ev = self.started_line(rec, resumed);
        self.note(store::record(&self.ops, Event::StepStarted(ev)));
    }

    /// The `step.started` line of a step.
    fn started_line(&self, rec: &StepRecord, resumed: bool) -> StepStarted {
        let mut ev = StepStarted::default();
        ev.step = rec.step.clone();
        ev.step_kind = rec.kind;
        ev.slice = rec.slice.clone();
        ev.attempt = rec.attempt;
        ev.role = rec.agent.as_ref().map(|a| a.role);
        ev.resumed = resumed;
        ev
    }

    /// Writes an ended step and its `step.ended` line.
    fn end(&mut self, rec: &StepRecord) {
        // An agent step that ended done shows the quota works: the usage-limit hits counted toward the stuck hold
        // start again from zero (a stuck hold itself stays until `engine start`).
        if rec.kind.is_agent() && rec.state == StepState::Done && self.limit_hits > 0 {
            self.limit_hits = 0;
        }
        self.persist(rec);
        // A review that ended for good takes its evidence copy with it (specialists §7.4); one a stop cancelled to
        // resume keeps it.
        if rec.kind == StepKind::Review && !crate::evidence::live(rec) {
            crate::evidence::remove(&self.ops, &rec.step);
        }
        let mut ev = StepEnded::default();
        ev.step = rec.step.clone();
        ev.step_kind = rec.kind;
        ev.slice = rec.slice.clone();
        ev.state = rec.state;
        ev.error = rec.error.clone();
        ev.cost = rec.cost.clone();
        self.note(store::record(&self.ops, Event::StepEnded(ev)));
    }

    fn persist(&mut self, rec: &StepRecord) {
        self.note(store::write_step(&self.ops, rec));
    }

    /// A write that failed: said in the log and in the state's reason; the loop goes on.
    fn note(&mut self, r: Result<(), CasterError>) {
        if let Err(e) = r {
            self.reason = format!("a write failed: {}", e.message);
            eprintln!("caster-engine: {}", self.reason);
        }
    }

    fn write_state(&self, ctx: &Ctx) -> Result<(), CasterError> {
        self.write_state_at(ctx.now())
    }

    fn write_state_at(&self, now: DateTime<Utc>) -> Result<(), CasterError> {
        let mut s = EngineState::default();
        s.state = self.word;
        s.reason = self.reason.clone();
        s.pid = self.pid;
        s.started_at = self.started_at;
        s.running = files::read_steps(&self.ops)
            .into_iter()
            .filter(|r| r.state == StepState::Running)
            .map(|r| r.step)
            .collect();
        s.last_tick = Some(now);
        s.limited_until = self.limited_until.filter(|u| *u > now);
        s.limit_hits = self.limit_hits;
        s.limit_stuck = self.limit_stuck;
        s.paused_specialists = self.paused.clone();
        s.confirmed_contracts = self.confirmed.clone();
        s.machine = self.machine.clone();
        store::write_state(&self.ops, &s)
    }
}

/// Why a running proof job is past its items' timeouts, or `None`: one [`crate::proof::ITEM_TIMEOUT`] for each job
/// item and one more, from its start or from `since` (this engine run's start), whichever is later. The worker kills
/// each item at its timeout, so a job past it has a worker that no longer moves, and it would hold its machine lease
/// and the proof trees for good. Counting from the engine run's start too gives a job the engine finds running after
/// a stop (or a sleep) its whole time again rather than killing it at once.
pub(crate) fn proof_overdue(rec: &StepRecord, now: DateTime<Utc>, since: Option<DateTime<Utc>>) -> Option<String> {
    let job = rec.job.as_ref().filter(|_| rec.kind == StepKind::Proof)?;
    let per_item = chrono::Duration::from_std(crate::proof::ITEM_TIMEOUT).ok()?;
    let limit = per_item.checked_mul(i32::try_from(job.items.saturating_add(1)).ok()?)?;
    let from = rec.started_at?.max(since.unwrap_or(DateTime::<Utc>::MIN_UTC));
    let deadline = from.checked_add_signed(limit)?;
    (now > deadline).then(|| {
        format!(
            "the proof job ran past its items' timeouts ({} min for {} items): its worker was stopped and its \
             machine lease released",
            limit.num_minutes(),
            job.items
        )
    })
}

/// The longest name a setup item gets: its command on one line, cut.
const SETUP_NAME_MAX: usize = 180;

/// The job items of a launch's `[lane] setup` commands, one per command, each as `lane setup` runs it: its shell,
/// `-c` and the command, in the worktree, over the engine's environment (the worker's), with the gate's timeout.
/// An item is named by its command on one line (cut at [`SETUP_NAME_MAX`] characters, and numbered when another
/// command has the same name).
fn setup_items(cmds: &[caster_flow::SetupCommand]) -> Vec<JobItem> {
    let mut names: BTreeSet<String> = BTreeSet::new();
    cmds.iter()
        .enumerate()
        .map(|(i, c)| {
            let flat = c.command.split_whitespace().collect::<Vec<_>>().join(" ");
            let mut name: String = flat.chars().take(SETUP_NAME_MAX).collect();
            if flat.chars().count() > SETUP_NAME_MAX {
                name.push_str("...");
            }
            if name.is_empty() {
                name = "(an empty command)".into();
            }
            if names.contains(&name) {
                name = format!("{name} #{}", i + 1);
            }
            names.insert(name.clone());
            let timeout = c.timeout.as_secs().clamp(1, jobs::MAX_TIMEOUT_SECS);
            let mut item = JobItem::new(
                name,
                c.program.clone(),
                c.cwd.to_string_lossy().replace('\\', "/"),
                timeout,
            );
            item.argv = c.argv.clone();
            item.env = JobEnv::Overlay {
                set: c.set.iter().cloned().collect(),
                remove: c.remove.clone(),
            };
            item
        })
        .collect()
}

/// The marker that ends a worktree step's own line in its result, before what `lane setup` did.
const SETUP_MARK: &str = "; lane setup ";

/// A worktree step's result: the worktree's line, then `lane setup ran 2 steps`, or `runs 2 steps as a job` while its
/// job runs.
fn setup_line(worktree: &str, n: u32, running: bool) -> String {
    let steps = if n == 1 { "step" } else { "steps" };
    if running {
        format!("{worktree}{SETUP_MARK}runs {n} {steps} as a job")
    } else {
        format!("{worktree}{SETUP_MARK}ran {n} {steps}")
    }
}

/// The worktree's own line of a worktree step's result ([`setup_line`]).
fn worktree_part(result: &str) -> &str {
    result.split(SETUP_MARK).next().unwrap_or_default()
}

/// The error of a launch's setup job that failed, as `lane setup` words it: the first failed command, how it ended,
/// and its output's last lines; else what the job's files said.
fn setup_error(end: &JobEnd, total: u32) -> String {
    let code = ErrorCode::GateFailed.as_str();
    match end.results.iter().find(|r| !r.ok()) {
        Some(f) => {
            let mut msg = format!(
                "{code}: lane setup step {} of {total} failed ({}): {}",
                f.n,
                f.status_word(),
                f.name
            );
            let tail = caster_io::gitx::scrub_urls(f.tail.trim_end());
            if !tail.trim().is_empty() {
                msg.push('\n');
                msg.push_str(&tail);
            }
            msg
        }
        None => format!(
            "{code}: lane setup: {}",
            end.error.as_deref().unwrap_or("its job failed")
        ),
    }
}

/// The title of the owner question about a paused specialist (specialists §9.2).
fn pause_title(id: &str) -> String {
    format!("Specialist `{id}` is paused: its contract nonce was not echoed")
}

/// The reason line of a paused specialist: why, and how the owner lifts it ([`files::pause_line`]).
fn pause_note(p: &PausedSpecialist) -> String {
    files::pause_line(p)
}

/// The error of an engine that is asked to run in another project than its `--project`.
pub fn wrong_project(want: &str, found: &str) -> CasterError {
    CasterError::new(
        ErrorCode::Usage,
        format!("caster-engine run --project {want}: the project here is {found}"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scripted::{Script, ScriptedAgents};
    use caster_op::ConfigSource;

    /// Design §9.2: every role with a `[roles]` entry gets its own entry; a role without one is an error, never the
    /// lane's entry.
    #[test]
    fn unknown_role_model_is_an_error() {
        let mut cfg = ProjectConfig::default();
        // Each entry gets a model named after its role, so a fallback to another role's entry shows.
        let roles = &mut cfg.roles;
        for (rm, name) in [
            (&mut roles.orchestrator, "orchestrator"),
            (&mut roles.lane, "lane"),
            (&mut roles.fixer, "fixer"),
            (&mut roles.reviewer, "reviewer"),
            (&mut roles.brief_writer, "brief_writer"),
            (&mut roles.merger, "merger"),
            (&mut roles.scribe, "scribe"),
            (&mut roles.digest, "digest"),
            (&mut roles.planner, "planner"),
            (&mut roles.decider, "decider"),
        ] {
            rm.model = format!("model-of-{name}");
        }
        let without = [Role::Owner, Role::Subagent, Role::Interactive];
        for &role in Role::ALL {
            match role_model(&cfg, role, None) {
                Ok(rm) => {
                    assert!(!without.contains(&role), "{role:?} has no [roles] entry");
                    assert_eq!(rm.model, format!("model-of-{}", role.as_str()), "{role:?}");
                }
                Err(e) => {
                    assert!(without.contains(&role), "{role:?} has a [roles] entry: {}", e.message);
                    assert_eq!(e.code, ErrorCode::Usage);
                    assert!(e.message.contains(role.as_str()), "{}", e.message);
                }
            }
        }
    }

    /// A config with two specialists, `head` on the `CORE` tracks and `alpha` on the `DOC` tracks; `alpha` names
    /// the models of `models` (role, model).
    fn team(models: &[(&str, &str)]) -> ProjectConfig {
        let mut cfg = ProjectConfig::default();
        for (id, track) in [("head", "CORE"), ("alpha", "DOC")] {
            let mut s = caster_contracts::config::SpecialistSection::default();
            s.slices = vec![format!("{track}*")];
            s.charter = format!("{track}0");
            cfg.specialists.insert(id.into(), s);
        }
        let alpha = cfg.specialists.get_mut("alpha").unwrap();
        for (role, model) in models {
            alpha.models.insert((*role).into(), (*model).into());
        }
        cfg
    }

    /// Specialists §3.5: a specialist's `models.<role>` is the model of its steps of that role; a role it names no
    /// model for (or an empty one), a step of no specialist and a specialist the config does not declare run on
    /// `[roles]`'s. The rest of the entry (turns, timeout) stays the role's, and a role with no `[roles]` entry is an
    /// error whatever a specialist names for it.
    #[test]
    fn specialist_model_override_beats_role_model() {
        let cfg = team(&[
            ("lane", "alpha-lane-model"),
            ("fixer", "  "),
            ("owner", "alpha-owner-model"),
        ]);
        let roles = &cfg.roles;
        let lane = role_model(&cfg, Role::Lane, Some("alpha")).unwrap();
        assert_eq!(lane.model, "alpha-lane-model");
        assert_eq!(
            (lane.max_turns, lane.timeout_min),
            (roles.lane.max_turns, roles.lane.timeout_min)
        );
        assert_eq!(role_model(&cfg, Role::Reviewer, Some("alpha")).unwrap(), roles.reviewer);
        assert_eq!(role_model(&cfg, Role::Fixer, Some("alpha")).unwrap(), roles.fixer);
        assert_eq!(role_model(&cfg, Role::Lane, Some("head")).unwrap(), roles.lane);
        assert_eq!(role_model(&cfg, Role::Lane, None).unwrap(), roles.lane);
        assert_eq!(role_model(&cfg, Role::Lane, Some("nobody")).unwrap(), roles.lane);
        assert_eq!(
            role_model(&cfg, Role::Owner, Some("alpha")).unwrap_err().code,
            ErrorCode::Usage
        );
        let (role, rm) = step_role(&cfg, StepKind::Build, Some("alpha")).unwrap();
        assert_eq!((role, rm.model.as_str()), (Role::Lane, "alpha-lane-model"));
        // The plan's check reads the slice's specialist: the override reaches it, an unclaimed slice's does not.
        assert_eq!(specialist_for(&cfg, Some("DOC1-S2")).as_deref(), Some("alpha"));
        assert_eq!(specialist_for(&cfg, Some("G1-S1")), None);
        assert_eq!(specialist_for(&cfg, None), None);
    }

    /// A kind with no role (every mechanical kind) has no `[roles]` entry and is never runnable as an agent step;
    /// every agent kind is.
    #[test]
    fn role_less_kind_is_not_runnable() {
        let cfg = ProjectConfig::default();
        let view = TickView::default();
        for kind in [
            StepKind::Push,
            StepKind::Merge,
            StepKind::Worktree,
            StepKind::Cleanup,
            StepKind::Slices,
        ] {
            let e = step_role(&cfg, kind, None).unwrap_err();
            assert_eq!(e.code, ErrorCode::Usage, "{kind:?}");
            assert!(!may_run(&view, &cfg, true, kind, None, 1), "{kind:?}");
        }
        for kind in [
            StepKind::Brief,
            StepKind::Build,
            StepKind::Review,
            StepKind::Plan,
            StepKind::Decide,
            StepKind::Fix,
        ] {
            assert_eq!(step_role(&cfg, kind, None).unwrap().0, kind.role().unwrap(), "{kind:?}");
            assert!(may_run(&view, &cfg, true, kind, None, 1), "{kind:?}");
        }
    }

    /// Design §9.2: a step whose kind has no role never reaches [`Agents::start`]; it fails through the start
    /// failure route, with no agent recorded.
    #[test]
    fn step_without_role_is_not_launched() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("repo");
        let ops = tmp.path().join("ops");
        std::fs::create_dir_all(&root).unwrap();
        let agents = ScriptedAgents::new(Script::default());
        let calls = agents.calls();
        let ctx_for: CtxFactory = Box::new(|dir: &Path| Ok(caster_op::fakes::ctx(dir)));
        let mut engine = Engine::new(
            root.clone(),
            ops.clone(),
            ctx_for,
            Box::new(agents),
            EngineOptions::default(),
        );
        let ctx = caster_op::fakes::ctx(&root);
        let p = ProjectHandle::new(
            ProjectConfig::default(),
            ConfigSource::Defaults,
            root.clone(),
            root.clone(),
            ops.clone(),
        );
        let mut rec = StepRecord::default();
        rec.step = "20260101-0001-push-G1-S1".into();
        rec.kind = StepKind::Push;
        rec.slice = Some("G1-S1".into());
        rec.state = StepState::Running;
        engine.persist(&rec);
        let step = engine.launch_agent(&ctx, &p, rec, &NextAction::default(), root.clone());
        assert!(
            calls.lock().unwrap().is_empty(),
            "the agents were called: {:?}",
            calls.lock().unwrap()
        );
        let steps = files::read_steps(&ops);
        let rec = steps.iter().find(|s| s.step == step).expect("the step is recorded");
        assert_eq!(rec.state, StepState::Failed);
        assert!(rec.agent.is_none(), "{:?}", rec.agent);
        assert!(rec.ended_at.is_some());
        let error = rec.error.as_deref().unwrap_or_default();
        assert!(
            error.starts_with("the agent did not start:") && error.contains("has no role"),
            "{error}"
        );
    }

    /// Specialists §8: a proof job past one item timeout per job item and one more, from its start or the engine run's
    /// start, whichever is later, is overdue; a job of another kind, or a step with no start, never is.
    #[test]
    fn proof_job_past_its_items_timeouts_is_overdue() {
        let start = caster_op::fakes::epoch();
        let mut rec = StepRecord::default();
        rec.kind = StepKind::Proof;
        rec.started_at = Some(start);
        let mut job = caster_contracts::engine::StepJob::default();
        job.items = 2;
        rec.job = Some(job);
        let at = |min: i64| start + chrono::Duration::minutes(min);
        assert_eq!(
            proof_overdue(&rec, at(90), None),
            None,
            "three item timeouts for two items"
        );
        let why = proof_overdue(&rec, at(91), None).expect("overdue");
        assert!(
            why.contains("90 min for 2 items") && why.contains("lease released"),
            "{why}"
        );
        // An engine run that started later counts from its start: a job found running after a stop gets its time.
        assert_eq!(proof_overdue(&rec, at(150), Some(at(60))), None);
        assert!(proof_overdue(&rec, at(151), Some(at(60))).is_some());
        assert!(
            proof_overdue(&rec, at(91), Some(at(-60))).is_some(),
            "an earlier run start changes nothing"
        );
        let mut setup = rec.clone();
        setup.kind = StepKind::Worktree;
        assert_eq!(proof_overdue(&setup, at(10_000), None), None);
        rec.started_at = None;
        assert_eq!(proof_overdue(&rec, at(10_000), None), None);
    }

    /// An action of `next` for the lease cases.
    fn act(kind: ActionKind, id: &str) -> NextAction {
        let mut a = NextAction::default();
        a.kind = kind;
        a.id = Some(id.to_string());
        a.why = format!("{kind:?} {id}");
        a
    }

    /// Specialists §8: a fix step waits only for another slice's proof job on its lease (a building lane does not
    /// hold it back, nor a fix started in the same tick); a proof waits for any holder; and a step started in this
    /// tick takes its lease at once, for the proofs and launches after it.
    #[test]
    fn plan_waits_a_fix_only_for_a_proof_job_lease() {
        use caster_state::{HolderKind, LeaseHolder, MACHINE_DISPLAY};
        let mut cfg = ProjectConfig::default();
        cfg.engine.max_agents = 4;
        let display: BTreeSet<String> = [MACHINE_DISPLAY.to_string()].into();
        let view_with = |holder: Option<LeaseHolder>, actions: Vec<NextAction>| {
            let mut v = TickView::default();
            v.actions = actions;
            v.to_fix = vec!["F1".into(), "F2".into()];
            for id in ["F1", "F2", "L"] {
                v.leases.touches.insert(id.into(), display.clone());
            }
            v.leases.proofs.insert("X".into(), display.clone());
            if let Some(h) = holder {
                v.leases.held.insert(MACHINE_DISPLAY.into(), vec![h]);
            }
            v
        };
        let ranked = || {
            vec![
                act(ActionKind::Merge, "F1"),
                act(ActionKind::Merge, "F2"),
                act(ActionKind::Proof, "X"),
                act(ActionKind::Launch, "L"),
            ]
        };
        let started = |p: &Plan| -> Vec<(StepKind, String)> {
            p.starts
                .iter()
                .map(|s| (s.kind, s.slice.clone().unwrap_or_default()))
                .collect()
        };

        // Another slice's lane holds the display: both fixes start, the proof waits for the lane, the launch for the
        // first fix.
        let p = plan(
            &view_with(Some(LeaseHolder::new("Y", HolderKind::Lane)), ranked()),
            &[],
            &cfg,
            true,
            2,
            &[],
            None,
        );
        assert_eq!(
            started(&p),
            [(StepKind::Fix, "F1".into()), (StepKind::Fix, "F2".into())]
        );
        assert!(
            p.reason
                .contains("the proof of X waits for `@machine/display`, which Y's lane holds"),
            "{}",
            p.reason
        );
        assert!(
            p.reason
                .contains("the launch of L waits for `@machine/display`, which the fix step of F1 starting now takes"),
            "{}",
            p.reason
        );

        // Another slice's proof job holds it: no fix starts.
        let p = plan(
            &view_with(Some(LeaseHolder::new("Z", HolderKind::Proof)), ranked()),
            &[],
            &cfg,
            true,
            2,
            &[],
            None,
        );
        assert!(!started(&p).iter().any(|(k, _)| *k == StepKind::Fix), "{p:#?}");
        assert!(
            p.reason
                .contains("the fix step of F1 waits for `@machine/display`, which the proof job of Z holds"),
            "{}",
            p.reason
        );

        // Nothing holds it: the proof starts first and takes it, and the fix after it waits.
        let p = plan(
            &view_with(None, vec![act(ActionKind::Proof, "X"), act(ActionKind::Merge, "F1")]),
            &[],
            &cfg,
            true,
            2,
            &[],
            None,
        );
        assert_eq!(started(&p), [(StepKind::Proof, "X".into())]);
        assert!(
            p.reason.contains(
                "the fix step of F1 waits for `@machine/display`, which the proof job of X starting now takes"
            ),
            "{}",
            p.reason
        );
    }

    /// A rejected slice's owner card starts no step: with nothing else to do the engine is `waiting`, and its reason
    /// names the slice.
    #[test]
    fn plan_leaves_a_rejected_slice_to_the_owner() {
        let mut cfg = ProjectConfig::default();
        cfg.engine.max_agents = 2;
        let mut v = TickView::default();
        v.rejected = vec!["G1-S1".into()];
        v.actions = vec![act(ActionKind::AskOwner, "G1-S1")];
        let p = plan(&v, &[], &cfg, true, 2, &[], None);
        assert!(p.starts.is_empty(), "{p:#?}");
        assert_eq!(p.state, EngineWord::Waiting);
        assert_eq!(
            p.reason,
            "G1-S1 waits for the owner: rejected, `Accepted: no` in the latest lane report (`caster next` shows the card)"
        );
        // Other work goes on, and the engine is running while it does.
        v.actions.push(act(ActionKind::Review, "G1-S2"));
        let p = plan(&v, &[], &cfg, true, 2, &[], None);
        let started: Vec<(StepKind, Option<String>)> = p.starts.iter().map(|s| (s.kind, s.slice.clone())).collect();
        assert_eq!(started, [(StepKind::Review, Some("G1-S2".to_string()))]);
        assert_eq!(p.state, EngineWord::Running);
        assert!(p.reason.starts_with("G1-S1 waits for the owner"), "{}", p.reason);
    }
}
