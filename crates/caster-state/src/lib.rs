//! caster-state: stage derivation, status and the StatusCard, `next`, budget, recovery, the owner ops and the
//! collector (architecture §7.9, §3.3, §13, §14).
//!
//! The signatures are frozen by the bootstrap; slice A2 implements the bodies (build plan §1.2).

mod ops;

pub use ops::*;

use caster_contracts::CasterError;
use caster_contracts::flow::Plan;
use caster_contracts::ids::SliceId;
use caster_contracts::ledger::LedgerLine;
use caster_contracts::session::SessionInfo;
use caster_contracts::state::{EvidenceItem, Integration, NextAction, SliceRow, StatusCard, StatusSnapshot};
use caster_core::conventions::Conventions;
use caster_core::ids::IdGrammar;
use caster_io::gitx::{CommitInfo, RefInfo, Stamp, WorktreeInfo};
use caster_op::schemars::JsonSchema;
use caster_op::{Ctx, RenderOpts, RenderText, render_json};
use chrono::{DateTime, Utc};
use serde::Serialize;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender};

/// Everything stage derivation reads, gathered once (architecture §3.3).
#[derive(Debug, Clone, Default)]
#[non_exhaustive]
pub struct Evidence {
    pub integration: Integration,
    /// Commits of the integration branch and the lane branches, with trailers.
    pub commits: Vec<CommitInfo>,
    /// Lane branches and executor refs.
    pub refs: Vec<RefInfo>,
    pub worktrees: Vec<WorktreeInfo>,
    pub ledger: Vec<LedgerLine>,
    pub plan: Option<Plan>,
    /// Brief file names, without extension.
    pub briefs: Vec<String>,
    pub sessions: Vec<SessionInfo>,
    /// The git stamp the evidence was gathered at.
    pub stamp: Stamp,
}

/// One slice's derived state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct SliceState {
    pub id: SliceId,
    pub row: SliceRow,
    /// The evidence chain behind the stage (`slice explain`).
    pub evidence: Vec<EvidenceItem>,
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
pub enum StatusOutput {
    /// `caster.status.card/1`.
    Card(StatusCard),
    /// `caster.status/1`.
    Full(StatusSnapshot),
}

// Placeholder text rendering: JSON until slice A2 writes the compact text form.
impl RenderText for StatusOutput {
    fn render_text(&self, out: &mut String, _opts: &RenderOpts) {
        render_json(self, out);
    }
}

/// Reads the evidence of the context's project.
pub fn gather(_ctx: &Ctx) -> Result<Evidence, CasterError> {
    todo!("A2")
}

/// Every known slice's stage and flags: cockpit's `pipeline::build`, generalised (known IDs only, the
/// grammar, the conventions, trailers first, ledger evidence, flags).
pub fn derive(_e: &Evidence, _g: &IdGrammar, _c: &Conventions, _now: DateTime<Utc>) -> Vec<SliceState> {
    todo!("A2")
}

/// The snapshot at this detail, from `snapshot.json` when its git stamp is current.
pub fn snapshot(_ctx: &Ctx, _detail: Detail) -> Result<StatusSnapshot, CasterError> {
    todo!("A2")
}

/// The StatusCard; writes `snapshot.json`.
pub fn card(_ctx: &Ctx) -> Result<StatusCard, CasterError> {
    todo!("A2")
}

/// The ranked next actions, at most `limit`.
pub fn next(_ctx: &Ctx, _limit: usize) -> Result<Vec<NextAction>, CasterError> {
    todo!("A2")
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

/// The cockpit's collector: snapshots on a timer, quotas on their own slower timer.
pub struct Collector {
    _ctx_factory: CtxFactory,
}

impl Collector {
    pub fn new(_ctx_factory: CtxFactory) -> Self {
        todo!("A2")
    }

    /// One full snapshot now.
    pub fn snapshot(&mut self) -> StatusSnapshot {
        todo!("A2")
    }

    /// Starts the collector thread: snapshots arrive on the receiver; commands force a round.
    pub fn spawn(self) -> (Receiver<StatusSnapshot>, Sender<Command>) {
        todo!("A2")
    }
}
