//! Derived state: stages, flags, slices, the StatusCard, `next`, owner state and recovery
//! (architecture §3.3, §6.4, §13).

use crate::config::{LaneKind, SpecialistSection};
use crate::economy::{Usage, Verdict};
use crate::flow::{GateRecord, PlannedSlice};
use crate::ledger::OwnerAct;
use crate::owner::Question;
use crate::proof::{EvidenceFile, Fingerprint, ItemResult, ProofVariation, ReceiptLabel};
use crate::report::LaneReport;
use crate::review::Review;
use crate::session::SessionInfo;
use chrono::{DateTime, Utc};
use clap::ValueEnum;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// A slice's stage. The highest stage with evidence wins.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema, ValueEnum,
)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Stage {
    #[default]
    Planned,
    Briefed,
    Building,
    Built,
    Reviewed,
    Merged,
    Pushed,
    SignedOff,
}

impl Stage {
    pub const ALL: &'static [Stage] = &[
        Self::Planned,
        Self::Briefed,
        Self::Building,
        Self::Built,
        Self::Reviewed,
        Self::Merged,
        Self::Pushed,
        Self::SignedOff,
    ];
}

/// A flag shown next to the stage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema, ValueEnum)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Flag {
    /// A hold is active and the slice has not started.
    Held,
    /// Report `accepted: no`.
    Rejected,
    /// Rejected, with a diagnosis slice planned.
    Diagnose,
    /// Building, with a transcript idle longer than `lane.stall_min`.
    Stalled,
    /// Ledger `cut` with no report since.
    Cut,
    /// The review has findings without a decision.
    Undecided,
    /// The lane HEAD moved after the review's sha.
    // `stale_review` in JSON, `stale-review` on the command line; each accepts the other spelling.
    #[serde(alias = "stale-review")]
    #[value(alias = "stale_review")]
    StaleReview,
    /// A lane commit without a gate record.
    #[serde(alias = "gate-missing")]
    #[value(alias = "gate_missing")]
    GateMissing,
    /// Not merged, and its proof failed at two lane heads since its last passing receipt (two proof-and-fix rounds,
    /// docs/design/specialists.md §5.4): no review, decision, merge or fix of it is ranked, only its proof (a new
    /// lane head is measured, and a passing receipt lifts the flag) and an owner action.
    Blocked,
}

/// One row of `slice list`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct SliceRow {
    pub id: String,
    pub title: String,
    pub track: String,
    pub stage: Stage,
    pub flags: Vec<Flag>,
    /// `claude`, or the executor a 0.1 record names.
    pub executor: String,
    /// The lane branch, while one exists.
    pub lane: Option<String>,
    pub updated: Option<DateTime<Utc>>,
}

/// `slice list` (`caster.slice.list/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct SliceList {
    pub rows: Vec<SliceRow>,
    pub next_cursor: Option<String>,
}

/// One piece of evidence behind a stage.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct EvidenceItem {
    pub stage: Stage,
    /// Where it was found: `plan`, `brief`, `trailer`, `subject`, `ledger`, `review`, `run`, `remote`.
    pub source: String,
    pub detail: String,
    /// Whether this evidence holds.
    pub matched: bool,
}

/// `slice show` (`caster.slice.show/1`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct SliceDetail {
    pub row: SliceRow,
    pub planned: Option<PlannedSlice>,
    pub brief_path: Option<String>,
    pub brief_commit: Option<String>,
    pub lane_head: Option<String>,
    pub merge_sha: Option<String>,
    pub report: Option<LaneReport>,
    pub review: Option<Review>,
    pub gate: Option<GateRecord>,
    pub evidence: Vec<EvidenceItem>,
}

/// `slice explain` (`caster.slice.explain/1`): the evidence chain behind the stage.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct StageExplain {
    pub id: String,
    pub stage: Stage,
    pub flags: Vec<Flag>,
    pub chain: Vec<EvidenceItem>,
}

/// `slice new` (`caster.slice.new/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct SliceNewOutput {
    pub slice: PlannedSlice,
    pub plan_path: String,
    /// With `--commit`: the plan commit's subject (also under `--plan`) and SHA.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub subject: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub sha: String,
}

/// The integration branch (StatusCard `integration`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct Integration {
    pub branch: String,
    pub head: String,
    pub ahead: u32,
    pub behind: u32,
    pub dirty: u32,
}

/// The hold (StatusCard `hold`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct HoldState {
    pub active: bool,
    pub since: Option<DateTime<Utc>>,
    pub reason: Option<String>,
}

/// A specialist the owner holds (docs/design/specialists.md §9.4, R-SPEC-05): `caster hold <name>`, or `hold <Name>`
/// typed in the owner's session, until `caster go <name>`. It starts nothing meanwhile; the other specialists, the
/// Head and the hold on all work are untouched, and neither lifts the other.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct HeldSpecialist {
    /// Its ID, the key of `[specialists.<id>]`.
    pub specialist: String,
    pub since: Option<DateTime<Utc>>,
    /// The newest reason a hold of it gave, while it is held.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// What runs a piece of work.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum RunKind {
    #[default]
    Agent,
    Workflow,
}

/// One running item (StatusCard `running`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct RunningItem {
    pub id: String,
    pub kind: RunKind,
    pub agent_id: Option<String>,
    pub age_min: u32,
    /// For example `working` or `waiting`.
    pub state: String,
    pub stalled: bool,
}

/// What is ready for each step (StatusCard `ready`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ReadySets {
    pub brief: Vec<String>,
    pub launch: Vec<String>,
    pub review: Vec<String>,
    pub decide: Vec<String>,
    pub merge: Vec<String>,
    /// Commits owed to the remote.
    pub push: u32,
}

/// What the owner is needed for (StatusCard `owner`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct OwnerSummary {
    pub open_questions: u32,
    pub gates_waiting: Vec<String>,
    pub needs_owner: bool,
    /// Slices whose merge was refused for protected paths and that wait for the owner's `allow-protected`
    /// (`owner state`'s `protected`). Omitted when empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub protected_waiting: Vec<String>,
    /// The owner's requests that no cancel withdrew and no intake outcome of the engine's closed (specialists
    /// §5.1), those still inside `[owner] request_grace_s` included: the engine takes them in. Omitted when none.
    #[serde(skip_serializing_if = "is_zero")]
    pub open_requests: u32,
    /// The request, `R<n>`, whose quote waits for the owner's go (specialists §5.1): its slices wait in
    /// `@ops/engine/plan.json` until `caster go --request` lets them on or `caster cancel` drops them, and no other
    /// request is taken in meanwhile. `owner state` lists it with its quote. Omitted when none.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub quote_waiting: String,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

/// The budget in brief (StatusCard `budget`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct BudgetSummary {
    pub window_used_pct: Option<u32>,
    pub pace: String,
    pub verdict: Verdict,
    pub resets_in_min: Option<u32>,
}

/// The kind of a `next` action (architecture §6.4).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ActionKind {
    Push,
    Merge,
    Decide,
    Review,
    Resume,
    Relaunch,
    CheckStalled,
    Launch,
    Brief,
    // A built slice's proof step is due: no receipt for its lane head and the integration head, and its selection
    // is not empty (docs/design/specialists.md §7.3). Only the engine runs it, as a job; no op starts it.
    // A plain comment, as no other variant has a doc and the schema keeps a plain string enum.
    Proof,
    #[default]
    AskOwner,
}

/// A ready-to-execute payload: the orchestrator copies `prompt` into the Agent tool, or `args` into `tool`,
/// or runs `cmd`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ActionDo {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub args: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cmd: Option<String>,
}

/// One ranked action of `next`, `recover` or the StatusCard.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct NextAction {
    pub rank: u32,
    pub kind: ActionKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub why: String,
    #[serde(rename = "do")]
    pub do_: ActionDo,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub est_window_pct: Option<f64>,
}

/// `next` (`caster.next/1`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[schemars(deny_unknown_fields)]
#[non_exhaustive]
pub struct NextOutput {
    pub verdict: Verdict,
    pub actions: Vec<NextAction>,
    /// The slices that wait on a dependency that has not merged, in plan order: shown, never acted on (`next`
    /// proposes no brief or launch for them). Omitted when empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub waiting: Vec<WaitingSlice>,
}

/// A planned or briefed slice that waits on dependencies that have not merged.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct WaitingSlice {
    pub id: String,
    /// `planned` or `briefed`.
    pub stage: Stage,
    /// The dependencies (`depends` of the plan) that have not merged.
    pub on: Vec<String>,
}

/// `status --card` (`caster.status.card/1`): 1.5k tokens or fewer.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[schemars(deny_unknown_fields)]
#[non_exhaustive]
pub struct StatusCard {
    pub project: String,
    pub at: DateTime<Utc>,
    pub integration: Integration,
    pub hold: HoldState,
    pub running: Vec<RunningItem>,
    pub ready: ReadySets,
    pub owner: OwnerSummary,
    pub budget: BudgetSummary,
    pub next: Vec<NextAction>,
    pub warnings: Vec<String>,
    /// The engine and its running steps, when the project has run one (docs/design/engine.md §2). Omitted
    /// otherwise.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub engine: Option<crate::engine::EngineSummary>,
}

/// A recorded lane (`lanes.json`): an Agent or Workflow lane, or a pending launch keyed by ID.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct LaneInfo {
    pub id: Option<String>,
    pub kind: LaneKind,
    pub agent_id: Option<String>,
    pub agent_type: Option<String>,
    pub session_id: Option<String>,
    pub worktree: Option<String>,
    pub branch: Option<String>,
    pub base: Option<String>,
    pub started: Option<DateTime<Utc>>,
    /// The workflow run ID of a Workflow lane (the Workflow tool's `runId`).
    pub run_id: Option<String>,
    /// `pending`, `running`, `reported`, `stalled` or `cut`.
    pub state: String,
}

/// `lane list` (`caster.lane.list/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct LaneList {
    pub lanes: Vec<LaneInfo>,
}

/// `status --full` (`caster.status/1`); also what the app's read commands return.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct StatusSnapshot {
    pub card: StatusCard,
    pub slices: Vec<SliceRow>,
    pub lanes: Vec<LaneInfo>,
    pub sessions: Vec<SessionInfo>,
    pub questions: Vec<Question>,
    pub usage: Vec<Usage>,
    /// The git stamp the snapshot was computed for.
    pub stamp: Option<String>,
    pub errors: Vec<String>,
    /// The slices that wait on a dependency that has not merged, as `next` lists them. Omitted when empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub waiting: Vec<WaitingSlice>,
    /// The proofs due that have not started (docs/design/specialists.md §7.3, §8), as `next` ranks them: the night
    /// job first, then the slices', each with what it waits for. Omitted when empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub proofs: Vec<DueProof>,
    /// The proof jobs that wait by day for the owner's `machine` act (docs/design/specialists.md §8), as `next`'s
    /// owner card names them: what the app shows, the specialists by display name. Omitted when none waits.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub machine: Option<MachineCard>,
}

/// A proof due that has not started, in `status --full` (docs/design/specialists.md §7.3, §8).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct DueProof {
    /// Its slice; none for the night job.
    pub slice: Option<String>,
    /// The lease it waits for, in `next`'s words (`` `@machine/display`, which G1-S2's lane holds ``): another
    /// slice's lane, fix step or proof job holds a lease its items take. Empty when none.
    pub lease: String,
    /// By day it waits for the owner's `machine` act or the night window: its items take `@machine/display` or
    /// `@machine/quiet`. [`StatusSnapshot::machine`] lists it once the engine queued it. False while `stopped`.
    pub machine: bool,
    /// Its slice's specialist starts nothing (retired, held by the owner or paused by the engine, R-SPEC-05): it waits
    /// for that specialist first, and no `machine` act lets it go meanwhile.
    pub stopped: bool,
}

/// The owner card of the proof jobs that wait for the machine by day (docs/design/specialists.md §8): the jobs the
/// engine queued, which the owner's `machine` act lets go, and how long they take.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct MachineCard {
    /// The jobs, in slice order.
    pub jobs: Vec<MachineJob>,
    /// About how many minutes they take together: each run its newest earlier duration, else its timeout.
    pub minutes: u32,
    /// A job takes `@machine/display` (the screen); otherwise they take only `@machine/quiet` (the machine idle).
    pub display: bool,
    /// The night window as `[proof] night` writes it (`22:00-06:00`), in which they run with no act; omitted when it
    /// sets none that reads.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub night: Option<String>,
}

/// One proof job of a [`MachineCard`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct MachineJob {
    /// The slice whose proof waits.
    pub slice: String,
    /// The specialists whose runs take the machine, by ID; empty when no run's lease reads.
    pub specialists: Vec<String>,
    /// When the engine queued it: a `machine` act recorded at or after this lets it go.
    pub since: DateTime<Utc>,
}

/// An owner gate and whether it is signed off.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct GateState {
    pub name: String,
    pub covers: Vec<String>,
    pub signed_off: bool,
    /// Slices it covers that are not merged yet.
    pub waiting_on: Vec<String>,
}

/// A protected request: a `merge.refused` for protected paths with no later `allow_protected` act for the slice
/// covering those paths and no later `merged` event for it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ProtectedRequest {
    pub id: String,
    /// The protected paths the slice changes.
    pub paths: Vec<String>,
    /// When the merge was refused.
    pub at: DateTime<Utc>,
    /// The refusal's error code, `PROTECTED_PATH_TOUCHED`.
    pub code: String,
    /// The commit refused, in full (`merge.refused`'s `sha`): the one an Allow for a specialist's directory or an
    /// instrument path must name. Omitted when the refusal recorded none.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub sha: String,
}

/// A rebaseline waiting for the owner's accept (docs/design/specialists.md §6.5): a slice whose plan entry rebaselines
/// exam items, which `merge stage` refused `REBASELINE_PENDING` at its lane head after the proof job that kept their
/// candidate goldens, with no accept of that refusal yet. `caster baseline accept <id> <sha8>` accepts it; the
/// candidates and the goldens they replace are `proof show`'s receipt `step`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct RebaselineRequest {
    /// The slice.
    pub id: String,
    /// The items its plan entry rebaselines, `<specialist>.<name>`, each once.
    pub items: Vec<String>,
    /// The commit refused, in full: the slice's lane head, the one the accept binds to.
    pub sha: String,
    /// The proof step whose receipt kept the candidates: the receipt the refusal answers.
    pub step: String,
    /// The commit those runs measured (the receipt's `subject`): `evidence file` takes it as `<SHA>`.
    pub subject: String,
    /// When the merge refused it.
    pub at: DateTime<Utc>,
}

/// The environment's re-measure waiting for the owner's accept (docs/design/specialists.md §6.5): the engine's proof
/// step that ran the golden and noise-floor items of the specialists whose goldens' record (`env.toml`) holds another
/// fingerprint again on the integration head, under the newest receipt's fingerprint, whose receipt counts and that no
/// accept answered yet. `caster baseline accept --env <sha8>` accepts it; the captures and the goldens they replace are
/// `proof show remeasure`'s receipt `step`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct RemeasureRequest {
    /// The integration head it ran on, in full: the commit the accept binds (`--env`).
    pub sha: String,
    /// Its proof step, whose receipt holds the runs that captured the goldens.
    pub step: String,
    /// The commit those runs measured (the receipt's `subject`): `evidence file remeasure` takes it as `<SHA>`.
    pub subject: String,
    /// The specialists re-measured: each records another fingerprint than the step's, sorted.
    pub specialists: Vec<String>,
    /// How each one's fingerprint changed, in a few words: `<specialist>: <what changed>`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub changes: Vec<String>,
    /// Each golden directory the accept captures again, with the run whose artifacts replace its files.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub goldens: Vec<RemeasureCapture>,
    /// When its receipt was recorded.
    pub at: DateTime<Utc>,
}

/// A golden directory a re-measure captures again ([`RemeasureRequest::goldens`]): the accept writes, from the run's
/// evidence, each file the directory holds at the re-measured head, and adds or removes none.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct RemeasureCapture {
    /// The directory, `specialists/<id>/proof/golden/<name>`.
    pub dir: String,
    /// The item whose run captured it, `<specialist>.<name>`.
    pub item: String,
    /// That run's arguments (its scene).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub args: BTreeMap<String, String>,
    /// Why the accept keeps the directory as it is (its run did not pass, or is not in the receipt); empty when it is
    /// captured again.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub kept: String,
}

/// `owner state` (`caster.owner.state/1`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct OwnerState {
    pub hold: HoldState,
    /// The specialists the owner holds, by ID (R-SPEC-05): each starts nothing until `caster go <name>`. Omitted
    /// when empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub held: Vec<HeldSpecialist>,
    pub open_questions: Vec<u32>,
    pub gates: Vec<GateState>,
    /// The most recent owner acts, newest last.
    pub recent: Vec<OwnerAct>,
    /// The protected requests waiting for the owner, oldest first. Omitted when empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub protected: Vec<ProtectedRequest>,
    /// The owner's requests the owner can still act on (docs/design/specialists.md §5.1), oldest first: each open
    /// one (no intake outcome yet, those inside `[owner] request_grace_s` included), and the one whose quote waits
    /// for the owner's go. Omitted when empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub requests: Vec<OwnerRequest>,
    /// The rebaselines waiting for the owner's accept (docs/design/specialists.md §6.5), oldest refusal first. Omitted
    /// when empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub rebaseline: Vec<RebaselineRequest>,
    /// The environment's re-measure waiting for the owner's accept (docs/design/specialists.md §6.5): at most one, the
    /// newest. Omitted when none waits.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub remeasure: Vec<RemeasureRequest>,
}

/// An owner's request of `owner state` (docs/design/specialists.md §5.1): open, so `caster cancel` withdraws it, or
/// taken in with its quote held, so `caster go --request` lets its slices into the plan and `caster cancel` drops
/// them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct OwnerRequest {
    /// Its ID, `R<n>`.
    pub id: String,
    /// The specialists it names, by ID (`head` for the Head).
    pub to: Vec<String>,
    /// The owner's words, as recorded.
    pub text: String,
    /// When the owner made it.
    pub at: DateTime<Utc>,
    /// Its quote, while it waits for the owner's go. Omitted for a request intake has not taken in.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quote: Option<RequestQuote>,
}

/// A held quote of `owner state` (docs/design/specialists.md §5.1): the slices intake planned for a request, which
/// wait in `@ops/engine/plan.json` because they are more than `[owner] quote_hold_over`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct RequestQuote {
    /// Its tasks: the slices intake planned.
    pub tasks: u32,
    /// `[owner] quote_hold_over` when it was read.
    pub hold_over: u32,
    /// About how many minutes the tasks take at this project's pace; none while fewer than 5 slices have merged.
    pub eta_min: Option<u32>,
    /// How many merged slices the estimate rests on.
    pub eta_sample: u32,
    /// Whether the owner's go lets it on: false when intake's line of it is missing from the ledger, and only a
    /// cancel ends it.
    pub go: bool,
}

/// One specialist of `specialist list` (docs/design/specialists.md §3.1, §9.3): its `[specialists.<id>]` block
/// from the project's config, summarised, and whether its directory exists. Never a word of its canon or its exam.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct SpecialistRow {
    /// Its ID, the key of `[specialists.<id>]`.
    pub id: String,
    /// The display name the owner calls it by.
    pub name: String,
    /// What it covers, in one sentence.
    pub scope: String,
    /// Its charter track, `<TRACK>0`.
    pub charter: String,
    /// The path globs it owns; none for a review-only specialist.
    pub owns: Vec<String>,
    /// The names of its classes of deliverable.
    pub classes: Vec<String>,
    /// The model of its steps of an engine role, by role (`models.<role>`).
    pub models: BTreeMap<String, String>,
    /// A retired specialist: it starts nothing, and its items keep guarding.
    pub paused: bool,
    /// Whether its directory, `specialists/<id>/`, exists in the integration worktree.
    pub directory: bool,
}

/// `specialist list` (`caster.specialist.list/1`): the project's specialists, by ID.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct SpecialistList {
    pub specialists: Vec<SpecialistRow>,
}

/// `specialist show` (`caster.specialist.show/1`): one specialist's row, its whole config block, the parts of its
/// directory that exist and its charter track's slices with their stages (its preparation, specialists §6.2).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct SpecialistDetail {
    pub row: SpecialistRow,
    /// Its `[specialists.<id>]` block, from the project's config.
    pub config: SpecialistSection,
    /// Its directory, relative to the repository root: `specialists/<id>`.
    pub path: String,
    /// The parts of its directory (specialists §3.2) that exist in the integration worktree, in the order
    /// `canon`, `proof`, `playbook`, `research`. Their names only: never their content.
    pub parts: Vec<String>,
    /// The known slices of its charter track (`<charter>`, `<charter>-S<n>`), in the order `slice list` gives.
    pub charter_slices: Vec<SliceRow>,
}

/// `proof show` (`caster.proof.show/1`, docs/design/specialists.md §9.3): a slice's proof receipts that count, newest
/// first. A `proof.ran` line counts only when a done proof step record of the slice holds its digest
/// (`caster_io::receipts::Receipts::index`), so a line lane code appended is not listed.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ProofShow {
    /// The slice.
    pub id: String,
    /// The slice's class (its plan entry's) is a taste class of its specialist in the project's config (`taste =
    /// true`, specialists §3.1, §6.4): a passed receipt reads `medido` to the owner, not `provisório` (§7.1).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub taste: bool,
    pub receipts: Vec<ProofShowReceipt>,
}

/// One receipt of `proof show`: the `proof.ran` line's (`caster.receipt/1`) with each run's threshold and evidence
/// directory.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ProofShowReceipt {
    /// When the engine recorded it.
    pub ts: DateTime<Utc>,
    /// The proof step that ran it.
    pub step: String,
    /// The lane head measured, a full SHA.
    pub lane_head: String,
    /// The integration head the items were read at, a full SHA.
    pub integration: String,
    /// The would-be merge commit the items ran on, a full SHA: `evidence file` takes it as `<SHA>`.
    pub subject: String,
    pub label: ReceiptLabel,
    /// Each run, in the receipt's order.
    pub items: Vec<ProofShowItem>,
    /// The goldens the rubrics name at the integration head, of each specialist with a run in the receipt
    /// (specialists §7.4): the ones the reviewer's copy holds; then every file of the current golden of each item the
    /// receipt ran in report mode (`baseline`, §6.5). Empty when there is none, or the rubric or git does not read.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub goldens: Vec<ProofShowGolden>,
    pub variation: ProofVariation,
    pub fingerprint: Fingerprint,
}

/// A golden of a `proof show` receipt: a rubric item's, at the receipt's integration head.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ProofShowGolden {
    /// The rubric item that names it, `<specialist>.<name>` (an exam item's name when the question is about its runs).
    pub item: String,
    /// The rubric item's question.
    pub question: String,
    /// The golden, a repository path (`specialists/<id>/proof/golden/g1.png`): `evidence file` takes it as `<FILE>`
    /// with the `<RUN>` `golden`.
    pub path: String,
    /// A file of the current golden of an item the receipt ran in report mode (`specialists/<id>/proof/golden/<item>/`,
    /// specialists §6.5), which the owner's accept replaces with the run's candidate: `item` is that item, `question`
    /// is empty, and no rubric need name it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub baseline: bool,
}

/// One run of a `proof show` receipt.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ProofShowItem {
    /// The item, `<specialist>.<name>`.
    pub item: String,
    /// The value each settable placeholder took (`scene`), by key.
    pub args: BTreeMap<String, String>,
    pub result: ItemResult,
    /// The value its `result.json` gave, when one was read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    /// Its pass condition in words (`palette_de at most 2`), from the exam and any `threshold_from` file at the
    /// receipt's integration head, as the engine judged it; empty when it does not read there.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub threshold: String,
    /// Its evidence directory's name, which `evidence file` takes as `<RUN>`; empty when it kept none.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub run: String,
    /// Why it did not pass, in one line, when the engine knows.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// The files its manifest lists, by path, SHA-256 and size: `evidence file` takes a path as `<FILE>`. Empty when
    /// it kept no evidence, its evidence is no longer there, or its manifest is not the one its step wrote (a later
    /// receipt of the same commit wrote over it).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<EvidenceFile>,
    /// Its files were over `[proof] evidence_cap_mb`: the manifest lists them and none was kept.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub over_cap: bool,
    /// It ran in report mode (the receipt's `report`): its item is one the slice's plan entry rebaselines, and its
    /// evidence is a candidate golden for the owner's accept (specialists §6.5).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub report: bool,
    /// The item whose artifacts it analyzes (`{from}`), from the exam at the receipt's integration head; empty for a
    /// producer, or when the exam does not read there.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub from: String,
}

/// `evidence file` (`caster.evidence.file/1`, docs/design/specialists.md §7.4, §9.3): one file of a run's evidence,
/// read by its manifest entry only, from the evidence directory a receipt that counts names, its hash checked
/// against the manifest's; or one golden a rubric names at that receipt's integration head, read from git there.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct EvidenceFileOutput {
    /// The slice.
    pub id: String,
    /// The commit the run measured, a full SHA.
    pub subject: String,
    /// The run's evidence directory's name, or `golden` for a golden.
    pub run: String,
    /// The item, `<specialist>.<name>`; for a golden, the rubric item that names it.
    pub item: String,
    /// The file, `/`-separated under the run's directory, as the manifest names it; for a golden, its repository
    /// path.
    pub path: String,
    pub sha256: String,
    pub bytes: u64,
    /// The file's bytes, in standard base64 with padding.
    pub content_base64: String,
}

/// `recover` (`caster.recover/1`): one action per cut item.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct RecoverOutput {
    /// The last recorded cut.
    pub cut_at: Option<DateTime<Utc>>,
    pub actions: Vec<NextAction>,
}
