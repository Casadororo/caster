//! The provider traits (architecture §7.2). Other crates reach Claude Code, the gate, the policy and the doctor
//! checks only through these; the `caster` lib wires the real implementations, tests wire [`crate::fakes`].

use crate::ctx::Ctx;
use caster_contracts::CasterError;
use caster_contracts::adopt::{CheckResult, PluginInfo, Scope};
use caster_contracts::economy::Usage;
use caster_contracts::flow::{AcceptanceResult, GateMode, GateRecord, PlannedSlice};
use caster_contracts::ids::SliceId;
use caster_contracts::ledger::OwnerAct;
use caster_contracts::measure::AgentCost;
use caster_contracts::session::{SessionInfo, SubagentInfo};
use caster_policy::{Actor, PolicySpec};
use chrono::{DateTime, Utc};
use std::path::Path;
use std::sync::Arc;

/// The current time. Tests use [`crate::fakes::FixedClock`].
pub trait Clock: Send + Sync {
    fn now(&self) -> DateTime<Utc>;
}

/// The policy spec of an actor. Implemented by caster-hooks (`HooksPolicy`); used by `accept` in caster-flow.
pub trait PolicySource: Send + Sync {
    fn spec(&self, ctx: &Ctx, actor: Actor, worktree: Option<&Path>) -> PolicySpec;
}

/// Agent sessions and their subagents.
pub trait SessionSource: Send + Sync {
    /// Live sessions; with `all`, finished ones too.
    fn sessions(&self, all: bool) -> Result<Vec<SessionInfo>, CasterError>;
    fn subagents(&self, session_id: &str) -> Result<Vec<SubagentInfo>, CasterError>;
}

/// One provider's quota windows.
pub trait QuotaSource: Send + Sync {
    /// The provider, for example `claude`.
    fn name(&self) -> &str;
    fn read(&self) -> Result<Usage, CasterError>;
}

/// Transcript facts: an agent's cost and how long its transcript has been silent.
pub trait TranscriptSource: Send + Sync {
    fn cost(&self, path: &Path) -> Result<AgentCost, CasterError>;
    fn idle_minutes(&self, path: &Path) -> Option<f64>;
    /// The text values in a transcript (every JSON string of more than 20 characters, in file order), so that
    /// only the provider reads transcript files. A transcript that cannot be read has none.
    fn texts(&self, _path: &Path) -> Vec<String> {
        Vec::new()
    }
}

/// Every `claude plugin …` call goes through this.
pub trait PluginSource: Send + Sync {
    fn installed(&self) -> Result<Vec<PluginInfo>, CasterError>;
    fn marketplace_add(&self, source: &str, scope: Scope) -> Result<(), CasterError>;
    fn marketplace_remove(&self, name: &str) -> Result<(), CasterError>;
    fn install(&self, plugin: &str, scope: Scope, cwd: &Path) -> Result<(), CasterError>;
    fn update(&self, plugin: &str) -> Result<(), CasterError>;
    fn uninstall(&self, plugin: &str, scope: Scope, cwd: &Path) -> Result<(), CasterError>;
    /// The findings of a plugin validation; empty means valid.
    fn validate(&self, dir: &Path) -> Result<Vec<String>, CasterError>;
}

/// The gate and the acceptance lines. Implemented by caster-flow (`FlowGate`), used by caster-merge.
pub trait GateRunner: Send + Sync {
    fn run(&self, ctx: &Ctx, dir: &Path, mode: GateMode, verify: &str) -> Result<GateRecord, CasterError>;
    fn accept(&self, ctx: &Ctx, id: &SliceId, dir: &Path, brief_commit: &str) -> Result<AcceptanceResult, CasterError>;
}

/// One doctor check. caster-doctor provides them; the `doctor` op runs `ctx.checks`.
pub trait DoctorCheck: Send + Sync {
    /// For example `GIT004`.
    fn id(&self) -> &'static str;
    /// For example `GIT`.
    fn family(&self) -> &'static str;
    fn run(&self, ctx: &Ctx) -> CheckResult;
}

/// One charter slice an owner act opens through the [`CharterPath`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct CharterSlice {
    /// The specialist (an ID of `[specialists]`) whose charter track the slice takes its next step `S<n>` on.
    pub specialist: String,
    /// The slice's title, on one line.
    pub title: String,
    /// What the slice must produce, for its brief (may span lines); empty: none.
    pub goal: String,
    /// Slices planned already that this one waits for.
    pub depends: Vec<String>,
    /// Earlier entries of the same list that this one waits for, by index: the IDs they are opened as.
    pub after: Vec<usize>,
}

/// What [`CharterPath::open`] opened, or under `--plan` would open.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct OpenedCharter {
    /// The owner act as recorded, with its provenance.
    pub act: OwnerAct,
    /// Whether the act, its records and the plan were written (false under `--plan`).
    pub recorded: bool,
    /// The slices, in the order of the list, with the IDs they were given and their depends.
    pub slices: Vec<PlannedSlice>,
    /// With `commit`: the plan commit's subject (also under `--plan`), and its SHA once made.
    pub subject: String,
    pub sha: String,
}

/// The charter path (docs/design/specialists.md §9.3): the one way a charter slice enters the plan. Implemented by
/// caster-state (`StateCharter`, over its `CharterOpening`), used by the hire in caster-adopt.
pub trait CharterPath: Send + Sync {
    /// Records the owner act `act` under op `op`, then opens `slices` in order, each as the next step of its
    /// specialist's charter track, with one `charter.opened` record per slice naming the act, under one hold of the
    /// ops-dir lock; with `commit`, the plan file is then committed alone. Refused without the owner capability or in
    /// an agent's environment. Under `--plan` nothing is written and the answer says what would be opened.
    fn open(
        &self,
        ctx: &Ctx,
        op: &str,
        act: OwnerAct,
        slices: &[CharterSlice],
        commit: bool,
    ) -> Result<OpenedCharter, CasterError>;
}

/// The providers of a context. The `caster` lib wires them lazily: constructing one runs nothing.
#[derive(Clone)]
pub struct Providers {
    pub sessions: Arc<dyn SessionSource>,
    pub quotas: Vec<Arc<dyn QuotaSource>>,
    pub transcripts: Arc<dyn TranscriptSource>,
    pub plugins: Arc<dyn PluginSource>,
    pub gate: Arc<dyn GateRunner>,
    pub policy: Arc<dyn PolicySource>,
    pub charter: Arc<dyn CharterPath>,
}

impl Providers {
    /// The quota source of one provider, by name.
    pub fn quota(&self, name: &str) -> Option<&Arc<dyn QuotaSource>> {
        self.quotas.iter().find(|q| q.name() == name)
    }
}
