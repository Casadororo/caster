//! The append-only ledger, `<ops>/ledger.jsonl` (architecture §6.5): one `LedgerLine` per line.

use crate::economy::TokenUsage;
use crate::flow::GateRecord;
use crate::report::LaneReport;
use crate::review::Decision;
use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};

/// The current ledger line version (`v`). Readers accept every known version.
pub const LEDGER_VERSION: u32 = 1;

/// A role in a caster project (architecture §3.1, §10.5).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Role {
    Owner,
    Orchestrator,
    Lane,
    Reviewer,
    Fixer,
    BriefWriter,
    Merger,
    Scribe,
    Digest,
    /// Any other subagent: the lane restrictions except worktree confinement.
    Subagent,
    /// A session that is none of the above.
    #[default]
    Interactive,
    /// The engine's plan step: reads in the main checkout and returns the first milestone's slices; writes
    /// nothing (engine §3.2, E3).
    Planner,
    /// The engine's decide step: reads in the lane's worktree, as a reviewer does, and returns one decision per open
    /// finding; writes nothing (engine §3.2, E3).
    Decider,
}

impl Role {
    pub const ALL: &'static [Role] = &[
        Self::Owner,
        Self::Orchestrator,
        Self::Lane,
        Self::Reviewer,
        Self::Fixer,
        Self::BriefWriter,
        Self::Merger,
        Self::Scribe,
        Self::Digest,
        Self::Subagent,
        Self::Interactive,
        Self::Planner,
        Self::Decider,
    ];

    /// The serialised name, for example `brief_writer`.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Owner => "owner",
            Self::Orchestrator => "orchestrator",
            Self::Lane => "lane",
            Self::Reviewer => "reviewer",
            Self::Fixer => "fixer",
            Self::BriefWriter => "brief_writer",
            Self::Merger => "merger",
            Self::Scribe => "scribe",
            Self::Digest => "digest",
            Self::Subagent => "subagent",
            Self::Interactive => "interactive",
            Self::Planner => "planner",
            Self::Decider => "decider",
        }
    }

    /// Looks a role up by its serialised name.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|r| r.as_str() == name)
    }

    /// The plugin agent's name for the roles that are plugin agents (`brief-writer` for `BriefWriter`).
    pub fn agent_name(self) -> Option<&'static str> {
        match self {
            Self::Lane => Some("lane"),
            Self::Reviewer => Some("reviewer"),
            Self::Fixer => Some("fixer"),
            Self::BriefWriter => Some("brief-writer"),
            Self::Merger => Some("merger"),
            Self::Scribe => Some("scribe"),
            Self::Digest => Some("digest"),
            Self::Planner => Some("planner"),
            Self::Decider => Some("decider"),
            _ => None,
        }
    }
}

/// Who wrote a ledger line: `{hook, session_id, agent_id?}`, `{cli: op, role}`, `{cockpit: true}`,
/// `{import: true}`, `{app: true}` or `{engine: true}`. Unset fields are omitted.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct Source {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hook: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cli: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<Role>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cockpit: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub import: Option<bool>,
    /// The desktop app (an owner act the owner clicked and confirmed there).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app: Option<bool>,
    /// The engine (its own events, engine §2).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub engine: Option<bool>,
}

impl Source {
    /// A hook handler's line.
    pub fn hook(event: &str, session_id: &str, agent_id: Option<&str>) -> Self {
        Self {
            hook: Some(event.into()),
            session_id: Some(session_id.into()),
            agent_id: agent_id.map(Into::into),
            ..Self::default()
        }
    }

    /// A CLI op's line.
    pub fn cli(op: &str, role: Role) -> Self {
        Self {
            cli: Some(op.into()),
            role: Some(role),
            ..Self::default()
        }
    }

    /// An imported line.
    pub fn import() -> Self {
        Self {
            import: Some(true),
            ..Self::default()
        }
    }

    /// The desktop app's line.
    pub fn app() -> Self {
        Self {
            app: Some(true),
            ..Self::default()
        }
    }

    /// The engine's line.
    pub fn engine() -> Self {
        Self {
            engine: Some(true),
            ..Self::default()
        }
    }
}

/// One ledger line: `{v, ts, src, kind, ...}`, where `kind` and the remaining keys are the event.
///
/// Deserialising is lenient: a line without `kind`, or with a kind this version does not know, reads as
/// `Event::Other`, so readers accept lines written by newer versions.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[non_exhaustive]
pub struct LedgerLine {
    pub v: u32,
    pub ts: DateTime<Utc>,
    pub src: Source,
    #[serde(flatten)]
    pub event: Event,
}

impl Default for LedgerLine {
    fn default() -> Self {
        Self {
            v: LEDGER_VERSION,
            ts: DateTime::<Utc>::default(),
            src: Source::default(),
            event: Event::Other,
        }
    }
}

impl LedgerLine {
    /// A current-version line.
    pub fn new(ts: DateTime<Utc>, src: Source, event: Event) -> Self {
        Self {
            v: LEDGER_VERSION,
            ts,
            src,
            event,
        }
    }
}

impl<'de> Deserialize<'de> for LedgerLine {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::Error;
        let mut map = Map::<String, Value>::deserialize(d)?;
        let mut take = |k: &str| map.remove(k).filter(|v| !v.is_null());
        let v = match take("v") {
            Some(x) => u32::deserialize(x).map_err(D::Error::custom)?,
            None => LEDGER_VERSION,
        };
        let ts = match take("ts") {
            Some(x) => DateTime::<Utc>::deserialize(x).map_err(D::Error::custom)?,
            None => DateTime::<Utc>::default(),
        };
        let src = match take("src") {
            Some(x) => Source::deserialize(x).map_err(D::Error::custom)?,
            None => Source::default(),
        };
        let event = if map.contains_key("kind") {
            Event::deserialize(Value::Object(map)).map_err(D::Error::custom)?
        } else {
            Event::Other
        };
        Ok(Self { v, ts, src, event })
    }
}

/// A ledger event, tagged by `kind` (architecture §6.5).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind")]
#[non_exhaustive]
pub enum Event {
    #[serde(rename = "session.role")]
    SessionRole(SessionRole),
    #[serde(rename = "lane.started")]
    LaneStarted(LaneStarted),
    #[serde(rename = "lane.reported")]
    LaneReported(LaneReported),
    #[serde(rename = "lane.stalled")]
    LaneStalled(LaneStalled),
    #[serde(rename = "commit")]
    Commit(CommitEvent),
    #[serde(rename = "gate.passed")]
    GatePassed(GateEvent),
    #[serde(rename = "gate.failed")]
    GateFailed(GateEvent),
    #[serde(rename = "review.recorded")]
    ReviewRecorded(ReviewRecorded),
    #[serde(rename = "finding.decided")]
    FindingDecided(FindingDecided),
    #[serde(rename = "acceptance.run")]
    AcceptanceRun(AcceptanceRunEvent),
    #[serde(rename = "merged")]
    Merged(MergedEvent),
    #[serde(rename = "merge.refused")]
    MergeRefused(MergeRefused),
    #[serde(rename = "pushed")]
    Pushed(PushedEvent),
    #[serde(rename = "ask.added")]
    AskAdded(AskAdded),
    #[serde(rename = "owner.act")]
    OwnerAct(OwnerAct),
    #[serde(rename = "cut")]
    Cut(CutEvent),
    #[serde(rename = "recovered")]
    Recovered(RecoveredEvent),
    #[serde(rename = "cost")]
    Cost(CostEvent),
    #[serde(rename = "txn")]
    Txn(TxnEvent),
    #[serde(rename = "engine.started")]
    EngineStarted(EngineStarted),
    #[serde(rename = "engine.stopped")]
    EngineStopped(EngineStopped),
    #[serde(rename = "step.started")]
    StepStarted(StepStarted),
    #[serde(rename = "step.ended")]
    StepEnded(StepEnded),
    #[serde(rename = "step.waiting")]
    StepWaiting(StepWaiting),
    #[serde(rename = "charter.opened")]
    CharterOpened(CharterOpened),
    #[serde(rename = "request.planned")]
    RequestPlanned(RequestPlanned),
    #[serde(rename = "request.answered")]
    RequestAnswered(RequestAnswered),
    /// A proof step's receipt (`caster.receipt/1`, docs/design/specialists.md §7.3 step 9).
    #[serde(rename = "proof.ran")]
    ProofRan(crate::proof::Receipt),
    /// A proof step's kill table of a candidate exam (docs/design/specialists.md §7.6, lock 5 of §7.7).
    #[serde(rename = "ratchet.ran")]
    RatchetRan(crate::proof::KillTable),
    /// A commit the engine made on the integration branch from an owner act (docs/design/specialists.md §3.4, §7.6).
    #[serde(rename = "engine.committed")]
    EngineCommitted(EngineCommitted),
    /// A line without a kind, or of a kind this version does not know.
    #[default]
    #[serde(rename = "other", other)]
    Other,
}

impl Event {
    /// The `kind` string of the event.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::SessionRole(_) => "session.role",
            Self::LaneStarted(_) => "lane.started",
            Self::LaneReported(_) => "lane.reported",
            Self::LaneStalled(_) => "lane.stalled",
            Self::Commit(_) => "commit",
            Self::GatePassed(_) => "gate.passed",
            Self::GateFailed(_) => "gate.failed",
            Self::ReviewRecorded(_) => "review.recorded",
            Self::FindingDecided(_) => "finding.decided",
            Self::AcceptanceRun(_) => "acceptance.run",
            Self::Merged(_) => "merged",
            Self::MergeRefused(_) => "merge.refused",
            Self::Pushed(_) => "pushed",
            Self::AskAdded(_) => "ask.added",
            Self::OwnerAct(_) => "owner.act",
            Self::Cut(_) => "cut",
            Self::Recovered(_) => "recovered",
            Self::Cost(_) => "cost",
            Self::Txn(_) => "txn",
            Self::EngineStarted(_) => "engine.started",
            Self::EngineStopped(_) => "engine.stopped",
            Self::StepStarted(_) => "step.started",
            Self::StepEnded(_) => "step.ended",
            Self::StepWaiting(_) => "step.waiting",
            Self::CharterOpened(_) => "charter.opened",
            Self::RequestPlanned(_) => "request.planned",
            Self::RequestAnswered(_) => "request.answered",
            Self::ProofRan(_) => "proof.ran",
            Self::RatchetRan(_) => "ratchet.ran",
            Self::EngineCommitted(_) => "engine.committed",
            Self::Other => "other",
        }
    }
}

/// How a session got its role: the orchestrator by the up token or an owner prompt, an engine step's role by
/// its step token (engine §5). Not an owner act.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum RoleVia {
    #[default]
    UpToken,
    UserPrompt,
    StepToken,
}

/// `session.role`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct SessionRole {
    pub session_id: String,
    pub role: Role,
    pub via: RoleVia,
    /// The engine step a step token registered (`via: step_token` only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    /// The slice of that step (`via: step_token` only).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slice: Option<String>,
}

/// `lane.started`: a lane subagent started (the ID may come later, from `lane setup --id`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct LaneStarted {
    pub id: Option<String>,
    pub agent_id: String,
    pub agent_type: String,
    pub worktree: String,
    pub branch: String,
    pub base: String,
}

/// `lane.reported`: a lane's parsed final report.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct LaneReported {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_id: Option<String>,
    pub report: LaneReport,
}

/// `lane.stalled`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct LaneStalled {
    pub id: String,
    pub agent_id: String,
    pub idle_min: f64,
}

/// `commit`: a commit seen by the PostToolUse hook, with its gate evidence.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct CommitEvent {
    pub id: Option<String>,
    pub sha: String,
    pub tree: String,
    pub branch: String,
    pub gate: Option<GateRecord>,
}

/// `gate.passed` and `gate.failed`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct GateEvent {
    pub id: Option<String>,
    pub dir: String,
    pub record: GateRecord,
}

/// `review.recorded`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct ReviewRecorded {
    pub id: String,
    pub key: String,
    pub sha: String,
    pub reviewer: String,
    pub findings: u32,
}

/// `finding.decided`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct FindingDecided {
    pub id: String,
    pub n: u32,
    pub decision: Decision,
}

/// `acceptance.run`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct AcceptanceRunEvent {
    pub id: String,
    pub brief_commit: String,
    pub ok: bool,
    /// The `run:` lines that failed or were refused.
    pub failed: Vec<String>,
}

/// `merged`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct MergedEvent {
    pub id: String,
    pub sha: String,
    pub source: Option<String>,
    pub executor: Option<String>,
}

/// `merge.refused`: `merge stage` refused a slice, recorded before the error returns, so the owner sees the
/// request (for `PROTECTED_PATH_TOUCHED`, a protected request in `owner state`). `merge finish` records one too when
/// it refuses a specialist's directory or an instrument path, so the owner can bind an Allow to it, when it refuses
/// another specialist's hand-off file (`FOREIGN_HANDOFF`), and when it refuses a changed exam (`EXAM_INVALID`,
/// `RATCHET`). `merge stage` and `merge finish` record `PROOF_MISSING` and `PROOF_STALE` too.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct MergeRefused {
    pub id: String,
    /// The refusal's error code, for example `PROTECTED_PATH_TOUCHED`. A string, so a reader skips no line for a
    /// code it does not know.
    pub code: String,
    /// The paths the refusal names: the protected paths the slice changes, for `FOREIGN_HANDOFF` the hand-off files,
    /// for `EXAM_INVALID` its exams that cannot be used, for `RATCHET` its exams that weaken, and for `PROOF_MISSING`
    /// and `PROOF_STALE` the exams whose items the integration head selects for it.
    pub paths: Vec<String>,
    /// The commit refused, in full: the lane head the merge judged. An Allow for a specialist's directory or an
    /// instrument path counts only when it names this commit and the slice's work is still at it
    /// (docs/design/specialists.md §9.3). Empty on lines written before 0.3, and then omitted.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub sha: String,
}

/// `charter.opened`: the engine added a charter `S` slice for an owner `charter` act, in its own process
/// (specialists §9.3). Merge accepts a change under a specialist's `canon` or `proof` only from the slice this
/// names (`CHARTER_SCOPE`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct CharterOpened {
    /// The opened slice, `<TRACK>0-S<n>`.
    pub id: String,
    /// The specialist whose charter it is.
    pub specialist: String,
    /// The `ts` of the owner act that opened it.
    pub act: String,
}

/// `request.planned`: the engine's intake planned the work an owner request asks for (specialists §5.1). The request
/// is no longer open; its slices go to the plan through `@ops/engine/plan.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct RequestPlanned {
    /// The request, `R<n>`.
    pub request: String,
    /// The plan step that took it in.
    pub step: String,
    /// The slices planned for it, in dependency order.
    pub slices: Vec<String>,
    /// What intake says of it, in one line.
    pub summary: String,
}

/// `request.answered`: the engine's intake answered an owner request from the canon and built nothing (specialists
/// §5.1). The request is no longer open.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct RequestAnswered {
    /// The request, `R<n>`.
    pub request: String,
    /// The plan step that took it in.
    pub step: String,
    /// What intake says of it, in one line.
    pub summary: String,
    /// The answer, at most 15 lines.
    pub answer: Vec<String>,
}

/// `engine.committed`: a commit the engine made on the integration branch from an owner act (docs/design/specialists.md
/// §3.4): a specialist's `notes.md`, an escape's known-bad, an accepted golden, `debt.toml`, an accepted re-measure.
/// Golden provenance reads it (§7.6): an integration commit no `merged` and no `engine.committed` line names is the
/// owner's own.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct EngineCommitted {
    /// The commit, a full SHA.
    pub sha: String,
    /// What it commits (`kind` is the line's own tag).
    pub commit_kind: EngineCommitKind,
    /// The `ts` of the owner act it carries out; empty for `debt`, which follows a first exam's merge, no act.
    pub act: String,
}

/// What an engine commit writes (`engine.committed`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum EngineCommitKind {
    /// A specialist's `canon/notes.md`.
    #[default]
    Notes,
    /// An escape's known-bad artifact, under `proof/known-bad/`.
    KnownBad,
    /// Goldens the owner accepted, under `proof/golden/`.
    Golden,
    /// A specialist's `proof/debt.toml`.
    Debt,
    /// The environment's re-measure the owner accepted (`baseline accept --env`, specialists §6.5): goldens captured
    /// again under `proof/golden/`, each re-measured specialist's `proof/env.toml`, and the noise-floor citations of its
    /// `proof/exam.toml` (nothing else of the exam: thresholds never move).
    Remeasure,
    /// A kind this version does not know, read so the line still names its commit: golden provenance must never
    /// take an engine commit for the owner's because a newer caster wrote it.
    #[serde(other)]
    Other,
}

/// `pushed`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct PushedEvent {
    pub remote: String,
    pub branch: String,
    pub from: String,
    pub to: String,
}

/// `ask.added`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct AskAdded {
    pub n: u32,
    pub title: String,
    pub group: String,
    pub blocks: Vec<String>,
    /// The engine step that asked, from its session's registration (engine §7).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
}

/// The kind of an owner act.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum ActKind {
    #[default]
    Hold,
    Go,
    Signoff,
    Answer,
    ClaimOrchestrator,
    AllowProtected,
    AttestPrivate,
    /// `ask release`: the engine's waiting steps resume now, unanswered questions with their defaults (engine §7).
    Release,
    /// `charter open <specialist> "<goal>"`: the owner's word that the specialist's charter changes (specialists §9.3).
    /// The goal rides in `reason`, the specialist in `specialist`.
    Charter,
    /// `request <name|head>... "<text>"`: the owner asks specialists by name (specialists §5.1). The request's ID
    /// rides in `request`, the specialists in `to`, the owner's words in `text`.
    Request,
    /// `cancel <R-id>`: the owner withdraws an open request (specialists §5.1). The request rides in `request`.
    Cancel,
    /// `specialist hire <id>`: the owner hires a specialist from its draft (specialists §6.1). The specialist rides
    /// in `specialist`, the commit that wrote its config block and directory in `sha`.
    Hire,
    /// `baseline accept <ID> <sha8>`: the owner accepts the candidate goldens of the items a slice's plan entry
    /// rebaselines (specialists §6.5). The slice rides in `id`, the refused lane head it binds to, in full, in `sha`.
    /// `baseline accept --env <sha8>` accepts the environment's re-measure instead: no `id`, and in `sha` the
    /// integration head the re-measure ran on, in full.
    Accept,
    /// `machine` ("libera a máquina"): the owner lets the proof jobs that wait for the machine run now, those the
    /// engine had queued when the act was recorded; a job queued later waits again (specialists §8).
    Machine,
}

/// Where an owner act came from (architecture §10.5).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Provenance {
    /// The UserPromptSubmit handler, under the conditions of architecture §10.4.
    UserPrompt(UserPromptProvenance),
    /// An `Effect::Owner` CLI op run with `caps.owner_act`.
    Tty(TtyProvenance),
    /// The cockpit's own hold key, in the owner's terminal.
    CockpitKey(CockpitKeyProvenance),
    /// The desktop app: the owner clicked the act and confirmed it in a native dialog, with the app's owner check
    /// passing (app.md §4.1, §4.2).
    App(AppProvenance),
}

/// `{user_prompt: {session_id, prompt_sha}}`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct UserPromptProvenance {
    pub session_id: String,
    pub prompt_sha: String,
}

/// `{tty: {user}}`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct TtyProvenance {
    pub user: String,
}

/// `{cockpit_key: {}}`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct CockpitKeyProvenance {}

/// `{app: {}}`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct AppProvenance {}

/// `owner.act`. An act without a provenance is not an owner act; readers must ignore it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct OwnerAct {
    pub act: ActKind,
    /// The hold reason, or the reason given with `go` or `signoff`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The owner gate a `signoff` covers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gate: Option<String>,
    /// The question an `answer` answers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub question: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
    /// The slice an `allow_protected` names.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// The protected path globs an `allow_protected` lifts.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
    /// The refused commit an `allow_protected` binds to, in full: the `sha` of the slice's latest protected
    /// `merge.refused`. Only an act naming it lifts a specialist's directory or an instrument path, and only while the
    /// slice's work is at that commit (docs/design/specialists.md §9.3); other protected paths ignore it. For a
    /// `hire`, the commit that wrote the specialist's config block and directory.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha: Option<String>,
    /// The exam changes an `allow_protected` accepts as loosenings, each `<item>.<field>=<value>` (specialists
    /// §6.5). Recorded only: nothing reads them before the ratchet.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub loosen: Vec<String>,
    /// The remote URL an `attest_private` names.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote_url: Option<String>,
    /// The session a `claim_orchestrator` registers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    /// The specialist a `charter` or `hire` act names, by ID; for a `hold` or a `go`, the one specialist it holds or
    /// lets go (R-SPEC-05), which leaves the hold on all work as it is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub specialist: Option<String>,
    /// The request a `request` act opens, a `cancel` act withdraws, or a `go` act lets into the plan past its quote
    /// hold (such a go leaves the hold on all work as it is): `R<n>`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request: Option<String>,
    /// The specialists a `request` goes to, by ID (`head` for the Head), in the order the owner named them.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub to: Vec<String>,
    /// The owner's words of a `request`, as given.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    pub provenance: Option<Provenance>,
}

/// `cut`: a usage cut or stop failure, the recovery anchor.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct CutEvent {
    /// The error class, a fixed string.
    pub error: String,
    pub session_id: Option<String>,
    /// The lanes running at the cut, by ID or agent ID.
    pub lanes: Vec<String>,
}

/// `recovered`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct RecoveredEvent {
    pub ids: Vec<String>,
    /// `resume`, `relaunch` or `workflow`.
    pub action: String,
}

/// `cost`: the usage of one agent, summed from its transcript.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct CostEvent {
    pub id: Option<String>,
    pub role: Option<Role>,
    pub agent_id: Option<String>,
    pub agent_type: Option<String>,
    pub model: Option<String>,
    pub usage: TokenUsage,
    pub cost_eq: f64,
}

/// `engine.started`: the engine took its lock (engine §2).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct EngineStarted {
    pub pid: u32,
    pub version: String,
    /// A dead engine's lock it took over, as a note.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// `engine.stopped`: the engine released its lock.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct EngineStopped {
    pub pid: u32,
    pub reason: String,
    /// The agent steps the stop cancelled; they stay resumable.
    pub cancelled: Vec<String>,
}

/// `step.started`: an engine step started (engine §3).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct StepStarted {
    pub step: String,
    /// The step's kind (`kind` is the line's own tag).
    pub step_kind: crate::engine::StepKind,
    pub slice: Option<String>,
    pub attempt: u32,
    /// The role of an agent step.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<Role>,
    /// A resume of an agent step after a stop or a lost process (engine §8), or of a step that waited on the owner
    /// (engine §7).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub resumed: bool,
    /// A waiting step's resume: the questions whose answers (or defaults) its message carries, by number. The
    /// answers themselves are owner text and never reach the ledger.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub answers: Vec<u32>,
    /// The resume came from `ask release` before every question was answered.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub released: bool,
}

/// `step.waiting`: an agent step ended its turn waiting on the owner's answers (engine §7). It keeps its session;
/// the engine resumes it once every question is answered, or at `ask release`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct StepWaiting {
    pub step: String,
    /// The step's kind (`kind` is the line's own tag).
    pub step_kind: crate::engine::StepKind,
    pub slice: Option<String>,
    /// The questions it waits on, by number.
    pub questions: Vec<u32>,
}

/// `step.ended`: an engine step ended (done, failed or cancelled).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct StepEnded {
    pub step: String,
    /// The step's kind (`kind` is the line's own tag).
    pub step_kind: crate::engine::StepKind,
    pub slice: Option<String>,
    pub state: crate::engine::StepState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// What an agent step cost, from its sessions' result messages (engine §3.3).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cost: Option<crate::engine::StepCost>,
}

/// What happened to a transaction.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum TxnOutcome {
    #[default]
    Applied,
    RolledBack,
}

/// `txn`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
#[non_exhaustive]
pub struct TxnEvent {
    pub txn: String,
    pub label: String,
    pub outcome: TxnOutcome,
}
