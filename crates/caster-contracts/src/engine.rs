//! The engine's files and outputs (docs/design/engine.md §2, §3): `@ops/engine/engine.lock`, `state.json`,
//! `steps/<step>.json`, and the outputs of `engine start`, `engine stop` and `engine status`.

use crate::ledger::Role;
use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The version of the engine's files (`v`).
pub const ENGINE_FILES_VERSION: u32 = 1;

/// `@ops/engine/engine.lock`: the running engine, taken with the create-new and live-pid rule of the run lock.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct EngineLock {
    pub pid: u32,
    pub started_at: Option<DateTime<Utc>>,
    /// The machine that took the lock; a lock of another host is never taken over.
    pub host: String,
    /// The caster version of the engine.
    pub version: String,
}

/// The engine's state word (engine §9).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum EngineWord {
    #[default]
    Stopped,
    Running,
    /// An owner hold or a budget hold: no new step starts.
    Held,
    /// Every step left waits on the owner's answers (E2).
    Waiting,
    /// A usage limit: no agent step starts until the reset (E3).
    Limited,
}

impl EngineWord {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stopped => "stopped",
            Self::Running => "running",
            Self::Held => "held",
            Self::Waiting => "waiting",
            Self::Limited => "limited",
        }
    }
}

/// `@ops/engine/state.json`: the state word, its reason, the running steps and the last tick.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct EngineState {
    pub v: u32,
    pub state: EngineWord,
    /// Why the engine is in this state, in one line; empty when nothing needs saying.
    pub reason: String,
    pub pid: u32,
    pub started_at: Option<DateTime<Utc>>,
    /// The steps running now, by step ID.
    pub running: Vec<String>,
    pub last_tick: Option<DateTime<Utc>>,
    /// While the state is `limited`: the reset of the usage limit, before which no agent step starts (E3).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limited_until: Option<DateTime<Utc>>,
    /// The usage-limit hits since the last agent step that ended done that the reset their own text names, with a
    /// full quota window to corroborate it, did not back (E3). `engine start`
    /// clears the count.
    #[serde(skip_serializing_if = "is_zero")]
    pub limit_hits: u32,
    /// Repeated usage-limit hits hold the engine `limited` with no reset (E3): only `engine start`
    /// clears it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub limit_stuck: bool,
    /// The specialists whose steps the engine starts no more of, each until the owner answers its question
    /// (specialists §9.2). Omitted when none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub paused_specialists: Vec<PausedSpecialist>,
    /// Per specialist, the Claude Code version its contract was last confirmed on (specialists §9.2). Omitted when
    /// none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub confirmed_contracts: Vec<ConfirmedContract>,
    /// The proof jobs the engine queued for the machine (specialists §8): each due proof whose items take
    /// `@machine/display` or `@machine/quiet`, with when the engine first saw it due. By day it runs only once a
    /// `machine` act recorded at or after that time lets it. Kept across restarts; omitted when none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub machine: Vec<MachineWait>,
}

/// What a step does (engine §3).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum StepKind {
    /// Mechanical: the `push` op.
    #[default]
    Push,
    /// Mechanical: a clean merge, `merge stage` then `merge finish`.
    Merge,
    /// Mechanical: a lane's worktree on `lane/<ID>` and `lane setup`.
    Worktree,
    /// Mechanical: after `merged`, the lane's worktree, branch and scratch dir removed.
    Cleanup,
    /// An agent step: the brief-writer writes the brief.
    Brief,
    /// An agent step: the lane builds the slice in its worktree.
    Build,
    /// An agent step: the reviewer reviews the lane.
    Review,
    /// An agent step: the planner returns the first milestone's slices when the plan has none (E3).
    Plan,
    /// An agent step: the decider returns one decision per open finding (E3).
    Decide,
    /// An agent step: the fixer merges the integration branch into the lane, applies the FIX items and passes the
    /// gate, in the lane's worktree (E3).
    Fix,
    /// Mechanical: the slices a plan step returned, added to the plan with `slice new --commit`, one by one (E3).
    Slices,
    /// A job, not an agent: the exam items a slice's selection gives, run on its would-be merge commit by a worker
    /// process outside the tick, which ends with the step's receipt, `proof.ran` (docs/design/specialists.md §7.3).
    /// It has no role.
    Proof,
}

impl StepKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Push => "push",
            Self::Merge => "merge",
            Self::Worktree => "worktree",
            Self::Cleanup => "cleanup",
            Self::Brief => "brief",
            Self::Build => "build",
            Self::Review => "review",
            Self::Plan => "plan",
            Self::Decide => "decide",
            Self::Fix => "fix",
            Self::Slices => "slices",
            Self::Proof => "proof",
        }
    }

    /// Whether a model runs the step (`claude -p`, engine §3.2).
    pub fn is_agent(self) -> bool {
        matches!(
            self,
            Self::Brief | Self::Build | Self::Review | Self::Plan | Self::Decide | Self::Fix
        )
    }

    /// The role of an agent step.
    pub fn role(self) -> Option<Role> {
        match self {
            Self::Brief => Some(Role::BriefWriter),
            Self::Build => Some(Role::Lane),
            Self::Review => Some(Role::Reviewer),
            Self::Plan => Some(Role::Planner),
            Self::Decide => Some(Role::Decider),
            Self::Fix => Some(Role::Fixer),
            _ => None,
        }
    }

    /// Whether an agent step of this kind runs in the main checkout (a brief, a plan); a build, a review, a decide
    /// and a fix need the lane's worktree.
    pub fn in_main_checkout(self) -> bool {
        matches!(self, Self::Brief | Self::Plan)
    }
}

/// Where a step is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum StepState {
    #[default]
    Queued,
    Running,
    /// It asked the owner and cannot go on with the default (E2).
    WaitingOwner,
    Done,
    Failed,
    /// Stopped by `engine stop`; an agent step with a session stays resumable.
    Cancelled,
    /// A usage limit cut its run: it keeps its session and resumes after the reset (E3).
    Limited,
}

impl StepState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::WaitingOwner => "waiting_owner",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
            Self::Limited => "limited",
        }
    }

    /// Whether the step has ended for good.
    pub fn is_final(self) -> bool {
        matches!(self, Self::Done | Self::Failed)
    }
}

/// The agent of an agent step.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct StepAgent {
    pub role: Role,
    pub model: String,
    pub session_id: String,
    /// The agent's process, while it runs.
    pub pid: Option<u32>,
    /// When that process started, in Unix seconds: with the pid, it tells the same process from a reused pid.
    pub pid_started: Option<u64>,
    pub cwd: String,
    /// A review step's: the review packet's commit at the step's start, which its review must name (engine §3.3).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub review_sha: Option<String>,
    /// The ID of the specialist whose slice the step serves, resolved by the engine from the trusted config when
    /// the step starts (specialists §3.5, §9.2); absent for a step of no specialist.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub specialist: Option<String>,
    /// The revision of the specialist contract the step started with, the first 8 hex characters of the SHA-256 of
    /// its text, which name its file `@ops/engine/contracts/<kind>-<specialist>-<rev>.md` (specialists §3.5, §9.2).
    /// Absent for a step of no specialist and for a control, which get the plain `<kind>.md`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contract_rev: Option<String>,
    /// The Claude Code version the engine read (`claude --version`) when a specialist's step started, which its
    /// contract's nonce is derived from (specialists §9.2). Absent for a step of no specialist, a control, and when
    /// the version could not be read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claude_version: Option<String>,
    /// The contract nonce check of a specialist's step (specialists §9.2): absent when the engine did not ask for
    /// the echo.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub echo: Option<EchoCheck>,
}

/// What a proof step measures (specialists §7.3): full SHAs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct StepProof {
    /// The lane head measured.
    pub lane_head: String,
    /// The integration head the items were read at.
    pub integration: String,
    /// The would-be merge commit the items ran on, once made.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub subject: String,
    /// The SHA-256 of the receipt the step recorded, its JSON as the ledger holds it: a `proof.ran` line naming the
    /// step counts only with this digest, so a line appended under the step's name with other content does not.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub receipt: String,
    /// The SHA-256 of the kill table the step recorded (`ratchet.ran`, specialists §7.6), its JSON as the ledger holds
    /// it: a `ratchet.ran` line naming the step counts only with this digest.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub kill_table: String,
}

/// The worker of a job step (specialists §7.3, engine §3.4): the `caster-engine job` process the engine started
/// outside its tick, which runs the job's items in turn and writes one result file per item.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct StepJob {
    /// The worker's process, while it runs.
    pub pid: Option<u32>,
    /// When that process started, in Unix seconds: with the pid, it tells the same process from a reused pid.
    pub pid_started: Option<u64>,
    /// The job's directory, `@ops/engine/jobs/<step>`, with forward slashes: the only one the engine reads the
    /// step's results from.
    pub dir: String,
    /// The SHA-256 of the job's `job.json` as the engine wrote it: a worker runs no other, and the engine reads no
    /// result against another.
    pub digest: String,
    /// The job's items.
    pub items: u32,
    /// The items with a result so far.
    pub done: u32,
}

/// The contract nonce check of a specialist's step (specialists §9.2). The engine asks a specialist's first step
/// after the Claude Code version changed (or whenever the version is unknown) to make its contract's nonce the
/// first line of its final message; that line shows the contract reached the model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum EchoCheck {
    /// Asked at the step's start; its first final message has not been read yet.
    Asked,
    /// Its first final message showed the nonce, which no tool of the step had shown it.
    Echoed,
    /// It did not: the step failed without its output applied, and its specialist is paused.
    Missing,
}

/// A specialist whose steps the engine starts no more of (specialists §9.2, the nonce; SP18 adds the owner's and
/// the config's pauses): one of its steps did not echo its contract nonce. The owner's answer to the engine's
/// question lifts it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct PausedSpecialist {
    /// Its ID, the key of `[specialists.<id>]`.
    pub specialist: String,
    pub since: Option<DateTime<Utc>>,
    /// The step whose echo was missing.
    pub step: String,
    /// The Claude Code version that step ran on; absent when it was not known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub claude_version: Option<String>,
    /// The owner question (`Q<n>`) whose answer lifts the pause; absent while it could not be asked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub question: Option<u32>,
}

/// The Claude Code version on which a specialist's contract was last confirmed: a step of it echoed the nonce of
/// its contract (specialists §9.2). Its steps on that version are not asked again.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ConfirmedContract {
    /// Its ID, the key of `[specialists.<id>]`.
    pub specialist: String,
    pub claude_version: String,
    /// The rev of the contract whose nonce was echoed (`@ops/engine/contracts/<kind>-<id>-<rev>.md`). The nonce
    /// itself is in no record: that file holds it, and the engine takes it out of the step's output and stream.
    /// Empty when the step recorded none.
    pub contract_rev: String,
    /// The step that echoed it.
    pub step: String,
    pub at: Option<DateTime<Utc>>,
}

/// A proof job the engine queued for the machine (specialists §8): one slice's due proof, at the pair it measures,
/// whose items take a machine lease. A new lane head or integration head is a new job, queued afresh.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct MachineWait {
    /// The slice whose proof waits.
    pub slice: String,
    /// The lane head it measures, a full SHA.
    pub lane_head: String,
    /// The integration head it measures, a full SHA.
    pub integration: String,
    /// When the engine first saw it due: a `machine` act recorded at or after it lets it run by day.
    pub since: Option<DateTime<Utc>>,
}

/// What an agent step cost, from its final result message.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct StepCost {
    /// Claude Code's estimate (`total_cost_usd`), not a bill.
    pub usd_estimate: f64,
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
}

/// `@ops/engine/steps/<step>.json`: one unit of the engine's work (engine §3).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct StepRecord {
    pub v: u32,
    /// `<date>-<seq>-<kind>[-<slice>]`, also the file name.
    pub step: String,
    pub kind: StepKind,
    pub slice: Option<String>,
    /// For a plan step in intake mode, the owner request (`R<n>`) it takes in (specialists §5.1); absent for the plan
    /// of a milestone and for every other kind.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request: Option<String>,
    /// 1 for the first step of this kind for this slice and action, 2 for its retry.
    pub attempt: u32,
    pub state: StepState,
    pub started_at: Option<DateTime<Utc>>,
    pub ended_at: Option<DateTime<Utc>>,
    /// The `next` action the step serves (its `why`): a failed step is retried only for the same action.
    pub action: String,
    /// Absent for a mechanical step.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<StepAgent>,
    /// A job step's worker (specialists §7.3, engine §3.4): absent for every step that runs no job.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub job: Option<StepJob>,
    /// A proof step's pair (specialists §7.3): what it measures. A receipt counts only with its step's done record
    /// of the same slice and lane head.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub proof: Option<StepProof>,
    /// The owner questions (`Q<n>`) a waiting step waits on: the ones its final message named, all of them asked by
    /// this step (engine §7).
    pub questions: Vec<String>,
    /// When the step began to wait on the owner; an `ask release` recorded after it resumes the step.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waiting_since: Option<DateTime<Utc>>,
    /// What the step did, in 10 lines or fewer.
    pub result: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost: Option<StepCost>,
    pub error: Option<String>,
    /// Resumes after the agent's process was found gone (engine §8): one at most, then the step fails.
    pub recoveries: u32,
    /// A stop cancelled the step while its agent ran: the next start resumes it.
    pub resumable: bool,
    /// How long the step's agent runs have run, in milliseconds. The role's timeout counts this run time only,
    /// never the time while no engine ran (engine §4.3).
    #[serde(skip_serializing_if = "is_zero_u64")]
    pub ran_ms: u64,
    /// The stalls the step resumed: the first is resumed once, a second fails the step (engine §4.4).
    #[serde(skip_serializing_if = "is_zero")]
    pub stalls: u32,
    /// The outputs an op refused that the step sent back to its session: one per step (engine §3.3).
    #[serde(skip_serializing_if = "is_zero")]
    pub refused: u32,
    /// The lint rounds of a brief step's findings sent back to its session: one per step (engine §3.3).
    #[serde(skip_serializing_if = "is_zero")]
    pub lint_rounds: u32,
    /// The times the step ended a turn waiting on the owner (engine §7): three at most, a fourth fails the step.
    #[serde(skip_serializing_if = "is_zero")]
    pub wait_rounds: u32,
    /// The runs a usage limit cut (E3). A cut counts neither as a stall nor as a refusal: the step resumes after
    /// the reset.
    #[serde(skip_serializing_if = "is_zero")]
    pub limit_cuts: u32,
    /// For a merge step whose stage conflicted, the paths the stage left conflicted; for the fix step that serves
    /// it, the same paths, which its fix may change (E3).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub conflicts: Vec<String>,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

fn is_zero_u64(n: &u64) -> bool {
    *n == 0
}

/// One running step in the StatusCard's engine summary.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct EngineStepItem {
    pub step: String,
    pub kind: StepKind,
    pub slice: Option<String>,
    pub role: Option<Role>,
    pub age_min: u32,
}

/// The engine in the StatusCard (`caster status`): its state and its running steps.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct EngineSummary {
    pub state: EngineWord,
    pub reason: String,
    /// Whether an engine holds the lock now.
    pub live: bool,
    pub running: Vec<EngineStepItem>,
}

/// `engine status` (`caster.engine.status/1`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct EngineStatus {
    pub project: String,
    /// `stopped` whenever no live engine holds the lock.
    pub state: EngineWord,
    pub reason: String,
    /// Whether an engine holds the lock now.
    pub live: bool,
    /// `state.json` says the engine runs but no live engine holds the lock: it ended without a stop (a crash or
    /// a reboot), and starting it again resumes its steps (engine §8).
    pub interrupted: bool,
    pub pid: Option<u32>,
    pub started_at: Option<DateTime<Utc>>,
    pub last_tick: Option<DateTime<Utc>>,
    /// While the state is `limited`: the reset of the usage limit, before which no agent step starts (E3).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limited_until: Option<DateTime<Utc>>,
    /// The steps waiting on the owner's answers (engine §7), oldest first, each with its questions.
    pub waiting: Vec<WaitingStep>,
    /// The steps, newest first.
    pub steps: Vec<StepRecord>,
    /// Steps not listed (older than the newest `--limit`).
    pub more: u32,
    /// The project's specialists as the app names them: the display name and area of each, by ID, so a step's
    /// `agent.specialist` and a question's group (an ID) can be shown by name (specialists §9.5). Empty without
    /// `[specialists]`.
    pub specialists: Vec<SpecialistLabel>,
}

/// A specialist's ID with the name and the area it is shown by, in `engine status` (specialists §9.5).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct SpecialistLabel {
    /// Its ID, the key of `[specialists.<id>]`.
    pub id: String,
    /// Its display name.
    pub name: String,
    /// What it covers, in one sentence (its frente).
    pub scope: String,
}

/// A step that waits on the owner, in `engine status`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct WaitingStep {
    pub step: String,
    pub kind: StepKind,
    pub slice: Option<String>,
    /// The questions it waits on (`Q<n>`).
    pub questions: Vec<String>,
    pub since: Option<DateTime<Utc>>,
}

/// `engine start` (`caster.engine.start/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct EngineStartOutput {
    pub project: String,
    /// The engine's pid; 0 under `--plan`.
    pub pid: u32,
    pub started_at: Option<DateTime<Utc>>,
    /// The engine's log file.
    pub log: String,
}

/// `engine stop` (`caster.engine.stop/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct EngineStopOutput {
    pub project: String,
    /// An engine held the lock when the stop was asked.
    pub was_running: bool,
    /// The engine released its lock within the wait. When false, the request stands: the engine stops after the
    /// step it is running.
    pub stopped: bool,
    pub pid: Option<u32>,
}

/// One slice of a plan step's output (E3): what `slice new <id> --title <title> [--depends ...]` adds.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct PlanEntry {
    pub id: String,
    pub title: String,
    /// Slices listed before it in the same plan, or already planned.
    pub depends: Vec<String>,
    /// Paths or globs the slice may touch; empty: none named.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub touches: Vec<String>,
    /// The slice's review lenses; empty: the project's.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub lenses: Vec<String>,
    /// The specialist class the slice works in; empty: none.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub class: String,
    /// The owner request (`R<n>`) it answers; empty: none.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub request: String,
    /// The exam items its proof runs in report mode, whose candidate goldens wait for the owner's accept; empty:
    /// none.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rebaseline: Vec<String>,
    /// The routing record: the rule and why.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub route: Option<crate::flow::SliceRoute>,
}

impl PlanEntry {
    pub fn new(id: impl Into<String>, title: impl Into<String>, depends: Vec<String>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            depends,
            ..Self::default()
        }
    }
}

/// `@ops/engine/plan.json` (E3): the slices a plan step returned, validated, in dependency order. The engine writes
/// it before it adds the first slice to the plan and removes it once every slice is in: a plan added in part is
/// resumed where it stopped, by the next tick's `slices` step.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct EnginePlan {
    pub v: u32,
    /// The plan step that returned it.
    pub step: String,
    /// The milestone, in the planner's words.
    pub milestone: String,
    pub slices: Vec<PlanEntry>,
}
