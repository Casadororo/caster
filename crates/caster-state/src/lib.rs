//! caster-state: stage derivation, status and the StatusCard, `next`, budget, recovery, the owner ops and the
//! collector (architecture §7.9, §3.3, §13, §14).
//!
//! - [`gather`] reads the evidence once; [`derive`] turns it into each known slice's stage, flags and evidence
//!   chain (former terminal UI's `pipeline::build`, generalised);
//! - [`snapshot`] and [`card`] build `caster.status/1` and `caster.status.card/1`, cached in `<ops>/snapshot.json`
//!   keyed by the state stamp; [`card_text`] is the card's fact-only text copy;
//! - [`next`] ranks the actions of architecture §13, each with a ready `do` payload;
//! - [`Collector`] is the former terminal UI's collector thread.

pub mod charter;
mod collector;
mod derive;
mod economy;
pub mod engine;
mod evidence;
mod next;
mod ops;
mod owner;
pub mod paths;
pub mod proof;
mod recover;
mod snapshot;
pub mod studies;

pub use derive::{SliceFacts, known_ids};
pub use next::{
    HolderKind, LeaseHolder, Leases, MACHINE_DISPLAY, MACHINE_QUIET, REBRIEF_WHY, is_token, lease_token, unknown_tokens,
};
pub use ops::*;
pub use snapshot::{CARD_TEXT_MAX, action_fact, card_text};

use caster_contracts::CasterError;
use caster_contracts::config::ProjectConfig;
use caster_contracts::flow::{GateRecord, Plan};
use caster_contracts::ids::SliceId;
use caster_contracts::ledger::LedgerLine;
use caster_contracts::review::Review;
use caster_contracts::session::{SessionInfo, SubagentInfo};
use caster_contracts::state::{
    ActionKind, EvidenceItem, Integration, LaneInfo, NextAction, SliceRow, StatusCard, StatusSnapshot,
};
use caster_core::conventions::Conventions;
use caster_core::ids::IdGrammar;
use caster_io::gitx::{CommitInfo, RefInfo, Stamp, WorktreeInfo};
use caster_op::schemars::JsonSchema;
use caster_op::{Ctx, RenderOpts, RenderText};
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};

/// Everything stage derivation reads, gathered once (architecture §3.3).
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct Evidence {
    pub integration: Integration,
    /// Commits of the integration branch that name an ID-shaped token (`git log -E --grep` with the grammar's ERE),
    /// newest first, with trailers. The lane branches' own commits are in [`Evidence::lane_commits`].
    pub commits: Vec<CommitInfo>,
    /// Lane branches, newest first.
    pub refs: Vec<RefInfo>,
    pub worktrees: Vec<WorktreeInfo>,
    pub ledger: Vec<LedgerLine>,
    pub plan: Option<Plan>,
    /// Brief file names, without extension.
    pub briefs: Vec<String>,
    pub sessions: Vec<SessionInfo>,
    /// The git stamp the evidence was gathered at.
    pub stamp: Stamp,
    /// The project config the evidence was read with (stall time, owner gates, conventions, paths).
    pub config: ProjectConfig,
    /// Each lane branch's own commits (`<integration>..<ref>`), newest first, by full ref name.
    pub lane_commits: BTreeMap<String, Vec<CommitInfo>>,
    /// Whether `<remote>/<integration_branch>` exists.
    pub remote_known: bool,
    /// Integration commits that are not on the remote yet.
    pub unpushed: BTreeSet<String>,
    /// Review records (`<ops>/reviews/<key>.json`) by key.
    pub reviews: BTreeMap<String, Review>,
    /// The records of `<git-common-dir>/caster/gate.log`.
    pub gates: Vec<GateRecord>,
    /// The digests of the verify commands a gate pass may carry.
    pub verify_digests: Vec<String>,
    /// The trees of the lane heads, by commit.
    pub trees: BTreeMap<String, String>,
    /// Recorded lanes (`<ops>/lanes.json`).
    pub lanes: Vec<LaneInfo>,
    /// Subagents of this repository's live sessions.
    pub subagents: Vec<SubagentInfo>,
    /// Minutes each subagent's transcript has been silent, by agent ID.
    pub idle: BTreeMap<String, f64>,
    /// Legacy study commits (`ids.legacy_studies`).
    pub studies: Vec<studies::StudyCommit>,
    /// The engine's step records (`@ops/engine/steps/`), oldest first.
    pub steps: Vec<caster_contracts::engine::StepRecord>,
    /// The proof receipts that count ([`proof::Receipts::index`] over the ledger and the step records), indexed once
    /// per evidence read.
    pub receipts: proof::Receipts,
    /// The kill tables that count ([`proof::KillTables::index`], `ratchet.ran`, specialists §7.6), indexed with the
    /// receipts.
    pub kill_tables: proof::KillTables,
    /// One line per source that could not be read ("git: ...").
    pub errors: Vec<String>,
}

/// One slice's derived state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct SliceState {
    pub id: SliceId,
    pub row: SliceRow,
    /// The evidence chain behind the stage (`slice explain`).
    pub evidence: Vec<EvidenceItem>,
    /// The facts behind the row: the brief, lane, report, review, gate and run.
    pub facts: SliceFacts,
}

/// How much a snapshot holds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Detail {
    /// The StatusCard only.
    #[default]
    Card,
    /// Every slice, lane, session, run, question and usage reading.
    Full,
}

/// The output of `status`: the card (`--card`) or the full snapshot (`--full`).
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[schemars(crate = "caster_op::schemars")]
#[serde(untagged)]
#[non_exhaustive]
// One value per command, moved once: boxing the snapshot would only change the variant's type for its users.
#[allow(clippy::large_enum_variant)]
pub enum StatusOutput {
    /// `caster.status.card/1`.
    Card(StatusCard),
    /// `caster.status/1`.
    Full(StatusSnapshot),
}

impl RenderText for StatusOutput {
    fn render_text(&self, out: &mut String, opts: &RenderOpts) {
        match self {
            StatusOutput::Card(c) => ops::render_card(c, out, opts),
            StatusOutput::Full(s) => ops::render_snapshot(s, out, opts),
        }
    }

    fn data_contract(&self) -> Option<&'static str> {
        match self {
            StatusOutput::Card(_) => Some("caster.status.card/1"),
            StatusOutput::Full(_) => None,
        }
    }
}

/// Reads the evidence of the context's project.
pub fn gather(ctx: &Ctx) -> Result<Evidence, CasterError> {
    evidence::gather_with(ctx, &mut evidence::Readers::default())
}

/// Every known slice's stage and flags: former terminal UI's `pipeline::build`, generalised (known IDs only, the
/// grammar, the conventions, trailers first, ledger evidence, flags).
pub fn derive(e: &Evidence, g: &IdGrammar, c: &Conventions, now: DateTime<Utc>) -> Vec<SliceState> {
    derive::derive_all(e, g, c, now)
}

/// The snapshot at this detail, from `snapshot.json` when its git stamp is current. The engine's summary is read
/// fresh every time: the engine changes its files without a git-visible change.
pub fn snapshot(ctx: &Ctx, detail: Detail) -> Result<StatusSnapshot, CasterError> {
    let mut s = match snapshot::cached(ctx, detail) {
        Some(s) => snapshot::trim(s, detail),
        None => {
            let c = snapshot::compute(ctx, &mut evidence::Readers::default(), economy::QuotaMode::Live)?;
            snapshot::store(ctx, &c.snapshot);
            snapshot::trim(c.snapshot, detail)
        }
    };
    if let Ok(p) = ctx.project() {
        s.card.engine = engine::summary(p, &ctx.env, ctx.now());
    }
    Ok(s)
}

/// The StatusCard; writes `snapshot.json`.
pub fn card(ctx: &Ctx) -> Result<StatusCard, CasterError> {
    let c = snapshot::compute(ctx, &mut evidence::Readers::default(), economy::QuotaMode::Live)?;
    snapshot::store(ctx, &c.snapshot);
    Ok(c.snapshot.card)
}

/// What one engine tick reads (docs/design/engine.md §2): every ranked action of `next`, the budget verdict, the
/// owner's hold, the slices' titles and the merged slices.
#[derive(Debug, Clone, Default, PartialEq)]
#[non_exhaustive]
pub struct TickView {
    pub actions: Vec<NextAction>,
    pub verdict: caster_contracts::economy::Verdict,
    pub hold: caster_contracts::state::HoldState,
    /// Each known slice's title, by ID.
    pub titles: BTreeMap<String, String>,
    /// The slices at `merged` or later, whose lanes the engine may clean up.
    pub merged: Vec<String>,
    /// The owner's questions, open and answered, in number order: a waiting step resumes when its are answered
    /// (engine §7).
    pub questions: Vec<caster_contracts::owner::Question>,
    /// When the owner last made `ask release`: the steps that waited before it resume now.
    pub released_at: Option<chrono::DateTime<chrono::Utc>>,
    /// The plan has no slice, and no slice is known otherwise: the engine plans the first milestone (E3).
    pub plan_empty: bool,
    /// A plan step's slices wait in `@ops/engine/plan.json` to be added to the plan (E3).
    pub plan_pending: bool,
    /// The quote of the request whose plan waits in `@ops/engine/plan.json` (specialists §5.1): while it is held,
    /// the engine adds none of its slices. `None` for a milestone's plan, or no plan.
    pub quote: Option<engine::Quote>,
    /// The owner's requests intake may take in now (specialists §5.1 `requests_open`), oldest first, as `R<n>`:
    /// requested, neither cancelled nor taken in by an intake outcome of the engine's, and past `[owner]
    /// request_grace_s` ([`engine::requests_open`]). Empty (the design's `false`) when there is none, or when the
    /// ledger could not be read: the engine plans for a request only from what it read.
    pub requests_open: Vec<String>,
    /// The slices whose review has findings decided `fix` and no fix yet: their merge is a fix step first (E3).
    pub to_fix: Vec<String>,
    /// The reset of a usage limit, while it holds: no agent step starts before it (E3). The engine sets it; the
    /// project's state does not know it.
    pub limited_until: Option<chrono::DateTime<chrono::Utc>>,
    /// Repeated usage-limit hits hold the engine `limited` with no reset, until `engine start` (E3).
    /// The engine sets it.
    pub limit_stuck: bool,
    /// The specialists that start nothing (R-SPEC-05, [`engine::stopped_specialists`]), by ID, each with the line
    /// the engine's reason gives for it: retired in the trusted config, held by the owner, or paused by the engine
    /// (specialists §9.2, a missing contract nonce echo). No agent step of their slices starts. Filled from
    /// `state.json`'s pauses; the engine fills it again from its own.
    pub paused_specialists: BTreeMap<String, String>,
    /// The specialists the owner holds one by one (R-SPEC-05), from the ledger.
    pub held_specialists: Vec<caster_contracts::state::HeldSpecialist>,
    /// The proof (specialists §7.3): the integration head, its `[proof]` and exams, and each slice whose proof step
    /// is due with what it runs, as `next` ranked it.
    pub proof: proof::ProofView,
    /// The slices their proof blocks (specialists §5.4, [`proof::blocked`]): no agent step of theirs starts, and the
    /// engine raises each block's owner card once ([`proof::Blocked::carded`], [`proof::raise_card`]).
    pub blocked: Vec<proof::Blocked>,
    /// The machine leases (specialists §8, [`Leases`]): what holds each now, and what each slice's `touches` and each
    /// due proof take. `next` launches nothing on a lease that is held or that a due proof takes; the engine starts no
    /// proof whose lease another slice's work holds, and no fix step whose lease another slice's proof job holds.
    pub leases: Leases,
    /// The slices whose latest lane report reads `Accepted: no` (`rejected`) with no diagnosis planned and no brief
    /// step that briefs them again (`next`'s brief action, engine §3.2), in slice order: `next` gives each an owner card
    /// and nothing a step serves, so the engine's reason says they wait for the owner.
    pub rejected: Vec<String>,
}

/// The engine's view of the project now; writes `snapshot.json` like `next`.
pub fn tick_view(ctx: &Ctx) -> Result<TickView, CasterError> {
    let c = snapshot::compute(ctx, &mut evidence::Readers::default(), economy::QuotaMode::Live)?;
    snapshot::store(ctx, &c.snapshot);
    Ok(TickView {
        plan_empty: c.plan_empty,
        plan_pending: c.plan_pending,
        quote: c.quote,
        requests_open: c.requests_open,
        to_fix: c.to_fix,
        limited_until: None,
        limit_stuck: false,
        paused_specialists: c.stopped,
        held_specialists: c.held,
        proof: c.proof,
        blocked: c.blocked,
        leases: c.leases,
        verdict: c.budget.verdict,
        hold: c.snapshot.card.hold.clone(),
        titles: c
            .snapshot
            .slices
            .iter()
            .map(|r| (r.id.clone(), r.title.clone()))
            .collect(),
        merged: c
            .snapshot
            .slices
            .iter()
            .filter(|r| {
                matches!(
                    r.stage,
                    caster_contracts::state::Stage::Merged
                        | caster_contracts::state::Stage::Pushed
                        | caster_contracts::state::Stage::SignedOff
                )
            })
            .map(|r| r.id.clone())
            .collect(),
        rejected: c
            .snapshot
            .slices
            .iter()
            .filter(|r| {
                r.flags.contains(&caster_contracts::state::Flag::Rejected)
                    && !r.flags.contains(&caster_contracts::state::Flag::Diagnose)
                    && !c
                        .actions
                        .iter()
                        .any(|a| a.kind == ActionKind::Brief && a.id.as_deref() == Some(r.id.as_str()))
            })
            .map(|r| r.id.clone())
            .collect(),
        questions: c.snapshot.questions.clone(),
        released_at: c.released_at,
        actions: c.actions,
    })
}

/// The ranked next actions, at most `limit`.
pub fn next(ctx: &Ctx, limit: usize) -> Result<Vec<NextAction>, CasterError> {
    let c = snapshot::compute(ctx, &mut evidence::Readers::default(), economy::QuotaMode::Live)?;
    snapshot::store(ctx, &c.snapshot);
    let mut actions = c.actions;
    actions.truncate(limit);
    Ok(actions)
}

/// Builds a fresh context for each collection round.
pub type CtxFactory = Arc<dyn Fn() -> Result<Ctx, CasterError> + Send + Sync>;

/// A command to the collector thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Command {
    /// Collect a snapshot now.
    Refresh,
    /// Read the quotas now.
    RefreshQuotas,
}

/// The former terminal UI's collector: snapshots on a timer, quotas on their own slower timer.
pub struct Collector {
    ctx_factory: CtxFactory,
    state: collector::State,
}

impl Collector {
    pub fn new(ctx_factory: CtxFactory) -> Self {
        Self::make(ctx_factory)
    }

    /// One full snapshot now.
    pub fn snapshot(&mut self) -> StatusSnapshot {
        self.round()
    }

    /// Starts the collector thread: snapshots arrive on the receiver; commands force a round.
    pub fn spawn(self) -> (Receiver<StatusSnapshot>, Sender<Command>) {
        self.start()
    }
}
